//! `ppk2:[SERIAL|PORT|tcp:HOST:PORT][?SETTING=VALUE&...]` - Nordic's Power Profiler Kit II: the current a board draws, 100 000 samples a
//! second, from a few hundred nA to 1 A, and the eight digital lines of its logic port beside it (D0-D7), by one
//! clock (docs/devices.md §12). It is a USB serial port that takes one-byte commands; Nordic publishes no description
//! of them, so what is here was learned from how open programs speak to it, and written anew.
//!
//! A sample is a 32-bit word (little endian): the converter's reading (bits 0-13), the measuring range it was taken in
//! (14-16, five of them), a count of the samples (18-23, which tells a loss), the logic port (24-31). The current of a
//! reading comes from the calibration the device keeps, sent as text (`Calibration`).
//!
//! It measures the current through it (VIN to VOUT: the default), or feeds the board itself from 0.8 to 5.0 V, only
//! when a capture asks for a voltage (`source_v`).

use crate::sigrok::LINK_LOST;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::mpsc::RecvTimeoutError;
use std::time::{Duration, Instant};
use wireskein_capture::driver::{
    Caps, Ctl, Device, Driver, Found, Hold, LineCap, Open, OptionCap, OptionKind, RateLimit, Stage, StreamCaps,
};
use wireskein_capture::flow::{Flow, Shape};
use wireskein_capture::parts::{AnalogChan, Chan, Loss, Part};
use wireskein_capture::ratio::Ratio;
use wireskein_capture::request::{Keep, Mode};
use wireskein_capture::spool::{Format, Spool, SpoolWorker};
use wireskein_capture::stream::{self, Chunk, Inlet, Until};
use wireskein_capture::tally::{Taker, Tally};
use wireskein_capture::{Acquired, Error, Request, Result};
use wireskein_oep::transport::{self, Transport};

/// Its USB identity.
const USB: (u16, u16) = (0x1915, 0xC00A);
/// Its samples a second: always this.
const RATE: u64 = 100_000;
const CURRENT: &str = "I";
/// A recorded current: whole nanoamperes in 30 bits, this many below zero (its zero drifts a little).
const NA_ZERO: i64 = 1 << 20;
const NA_BITS: u32 = 30;
/// The most values of the current in one recording (they are put together in memory).
const MOST: u64 = 60_000_000;
/// How long it may say nothing before it is taken for gone.
const SILENT: Duration = Duration::from_secs(3);

const MEASURE: u8 = 0x06;
const STOP: u8 = 0x07;
const POWER: u8 = 0x0C;
const VOLTAGE: u8 = 0x0D;
const MODE: u8 = 0x11;
const ABOUT: u8 = 0x19;
const AMMETER: u8 = 1;
const SOURCE: u8 = 2;

pub struct Ppk2;

/// A device's serial ports, by its serial number (its newer firmware has two; one of them answers).
fn ports(serial: &str) -> Vec<String> {
    transport::cdc_ports_of(USB, serial)
}

impl Driver for Ppk2 {
    fn kind(&self) -> &'static str {
        "ppk2"
    }
    fn about(&self) -> &'static str {
        "a Nordic Power Profiler Kit II: a board's current and eight digital lines, 100 kS/s (ppk2:, ppk2:SERIAL, ppk2:PORT; ?source_v=3.3: it feeds the board)"
    }
    fn list(&self) -> Result<Vec<Found>> {
        let found = |serial: String| {
            let mut facts = Map::new();
            facts.insert("driver".into(), json!("ppk2"));
            facts.insert("model".into(), json!(MODEL));
            facts.insert("serial".into(), json!(serial));
            Found {
                source: format!("ppk2:{serial}"),
                label: format!("{MODEL} {serial}"),
                facts,
            }
        };
        Ok(transport::usb_serials(USB)?.into_iter().map(found).collect())
    }
    fn open(&self, address: &str, _how: &Open) -> Result<Box<dyn Device>> {
        let (a, set) = address.split_once('?').unwrap_or((address, ""));
        let mut kit = Ppk2::at(a.trim())?;
        kit.set = settings(set)?;
        Ok(Box::new(kit))
    }
}

