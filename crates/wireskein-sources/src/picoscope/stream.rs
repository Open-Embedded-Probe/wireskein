//! A PicoScope's stream (`--mode stream`): its samples sent as they are taken, for as long as there is room for them.
//! The library keeps what came in a room of a second for each input (`Unit::latest` takes it from there); the digital
//! lines go on to the shared spool, which writes them to a file, and the voltages are kept in memory beside them.
//!
//! The library says nothing of samples it had to drop, but for the oldest ones. What can be told is told: this
//! computer was away for longer than the room lasts, a stretch marked as lost, and in the end fewer samples than the
//! time that went by makes.

use super::api::{self, Trigger};
use super::{Kept, Scope, SetUp, digital, input};
use crate::library::samples;
use crate::sigrok::LINK_LOST;
use serde_json::json;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};
use wireskein_capture::driver::{Ctl, Stage};
use wireskein_capture::flow::{Flow, Shape};
use wireskein_capture::parts::{AnalogChan, Chan, Loss, Part};
use wireskein_capture::ratio::Ratio;
use wireskein_capture::spool::{Format, Spool, SpoolWorker};
use wireskein_capture::stream::{self, Chunk, Inlet, Until};
use wireskein_capture::{Acquired, Error, Request, Result};

/// The samples of an input the library has room for: a second of them, within these.
const ROOM: (usize, usize) = (1 << 16, 1 << 24);
/// The most bytes of voltages in one recording (they are put together in memory).
const MOST: u64 = 512 << 20;
/// Samples that go on to the spool at once.
const PIECE: usize = 1 << 18;
/// How long it may say nothing before it is taken for gone.
const SILENT: Duration = Duration::from_secs(5);

/// The voltages as they come, as they are kept: runs of them with no gap inside.
struct Volts {
    how: Vec<Kept>,
    data: Vec<Vec<u8>>,
    n: u64,
    /// (the first one's place among them, its place in the stream)
    runs: Vec<(u64, u64)>,
}

impl Volts {
    fn add(&mut self, at: u64, from: &[&[i16]]) {
        if self.runs.last().is_none_or(|(n, p)| p + (self.n - n) != at) {
            self.runs.push((self.n, at));
        }
        for ((how, to), from) in self.how.iter().zip(&mut self.data).zip(from) {
            how.add(from, to);
        }
        self.n += from.first().map_or(0, |f| f.len()) as u64;
    }
    /// Those of the samples from `from` up to `to`: where the first is, its place among them, and how many (the
    /// longest run of them).
    fn between(&self, from: u64, to: u64) -> Option<(u64, u64, u64)> {
        let run = |(k, &(first, at)): (usize, &(u64, u64))| {
            let n = self.runs.get(k + 1).map_or(self.n, |r| r.0) - first;
            let (a, b) = (at.max(from), (at + n).min(to));
            (a < b).then(|| (a, first + (a - at), b - a))
        };
        self.runs.iter().enumerate().filter_map(run).max_by_key(|r| r.2)
    }
}

/// How the reading went.
struct Read {
    volts: Volts,
    /// the analog inputs that went past their range, a bit each
    over: i16,
    /// samples there were from the first that came to the last, and the seconds between them
    spanned: (u64, f64),
    /// how many samples it was behind the time that went by, each of the last times it was asked: what has yet to come,
    /// which comes soon, and what never does
    behind: [f64; 4],
    /// it ended as there was no more room for voltages
    full: bool,
    /// the place just past the last sample there was, come or lost
    at: u64,
}

impl Scope {
    pub(super) fn stream(&mut self, req: &Request, ctl: &Ctl) -> Result<Acquired> {
        let base = req.spool_dir.clone().unwrap_or_else(std::env::temp_dir);
        let dir = stream::temp_dir(&base, ".wireskein-picoscope-")?;
        let got = self.stream_into(req, ctl, &dir);
        if got.is_err() {
            let _ = std::fs::remove_dir_all(&dir);
        }
        got
    }