/// The settings an address gives, `KEY=VALUE` joined with `&`.
fn settings(text: &str) -> Result<Map<String, Value>> {
    let mut out = Map::new();
    for kv in text.split('&').filter(|kv| !kv.is_empty()) {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        let v: Value = serde_json::from_str(v).unwrap_or_else(|_| json!(v));
        let all = options();
        let known = all.iter().find(|o| o.key == k && k != RATE_KEY);
        let known = known.ok_or_else(|| {
            Error::Value(format!(
                "ppk2: ?{kv}: no such setting (source_v=VOLTS, leave_on=true, settle=false)"
            ))
        })?;
        known.check(&v).map_err(|e| Error::Value(format!("ppk2: ?{kv}: {e}")))?;
        out.insert(k.into(), v);
    }
    Ok(out)
}

impl Ppk2 {
    fn at(a: &str) -> Result<Kit> {
        if let Some(at) = a.strip_prefix("tcp:") {
            let bad = || Error::Value(format!("ppk2:{a}: tcp:HOST:PORT"));
            let (host, port) = at.rsplit_once(':').ok_or_else(bad)?;
            let t = transport::open_tcp(host, port.parse().map_err(|_| bad())?)?;
            return Kit::over(t, a, None);
        }
        if a.contains('/') || a.to_ascii_uppercase().starts_with("COM") {
            return Kit::over(transport::open_serial(a, 115_200)?, a, None);
        }
        let all = transport::usb_serials(USB)?;
        let Some(serial) = all.iter().find(|s| a.is_empty() || s.eq_ignore_ascii_case(a)) else {
            return Err(Error::NotFound(match a {
                "" => "ppk2: no Power Profiler Kit II found".into(),
                a => format!("ppk2: no Power Profiler Kit II {a} found"),
            }));
        };
        let mut why = Error::NotFound(format!("ppk2: {serial}: it has no serial port here"));
        for p in ports(serial) {
            let got = transport::open_serial(&p, 115_200)
                .map_err(Error::from)
                .and_then(|t| Kit::over(t, &p, Some(serial)));
            match got {
                Ok(k) => return Ok(k),
                Err(e) => why = e,
            }
        }
        Err(why)
    }
}

const MODEL: &str = "Power Profiler Kit II";

/// What makes a current of a reading, for each range: a resistor, a gain that bends a little with the current (`gs`,
/// `gi`), an offset of the converter (`o`) and one of the current by the supply (`s`, `i`), and the user's gain.
#[derive(Debug, Clone, PartialEq)]
struct Calibration {
    r: [f64; 5],
    gs: [f64; 5],
    gi: [f64; 5],
    o: [f64; 5],
    s: [f64; 5],
    i: [f64; 5],
    ug: [f64; 5],
}

/// What it says about itself: `NAME: VALUE` a line, up to `END`.
#[derive(Debug, Clone)]
struct Told(HashMap<String, f64>);

impl Told {
    /// (None: not all of it came)
    fn of(text: &str) -> Option<Told> {
        let (body, _) = text.split_once("END")?;
        let pairs = body.lines().filter_map(|l| {
            let (k, v) = l.split_once(':')?;
            Some((k.trim().to_ascii_uppercase(), v.trim().parse().ok()?))
        });
        let told = Told(pairs.collect());
        // (a start that was cut off lacks its first lines)
        (0..5)
            .all(|k| told.0.get(&format!("R{k}")).is_some_and(|r| *r > 0.0))
            .then_some(told)
    }
    fn get(&self, key: &str) -> Option<f64> {
        self.0.get(key).copied()
    }
    fn calibration(&self) -> Calibration {
        let of = |key: &str, or: f64| std::array::from_fn(|k| self.get(&format!("{key}{k}")).unwrap_or(or));
        Calibration {
            r: of("R", 1.0),
            gs: of("GS", 0.0),
            gi: of("GI", 1.0),
            o: of("O", 0.0),
            s: of("S", 0.0),
            i: of("I", 0.0),
            ug: of("UG", 1.0),
        }
    }
}

/// Amperes from the words. As the device changes its range, its first readings in the new one are not settled yet:
/// an average that follows the current is given for them, as Nordic's application does (`settle`).
struct Meter {
    cal: Calibration,
    volts: f64,
    settle: bool,
    range: Option<usize>,
    /// the readings since the range changed that are still settling
    left: u32,
    /// the averages: the quick one, and the slow one of the highest range
    avg: Option<[f64; 2]>,
}

const FOLLOW: [f64; 2] = [0.18, 0.06];
const SETTLING: u32 = 3;

impl Meter {
    fn amps(&mut self, word: u32) -> f64 {
        let k = ((word >> 14 & 7) as usize).min(4);
        let c = &self.cal;
        let reading = f64::from(word & 0x3FFF) * 4.0;
        let x = (reading - c.o[k]) * (1.8 / 163_840.0) / c.r[k];
        let a = c.ug[k] * (x * (c.gs[k] * x + c.gi[k]) + c.s[k] * self.volts + c.i[k]);
        if !self.settle {
            return a;
        }
        if self.range.is_some_and(|r| r != k) {
            self.left = SETTLING;
        }
        self.range = Some(k);
        let was = self.avg.unwrap_or([a; 2]);
        // (the highest range's first reading after a change is too far off to be averaged in)
        let skip = k == 4 && self.left == SETTLING;
        let now = if skip {
            was
        } else {
            std::array::from_fn(|j| FOLLOW[j] * a + (1.0 - FOLLOW[j]) * was[j])
        };
        self.avg = Some(now);
        if self.left == 0 {
            return a;
        }
        self.left -= 1;
        now[usize::from(k == 4)]
    }
}

/// The words of what came, each at its place in the stream: the count in them tells how many were lost (up to 63; a
/// loss of a whole 64 cannot be told), and where the words start again when a loss was not of whole ones.
#[derive(Default)]
struct Words {
    buf: Vec<u8>,
    at: u64,
    next: Option<u32>,
}

/// How many words in a row must count on for a new start to be believed.
const RUN: usize = 8;

fn count(w: u32) -> u32 {
    w >> 18 & 63
}

impl Words {
    /// Every word there is, with its place.
    fn take(&mut self, bytes: &[u8], mut f: impl FnMut(u64, u32)) {
        self.buf.extend(bytes);
        let mut p = 0;
        let word = |b: &[u8], p: usize| Some(u32::from_le_bytes(b.get(p..p + 4)?.try_into().ok()?));
        while let Some(w) = word(&self.buf, p) {
            if self.next.is_none_or(|n| n == count(w)) {
                f(self.at, w);
                (self.at, self.next) = (self.at + 1, Some((count(w) + 1) & 63));
                p += 4;
                continue;
            }
            if self.buf.len() - p < 4 * (RUN + 1) {
                break; // (more is needed to tell)
            }
            let runs = |off: &usize| {
                let c = |k: usize| word(&self.buf, p + off + 4 * k).map(count);
                (1..RUN).all(|k| c(k - 1).is_some_and(|a| c(k) == Some((a + 1) & 63)))
            };
            match (0..4).find(runs) {
                Some(off) => {
                    p += off;
                    let to = word(&self.buf, p).map_or(0, count);
                    let gap = to.wrapping_sub(self.next.unwrap_or(to)) & 63;
                    // (bytes gone with the count where it was: a whole turn of it)
                    self.at += if gap == 0 && off > 0 { 64 } else { u64::from(gap) };
                    self.next = Some(to);
                }
                // (a broken one: its place is left open by the next)
                None => p += 4,
            }
        }
        self.buf.drain(..p.min(self.buf.len()));
    }
}