    fn stream_into(&mut self, req: &Request, ctl: &Ctl, dir: &Path) -> Result<Acquired> {
        let mut set = self.set_up(req)?;
        set.on.ports.sort_unstable();
        let sources = set.on.sources();
        let most = self.unit.api.series.streams(sources.len());
        if req.rate_hz > most {
            return Err(Error::Value(format!(
                "{} Hz: the PicoScope streams {most} Hz at most with these lines",
                req.rate_hz
            )));
        }
        let how: Vec<Kept> = req.analog.iter().map(|a| set.kept(&a.1)).collect();
        // (how many samples there is room for the voltages of)
        let bytes: u64 = how.iter().map(|k| k.width as u64 / 8).sum();
        let holds = MOST.checked_div(bytes).unwrap_or(u64::MAX);
        let long = req.duration().map_or(0.0, |d| d * req.rate_hz as f64);
        if long > holds as f64 {
            return Err(Error::Value(format!(
                "{long:.0} samples of {} voltages: {holds} at most in one recording of a stream ({:.1} s at this rate; \
                 a lower rate takes longer)",
                how.len(),
                holds as f64 / req.rate_hz as f64
            )));
        }
        self.unit.trigger(Trigger::None, !self.ports.is_empty(), (0, 1))?;
        let len = (req.rate_hz as usize).clamp(ROOM.0, ROOM.1);
        self.rooms(&sources, len, 0)?;
        ctl.starting();
        let ns = match self.unit.stream(1e9 / req.rate_hz as f64, len, &sources) {
            Ok(ns) => ns,
            Err(e) => {
                let _ = self.unit.stop();
                return Err(e);
            }
        };
        let got = self.streamed(req, ctl, dir, &set, &sources, how, (ns, len, holds));
        let stopped = self.unit.stop();
        let mut got = got?;
        if let Err(e) = stopped {
            wireskein_capture::parts::end_error(&mut got.meta, e.to_string());
        }
        Ok(got)
    }