/// The current's values as they come, kept in a file: runs of them with no gap inside.
struct Kept {
    file: std::io::BufWriter<std::fs::File>,
    n: u64,
    /// samples averaged into one value
    by: u64,
    /// (the first value's place in the file, its place in the stream in values)
    runs: Vec<(u64, u64)>,
    /// the value being averaged: its place, how many samples it has, their sum
    now: (u64, u64, f64),
}

fn nanoamps(a: f64) -> u32 {
    ((a * 1e9).round() as i64 + NA_ZERO).clamp(0, (1 << NA_BITS) - 1) as u32
}

impl Kept {
    fn new(dir: &Path, by: u64) -> Result<Kept> {
        let path = dir.join("current");
        let file = std::fs::File::options()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|e| Error::Io(format!("{}: {e}", path.display())))?;
        Ok(Kept {
            file: std::io::BufWriter::with_capacity(1 << 16, file),
            n: 0,
            by,
            runs: vec![],
            now: (0, 0, 0.0),
        })
    }
    fn put(&mut self, at: u64, amps: f64) -> Result<()> {
        let place = at / self.by;
        if place != self.now.0 || self.now.1 != at % self.by {
            self.now = (place, 0, 0.0); // (a value with a gap in it is none)
        }
        if at % self.by != self.now.1 {
            return Ok(());
        }
        self.now.1 += 1;
        self.now.2 += amps;
        if self.now.1 < self.by {
            return Ok(());
        }
        if self.runs.last().is_none_or(|(n, p)| p + (self.n - n) != place) {
            self.runs.push((self.n, place));
        }
        self.file
            .write_all(&nanoamps(self.now.2 / self.by as f64).to_le_bytes())?;
        self.n += 1;
        self.now = (place + 1, 0, 0.0);
        Ok(())
    }
    /// The values from sample `from` up to `to`: where the first is, and them (the longest run of them).
    fn between(&mut self, from: u64, to: u64) -> Result<Option<(u64, Vec<u8>)>> {
        self.file.flush()?;
        let mut best: Option<(u64, u64, u64)> = None;
        for (k, &(first, place)) in self.runs.iter().enumerate() {
            let n = self.runs.get(k + 1).map_or(self.n, |r| r.0) - first;
            let a = place.max(from.div_ceil(self.by));
            let b = (place + n).min(to / self.by);
            if a < b && best.is_none_or(|(_, x, y)| b - a > y - x) {
                best = Some((first + (a - place), a, b));
            }
        }
        let Some((at, a, b)) = best else { return Ok(None) };
        let mut data = vec![0; (b - a) as usize * 4];
        let f = self.file.get_mut();
        f.seek(SeekFrom::Start(at * 4))?;
        f.read_exact(&mut data)?;
        Ok(Some((a, data)))
    }
}

struct Kit {
    link: Transport,
    at: String,
    serial: Option<String>,
    told: Told,
    /// it feeds the board (a capture that left it on)
    feeds: bool,
    /// the settings its address gives
    set: Map<String, Value>,
}

impl Kit {
    fn over(link: Transport, at: &str, serial: Option<&str>) -> Result<Kit> {
        if let Some(s) = serial {
            wireskein_capture::talk::secret(s);
        }
        let mut k = Kit {
            link: link.noted("ppk2"),
            at: at.into(),
            serial: serial.map(String::from),
            told: Told(HashMap::new()),
            feeds: false,
            set: Map::new(),
        };
        // (it may still send the samples of a program that went away)
        k.send(&[STOP])?;
        k.quiet();
        for _ in 0..4 {
            k.send(&[ABOUT])?;
            let mut text = vec![];
            let end = Instant::now() + Duration::from_millis(700);
            while Instant::now() < end {
                match k.link.rx.recv_timeout(Duration::from_millis(50)) {
                    Ok(b) => text.extend(b),
                    Err(RecvTimeoutError::Timeout) => {}
                    Err(RecvTimeoutError::Disconnected) => {
                        return Err(Error::Connection(format!("ppk2: {at}: the link ended")));
                    }
                }
                if let Some(t) = Told::of(&String::from_utf8_lossy(&text)) {
                    k.told = t;
                    return Ok(k);
                }
            }
            k.quiet();
        }
        Err(Error::Timeout(format!(
            "ppk2: {at}: it does not answer as a Power Profiler Kit II does (another program has it open?)"
        )))
    }
    fn send(&mut self, b: &[u8]) -> Result<()> {
        Ok(self.link.write(b)?)
    }
    /// What still comes, dropped, until nothing does.
    fn quiet(&self) {
        let end = Instant::now() + Duration::from_secs(1);
        while Instant::now() < end && self.link.rx.recv_timeout(Duration::from_millis(60)).is_ok() {}
    }

    fn take(&mut self, req: &Request, of: Asked, ctl: &Ctl, dir: Option<&Path>) -> Result<Acquired> {
        let own = self.set.clone();
        let set = |k: &str| req.option_value(k).or_else(|| own.get(k).cloned());
        let feed = set("source_v").and_then(|v| v.as_f64());
        let stays = set("leave_on").and_then(|v| v.as_bool()).unwrap_or(false);
        let settle = set("settle").and_then(|v| v.as_bool()).unwrap_or(true);
        let Asked { by, want } = of;
        let current = !req.analog.is_empty();
        // (one whose end is not known ends where the current's values would be too many)
        let whole = current && ctl.soft_trigger().is_none() && dir.is_some();
        let end = want.unwrap_or(if whole { MOST * by } else { u64::MAX });

        let mode = if feed.is_some() { SOURCE } else { AMMETER };
        if self.told.get("MODE") != Some(f64::from(mode)) {
            self.send(&[POWER, 0])?; // (never another mode's supply on the way)
        }
        let mv = feed.map(|v| (v * 1000.0).round() as u16);
        if let Some(mv) = mv {
            let [hi, lo] = mv.to_be_bytes();
            self.send(&[VOLTAGE, hi, lo])?;
        }
        self.send(&[MODE, mode])?;
        self.told.0.insert("MODE".into(), f64::from(mode));
        self.feeds = feed.is_some();
        self.quiet();

        // the lines asked for; all eight when only the current is (they carry its clock, and are left out after)
        let lines: Vec<(String, usize)> = if req.channels.is_empty() {
            (0..8).map(|k| (format!("D{k}"), k)).collect()
        } else {
            let line = |c: &(String, String)| Ok((c.0.clone(), logic(&c.1)?));
            req.channels.iter().map(line).collect::<Result<_>>()?
        };
        let names: Vec<String> = lines.iter().map(|l| l.0.clone()).collect();
        let flow = Arc::new(Flow::new(Shape::from_env()));
        let (inlet, outlet) = stream::pipe(flow.clone());
        let taker = match dir {
            None => Taker::Tally(Tally::new(names, Some(8), req.on_loss_stop).of_device("the PPK2")),
            Some(d) => Taker::Spool(
                SpoolWorker::start_with(
                    Spool::new(
                        names,
                        lines.iter().map(|l| l.1 as u16).collect(),
                        (RATE, 1),
                        Format::Packed {
                            width: 8,
                            positions: lines.iter().map(|l| l.1).collect(),
                        },
                        req.on_loss_stop,
                        Some(d),
                    )
                    .of_device("the PPK2"),
                    flow.clone(),
                )
                // nothing dropped here: a host behind is late for the device, whose count tells what it lost
                .waits(),
            ),
        };
        let mut kept = match dir {
            Some(d) if current => Some(Kept::new(d, by)?),
            _ => None,
        };
        let mut meter = Meter {
            cal: self.told.calibration(),
            volts: mv.map_or(self.told.get("VDD").unwrap_or(0.0), f64::from) / 1000.0,
            settle,
            range: None,
            left: 0,
            avg: None,
        };
        let until = Until {
            deadline: None,
            of_bytes: want,
            stage: Stage::Taking,
            on_loss_stop: req.on_loss_stop,
        };
        // measuring first, then the board's supply: its start is in the recording
        ctl.starting();
        self.send(&[MEASURE])?;
        self.send(&[POWER, 1])?;
        let link = &mut self.link.rx;
        let (got, failed) = std::thread::scope(|s| {
            let kept = &mut kept;
            let reader = s.spawn(move || read(link, inlet, end, ctl, &mut meter, kept));
            let got = stream::collect(&outlet, taker, &until, ctl, || None);
            drop(outlet);
            let failed = reader
                .join()
                .unwrap_or_else(|_| Err(Error::Runtime("ppk2: its reader failed".into())));
            (got, failed.err())
        });
        let off = self.finish(feed.is_none() || stays);
        let mut got = got?;
        if got.bytes == 0 {
            return Err(failed.unwrap_or_else(|| Error::Runtime("ppk2: no samples came".into())));
        }
        let mut lost = got.lost;
        if let Some(e) = &failed {
            let after = got.parts.len() as i64 - 1;
            let mut l = Loss::new(after, format!("{LINK_LOST}after {} samples ({e})", got.bytes), true);
            l.at_tick = got.tally.is_some().then_some(got.bytes as i64);
            lost.push(l);
        }
        if let Some(k) = &mut kept {
            for p in &mut got.parts {
                self.with_current(req, p, k, by)?;
            }
        }
        let mut meta = Map::new();
        let pc = |n: &String, id: &String| (n.clone(), json!(id));
        let all = (req.channels.iter().map(|(n, id)| pc(n, id))).chain(req.analog.iter().map(|(n, id, _)| pc(n, id)));
        meta.insert("probe_channels".into(), Value::Object(all.collect()));
        let mut probe = self.facts();
        probe.insert("supply_v".into(), json!(feed));
        probe.insert("settle".into(), json!(settle));
        meta.insert("probe".into(), Value::Object(probe));
        meta.insert(
            "stream".into(),
            json!({"duration_s": req.duration(), "on_loss": if req.on_loss_stop { "stop" } else { "continue" },
                   "frames": got.chunks, "bytes": got.bytes, "read_s": (got.read_s * 1000.0).round() / 1000.0,
                   "stopped": got.stopped, "keep": req.keep.name(), "flow": flow.report()}),
        );
        if let Some(t) = got.tally {
            meta.insert("tally".into(), t);
        }
        if failed.is_some() {
            meta.insert("ended_by".into(), json!("link"));
        }
        if let (Err(e), None) = (off, &failed) {
            wireskein_capture::parts::end_error(&mut meta, format!("ppk2: {e}"));
        }
        Ok(Acquired {
            tick_hz: (RATE, 1),
            channels: got.parts.first().map(|p| p.channels.clone()).unwrap_or_default(),
            meta,
            parts: Some(got.parts),
            lost,
            layout: "timeline".into(),
            temp_dir: dir.map(Path::to_path_buf),
            samples: None,
        })
    }