    /// The stream that runs, read to its end. `of`: the nanoseconds between its samples, how many the library has room
    /// for, and how many this recording has.
    #[allow(clippy::too_many_arguments)]
    fn streamed(
        &mut self,
        req: &Request,
        ctl: &Ctl,
        dir: &Path,
        set: &SetUp,
        sources: &[i32],
        how: Vec<Kept>,
        of: (f64, usize, u64),
    ) -> Result<Acquired> {
        let (ns, len, holds) = of;
        let (tick_hz, hz) = super::tick_of(ns)?;
        let want = req.duration().map(|d| (d * hz).round().max(1.0) as u64);
        let end = want.unwrap_or(u64::MAX).min(holds);
        // the digital lines, by the ports that are on; of voltages alone a line of nothing (it carries their clock, and
        // is left out after)
        let step = set.on.ports.len().max(1) as u64;
        let mut lines = vec![];
        for (name, id) in &req.channels {
            let d = digital(id)?;
            let at = set.on.ports.iter().position(|p| *p == d / 8).unwrap_or(0) * 8 + d % 8;
            lines.push((name.clone(), d as u16, at));
        }
        if lines.is_empty() {
            lines.push(("clock".into(), 0, 0));
        }
        let flow = Arc::new(Flow::new(Shape::from_env()));
        let (inlet, outlet) = stream::pipe(flow.clone());
        let spool = Spool::new(
            lines.iter().map(|l| l.0.clone()).collect(),
            lines.iter().map(|l| l.1).collect(),
            tick_hz,
            Format::Packed {
                width: step as usize * 8,
                positions: lines.iter().map(|l| l.2).collect(),
            },
            req.on_loss_stop,
            Some(dir),
        )
        .of_device("the PicoScope");
        let taker = SpoolWorker::start_with(spool, flow.clone());
        let until = Until {
            deadline: None,
            of_bytes: want.map(|n| n * step),
            stage: Stage::Taking,
            on_loss_stop: req.on_loss_stop,
        };
        let mut read = Read {
            volts: Volts {
                data: vec![vec![]; how.len()],
                how,
                n: 0,
                runs: vec![],
            },
            over: 0,
            spanned: (0, 0.0),
            behind: [0.0; 4],
            full: false,
            at: 0,
        };
        // (the scope is read on this thread, which opened it; the rest goes on beside it)
        let (got, failed) = std::thread::scope(|s| {
            let until = &until;
            let taking = s.spawn(move || stream::collect(&outlet, taker, until, ctl, || None));
            let failed = self.read(req, sources, inlet, (end, hz, len), ctl, &mut read).err();
            let got = taking.join();
            (
                got.unwrap_or_else(|_| Err(Error::Runtime("picoscope: its stream's reader failed".into()))),
                failed,
            )
        });
        let mut got = got?;
        if got.bytes == 0 {
            return Err(failed.unwrap_or_else(|| Error::Runtime("the PicoScope: no samples came".into())));
        }
        read.full = failed.is_none() && !got.stopped && got.end == Some(holds * step) && want != Some(holds);

        let mut lost = got.lost;
        let after = got.parts.len() as i64 - 1;
        if let Some(e) = &failed {
            let n = got.bytes / step;
            lost.push(Loss::new(after, format!("{LINK_LOST}after {n} samples ({e})"), true));
        }
        // (the spool sees a loss by what comes after it)
        let behind = read.at.saturating_sub(got.end.unwrap_or(0) / step);
        if behind > 0 {
            lost.push(Loss::new(
                after,
                format!("about {behind} samples lost at the end"),
                true,
            ));
        }
        let (n, secs) = read.spanned;
        let missing = read.behind.iter().copied().fold(f64::MAX, f64::min);
        if missing > (0.25 + 0.001 * secs) * hz {
            lost.push(Loss::new(
                after,
                format!(
                    "about {missing:.0} samples are missing, it is not known where: {n} came in {secs:.2} s, at {hz} Hz"
                ),
                false,
            ));
        }
        for p in &mut got.parts {
            with_volts(req, p, &read.volts, tick_hz);
        }
        let mut meta = self.told(req, set, read.over);
        meta.insert(
            "stream".into(),
            json!({"duration_s": req.duration(), "on_loss": if req.on_loss_stop { "stop" } else { "continue" },
                   "frames": got.chunks, "bytes": got.bytes, "read_s": (got.read_s * 1000.0).round() / 1000.0,
                   "stopped": got.stopped, "keep": req.keep.name(), "flow": flow.report()}),
        );
        if failed.is_some() {
            meta.insert("ended_by".into(), json!("link"));
        }
        let mut notes = vec![];
        if read.full {
            notes.push(format!(
                "ended after {holds} samples: the most voltages one recording of a stream keeps"
            ));
        }
        if secs > 2.0 && read.behind[3] < -(0.25 + 0.02 * secs) * hz {
            notes.push(format!(
                "{n} samples came in {secs:.2} s, more than {hz} Hz makes: its rate may be another"
            ));
        }
        super::noted(&mut meta, notes);
        Ok(Acquired {
            tick_hz,
            channels: got.parts.first().map(|p| p.channels.clone()).unwrap_or_default(),
            meta,
            parts: Some(got.parts),
            lost,
            layout: "timeline".into(),
            temp_dir: Some(dir.to_path_buf()),
            samples: None,
        })
    }

    /// The samples from the scope to the stream (`inlet`: their digital lines) and to `out` (their voltages), up to
    /// sample `end`.
    fn read(
        &mut self,
        req: &Request,
        sources: &[i32],
        inlet: Inlet,
        of: (u64, f64, usize),
        ctl: &Ctl,
        out: &mut Read,
    ) -> Result<()> {
        let (end, hz, len) = of;
        let secs = |t: Instant| t.elapsed().as_secs_f64();
        // (a little of what the library has room for at a time)
        let pause = Duration::from_secs_f64((len as f64 / hz / 50.0).clamp(0.001, 0.02));
        let ports = sources.iter().filter(|s| input_of(**s).is_none()).count();
        let volts = sources.len() - ports;
        // where each voltage asked for is among those that come
        let from: Vec<usize> = (req.analog.iter())
            .filter_map(|(_, id, _)| sources.iter().position(|s| input_of(*s) == input(id)))
            .collect();
        let mut came: Vec<Vec<i16>> = vec![vec![]; sources.len()];
        let mut at = 0u64;
        let (mut asked, mut heard) = (Instant::now(), Instant::now());
        let mut first: Option<(Instant, u64)> = None;
        while at < end && !inlet.stopping() && !ctl.stopped() {
            let away = secs(asked);
            asked = Instant::now();
            let there: Vec<usize> = came.iter().map(Vec::len).collect();
            let got = self.unit.latest(sources, &mut self.room, &mut came)?;
            for ((s, v), k) in sources.iter().zip(&came).zip(there) {
                if v.len() > k {
                    samples(api::OF, &format!("samples of {s}"), &v[k..]);
                }
            }
            out.over |= got.over;
            let n = came.iter().map(Vec::len).min().unwrap_or(0);
            if away * hz > len as f64 || got.overrun {
                // (the oldest are gone: as many as there is no room for)
                at += ((away * hz) as u64).saturating_sub(len as u64).max(1);
            }
            if n == 0 {
                if heard.elapsed() > SILENT.max(Duration::from_secs_f64(3.0 / hz)) {
                    let s = secs(heard);
                    return Err(Error::Timeout(format!("the PicoScope sent nothing for {s:.0} s")));
                }
                std::thread::sleep(pause);
                continue;
            }
            heard = Instant::now();
            // (all that came, also what is past the end)
            let (t0, n0) = *first.get_or_insert((heard, at + n as u64));
            let (came_in, time) = (at + n as u64 - n0, (heard - t0).as_secs_f64());
            out.spanned = (came_in, time);
            out.behind.rotate_left(1);
            out.behind[3] = time * hz - came_in as f64;
            let mut k = 0;
            while k < n && at < end {
                // (a stretch marked as lost is left out)
                let gone = |k: usize| got.marks && came[..volts].iter().any(|c| c[k] == api::LOST);
                if gone(k) {
                    (k, at) = (k + 1, at + 1);
                    continue;
                }
                let most = n.min(k + PIECE).min(k + (end - at).min(PIECE as u64) as usize);
                let to = (k + 1..most).find(|k| gone(*k)).unwrap_or(most);
                let data = match &came[volts..] {
                    [] => vec![0; to - k],
                    [one] => one[k..to].iter().map(|v| *v as u8).collect(),
                    more => (k..to).flat_map(|k| more.iter().map(move |p| p[k] as u8)).collect(),
                };
                let step = ports.max(1) as u64;
                // (one there is no room for is lost, and its voltages with it: the next one's place says so)
                if inlet.try_put(Chunk { at: at * step, data }).is_ok() && !from.is_empty() {
                    let of: Vec<&[i16]> = from.iter().map(|c| &came[*c][k..to]).collect();
                    out.volts.add(at, &of);
                }
                at += (to - k) as u64;
                k = to;
            }
            for c in &mut came {
                c.drain(..n);
            }
            out.at = at.min(end);
            std::thread::sleep(pause);
        }
        Ok(())
    }
}

/// The analog input a source is (None: digital lines).
fn input_of(source: i32) -> Option<usize> {
    (source < api::port_source(0)).then_some(source as usize)
}

/// A part of the recording with the voltages of its time; without the line that only carried their clock.
fn with_volts(req: &Request, p: &mut Part, volts: &Volts, tick_hz: (u64, u64)) {
    let from = p.tick0.unwrap_or(0).max(0) as u64;
    let n = p
        .samples
        .or_else(|| p.channels.iter().map(Chan::end).max())
        .unwrap_or(0);
    p.samples = Some(n);
    if req.channels.is_empty() {
        p.channels.clear();
    }
    let Some((at, k, n)) = volts.between(from, from + n) else {
        return;
    };
    for (((name, _, _), how), data) in req.analog.iter().zip(&volts.how).zip(&volts.data) {
        let w = how.width as usize / 8;
        let data = data[k as usize * w..(k + n) as usize * w].to_vec();
        p.channels.push(Chan::Analog(Box::new(AnalogChan {
            name: name.clone(),
            data,
            n,
            rate: Ratio::new(tick_hz.0 as i128, tick_hz.1 as i128),
            t0: Ratio::int((at - from) as i128),
            width: how.width,
            value_bits: None,
            zero: Some(how.zero),
            scale_nv: Some(how.scale_nv),
            unit: "V",
            float: false,
            acquisition: Default::default(),
        })));
    }
}