    /// The measuring stopped; the board's supply off unless it `stays`.
    fn finish(&mut self, stays: bool) -> Result<()> {
        self.send(&[STOP])?;
        if !stays {
            self.send(&[POWER, 0])?;
        }
        self.quiet();
        Ok(())
    }

    /// A part of the recording with the current of its time; the lines only its clock's when none was asked for.
    fn with_current(&self, req: &Request, p: &mut Part, kept: &mut Kept, by: u64) -> Result<()> {
        let from = p.tick0.unwrap_or(0).max(0) as u64;
        let n = p
            .samples
            .or_else(|| p.channels.iter().map(Chan::end).max())
            .unwrap_or(0);
        p.samples = Some(n);
        if req.channels.is_empty() {
            p.channels.clear();
        }
        let Some((first, data)) = kept.between(from, from + n)? else {
            return Ok(());
        };
        for (name, _, _) in &req.analog {
            p.channels.push(Chan::Analog(Box::new(AnalogChan {
                name: name.clone(),
                n: data.len() as u64 / 4,
                data: data.clone(),
                rate: Ratio::new((RATE / by) as i128, 1),
                // (an average is of the middle of its samples)
                t0: Ratio::new((2 * (first * by - from) + by - 1) as i128, 2),
                width: 32,
                value_bits: Some(NA_BITS),
                zero: Some(NA_ZERO),
                scale_nv: Some(1),
                unit: "A",
                float: false,
                acquisition: Map::new(),
            })));
        }
        Ok(())
    }
}

/// The words from `link` to the stream (their logic) and to `kept` (their current), up to sample `end`.
fn read(
    link: &mut transport::Incoming,
    inlet: Inlet,
    end: u64,
    ctl: &Ctl,
    meter: &mut Meter,
    kept: &mut Option<Kept>,
) -> Result<()> {
    let mut words = Words::default();
    let mut heard = Instant::now();
    while words.at < end && !inlet.stopping() && !ctl.stopped() {
        let bytes = match link.recv_timeout(Duration::from_millis(50)) {
            Ok(b) => b,
            Err(RecvTimeoutError::Timeout) if heard.elapsed() < SILENT => continue,
            Err(RecvTimeoutError::Timeout) => {
                let s = SILENT.as_secs();
                return Err(Error::Timeout(format!("ppk2: it sent nothing for {s} s")));
            }
            Err(RecvTimeoutError::Disconnected) => return Err(Error::Connection("ppk2: the link ended".into())),
        };
        heard = Instant::now();
        let mut chunks: Vec<Chunk> = vec![];
        let mut failed = None;
        words.take(&bytes, |at, w| {
            if at >= end {
                return;
            }
            let level = (w >> 24) as u8;
            match chunks.last_mut() {
                Some(c) if c.at + c.data.len() as u64 == at => c.data.push(level),
                _ => chunks.push(Chunk { at, data: vec![level] }),
            }
            if let Some(k) = kept
                && let Err(e) = k.put(at, meter.amps(w))
            {
                failed.get_or_insert(e);
            }
        });
        if let Some(e) = failed {
            return Err(e);
        }
        for c in chunks {
            if !inlet.put(c) {
                return Ok(());
            }
        }
    }
    Ok(())
}

/// How long a capture is and how often it gives the current.
#[derive(Clone, Copy)]
struct Asked {
    /// samples to a value of the current
    by: u64,
    /// samples (None: until stopped)
    want: Option<u64>,
}

impl Asked {
    fn of(req: &Request) -> Result<Asked> {
        let bad = |s: String| Err(Error::Value(format!("ppk2: {s}")));
        let alone = req.channels.is_empty();
        if alone && req.analog.is_empty() {
            return bad(format!("no line asked for (its current {CURRENT}, D0 to D7)"));
        }
        if !alone && req.rate_hz != RATE {
            return bad(format!(
                "{} Hz: it takes {RATE} samples a second, no other rate (--analog-rate: fewer values of its current)",
                req.rate_hz
            ));
        }
        // (the current alone: the capture's rate and length are its own)
        let hz = req.analog_rate_hz.unwrap_or(if alone { req.rate_hz } else { RATE });
        if !RATE.is_multiple_of(hz) {
            return bad(format!(
                "{hz} Hz for its current: a rate that divides {RATE} (50000, 25000, 10000, 1000, ...)"
            ));
        }
        let by = RATE / hz;
        let want = match req.mode {
            Mode::OneShot if alone => Some(req.analog_samples.unwrap_or(req.samples).saturating_mul(by)),
            Mode::OneShot => Some(req.samples),
            _ => req.duration().map(|d| (d * RATE as f64).round().max(1.0) as u64),
        };
        if !alone && let Some(n) = req.analog_samples.filter(|n| Some(n.saturating_mul(by)) != want) {
            return bad(format!(
                "{n} values of its current: it is taken as long as the lines are"
            ));
        }
        let n = want.unwrap_or(0) / by;
        if !req.analog.is_empty() && req.soft_trigger.is_none() && req.keep == Keep::All && n > MOST {
            return bad(format!(
                "{n} values of its current: {MOST} at most in one recording (--analog-rate 1000: their means, a \
                 thousand a second)"
            ));
        }
        Ok(Asked { by, want })
    }
}

const RATE_KEY: &str = "analog_rate_hz";

/// The settings of a capture beyond the shared form.
fn options() -> Vec<OptionCap> {
    vec![
        OptionCap::new(
            "source_v",
            "Feed the board",
            OptionKind::Float { min: 0.8, max: 5.0 },
            Value::Null,
            "V",
            "The voltage the device feeds the board with (none: it feeds nothing and measures the current that \
                     flows from VIN to VOUT). A voltage the board does not take can destroy it.",
        ),
        OptionCap::new(
            "leave_on",
            "Leave the supply on",
            OptionKind::Bool,
            json!(false),
            "",
            "Go on feeding the board after the capture (else its supply ends with it). A board fed from \
                     elsewhere always stays on.",
        ),
        OptionCap::new(
            RATE_KEY,
            "Current's rate",
            OptionKind::Int {
                min: 1,
                max: RATE as i64,
            },
            Value::Null,
            "Hz",
            "Values of the current a second, each the mean of its samples (none: all 100 000): fewer for a long \
                     recording.",
        ),
        OptionCap::new(
            "settle",
            "Smooth range changes",
            OptionKind::Bool,
            json!(true),
            "",
            "The three readings after a change of its measuring range, not settled yet, as an average that \
                     follows the current.",
        ),
    ]
}

/// A logic line's number.
fn logic(id: &str) -> Result<usize> {
    let n = id.strip_prefix('D').and_then(|n| n.parse().ok()).filter(|n| *n < 8);
    n.ok_or_else(|| Error::Value(format!("ppk2: {id}: its lines are D0 to D7, and its current {CURRENT}")))
}

impl Device for Kit {
    fn facts(&self) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("driver".into(), json!("ppk2"));
        m.insert("model".into(), json!(MODEL));
        m.insert("serial".into(), json!(self.serial));
        m.insert("port".into(), json!(self.at));
        m.insert("hardware".into(), json!(self.told.get("HW")));
        m.insert(
            "calibrated".into(),
            json!(self.told.get("CALIBRATED").map(|c| c != 0.0)),
        );
        m
    }
    fn hold(&self) -> Hold {
        Hold::Lock {
            what: "its serial port, opened by one program at a time".into(),
        }
    }
    fn caps(&mut self) -> Result<Caps> {
        let line = |id: String, analog| LineCap { id, analog };
        Ok(Caps {
            lines: (0..8)
                .map(|k| line(format!("D{k}"), false))
                .chain([line(CURRENT.into(), true)])
                .collect(),
            rates: vec![RATE],
            stream: Some(StreamCaps {
                limits: vec![RateLimit { lines: 8, max_hz: RATE }],
                sample_bits: vec![(8, 32)],
                ..StreamCaps::default()
            }),
            modes: vec![Mode::OneShot, Mode::Stream],
            options: options()
                .into_iter()
                .map(|mut o| {
                    if let Some(v) = self.set.get(&o.key) {
                        o.default = v.clone();
                    }
                    o
                })
                .collect(),
            ..Caps::default()
        })
    }
    fn capture(&mut self, req: &Request, ctl: &Ctl) -> Result<Acquired> {
        self.caps()?.check(req)?;
        let of = Asked::of(req)?;
        let dir = match req.keep {
            Keep::Losses => None,
            Keep::All => {
                let base = req.spool_dir.clone().unwrap_or_else(std::env::temp_dir);
                Some(stream::temp_dir(&base, ".wireskein-ppk2-")?)
            }
        };
        let got = self.take(req, of, ctl, dir.as_deref());
        if let (Err(_), Some(d)) = (&got, &dir) {
            let _ = std::fs::remove_dir_all(d);
        }
        if got.is_err() {
            // (whatever happened: no board fed by a capture that failed)
            let _ = self.finish(!self.feeds);
        }
        got
    }
    fn close(self: Box<Self>) -> Result<()> {
        Ok(())
    }
}

#[cfg(test)]
#[path = "ppk2_tests.rs"]
mod tests;
