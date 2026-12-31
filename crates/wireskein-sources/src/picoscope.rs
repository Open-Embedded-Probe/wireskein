//! `picoscope:[SERIAL][?A=2&offset=1.65&probe=10&coupling=ac&bits=12]` - a PicoScope of the 2000, 3000, 3000E, 4000, 4000A, 5000, 6000 or
//! 6000E series, through PicoSDK, the maker's library, which the user installs (`api`): its analog inputs `A` to `D` (`H` on one of
//! eight) and, on one with digital lines (an MSO, a 6000E with its pods), `D0` to `D15`.
//!
//! A capture is one block: the scope fills its memory around its trigger, and that is read out; or several, one at
//! each trigger, its memory divided among them (`Scope::repeat`); or a stream (`stream`), sent as it is taken. Every line is sampled by one clock, so a voltage and a level of the same sample
//! were there together.

mod api;
mod stream;

use crate::library::samples;
use crate::scope::rate_of;
use crate::sigrok::ANALOG_ZERO;
use api::{Api, Input, Timebase, Trigger, Unit};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};
use wireskein_capture::driver::{
    Caps, Ctl, Device, Driver, External, Found, Held, Hold, LineCap, MemoryCaps, Open, OptionCap, OptionKind, Progress,
    RateLimit, Stage, StreamCaps, Thresholds,
};
use wireskein_capture::parts::{AnalogChan, Chan, Data, Loss, Part};
use wireskein_capture::ratio::Ratio;
use wireskein_capture::request::Keep;
use wireskein_capture::{Acquired, Error, Mode, Request, Result};

/// The ranges of an analog input, volts to either side of 0, in the library's order.
const RANGES: [(&str, f64); 14] = [
    ("0.01", 0.01),
    ("0.02", 0.02),
    ("0.05", 0.05),
    ("0.1", 0.1),
    ("0.2", 0.2),
    ("0.5", 0.5),
    ("1", 1.0),
    ("2", 2.0),
    ("5", 5.0),
    ("10", 10.0),
    ("20", 20.0),
    ("50", 50.0),
    ("100", 100.0),
    ("200", 200.0),
];
/// The most analog inputs one has.
const INPUTS: usize = 8;
const RANGE: &str = "5";
/// What a probe on an input divides by.
pub(crate) const PROBES: [&str; 5] = ["1", "10", "20", "100", "1000"];
/// The bits a value has, where they are a setting: which of them, by the series (`Series::bits`).
const BITS: [&str; 6] = ["8", "10", "12", "14", "15", "16"];
/// (dc50: into 50 ohms, on those that can: `Series::fifty`)
const COUPLING: [(&str, i32); 3] = [("ac", 0), ("dc", 1), ("dc50", 50)];
/// The volts between a digital line's 0 and 1 where none are given: TTL's, which 3.3 V and 5 V lines both cross.
const LEVEL: f64 = 1.5;
/// Samples read at a time (a multiple of 8).
const AT_ONCE: usize = 1 << 20;
/// The most parts of its memory read with one call.
const PARTS_AT_ONCE: u64 = 256;

/// How an input's voltages are kept (wireskein-format §4.2): its own counts in 16 bits, 0 V at 2^15, a step of theirs
/// in whole nanovolts; where rounding that would change the volts (the small ranges), steps of 0.1 µV in 32 bits.
struct Kept {
    width: u32,
    /// the value kept of a count of 0, and that of 0 V
    of_0: i64,
    zero: i64,
    scale_nv: i64,
    /// steps a count
    by: f64,
}

impl Kept {
    /// `middle`: the volts at a count of 0.
    fn of(range: f64, middle: f64, full: f64) -> Kept {
        let mut k = Kept::around_0(range, full);
        k.zero -= (middle * 1e9 / k.scale_nv as f64).round() as i64;
        k
    }
    fn around_0(range: f64, full: f64) -> Kept {
        let count_nv = range * 1e9 / full;
        if count_nv >= 5000.0 {
            Kept {
                width: 16,
                of_0: 1 << 15,
                zero: 1 << 15,
                scale_nv: count_nv.round() as i64,
                by: 1.0,
            }
        } else {
            Kept {
                width: 32,
                of_0: ANALOG_ZERO,
                zero: ANALOG_ZERO,
                scale_nv: 100,
                by: count_nv / 100.0,
            }
        }
    }
    fn add(&self, from: &[i16], to: &mut Vec<u8>) {
        let (n, of) = (self.width as usize / 8, |v: &i16| {
            (*v as f64 * self.by).round() as i64 + self.of_0
        });
        for v in from {
            to.extend_from_slice(&of(v).to_le_bytes()[..n]);
        }
    }
}

/// A PicoScope, through the maker's libraries.
pub struct Pico {
    libraries: fn() -> Vec<Arc<Api>>,
}

impl Default for Pico {
    fn default() -> Pico {
        Pico {
            libraries: api::installed,
        }
    }
}

/// Which one, and the settings its address gives it.
#[derive(Debug, Clone, PartialEq, Default)]
struct Address {
    serial: String,
    /// by their keys as options
    set: Map<String, Value>,
}

fn range_key(ch: usize) -> String {
    format!("range_{}", (b'a' + ch as u8) as char)
}

fn probe_key(ch: usize) -> String {
    format!("probe_{}", (b'a' + ch as u8) as char)
}

fn offset_key(ch: usize) -> String {
    format!("offset_{}", (b'a' + ch as u8) as char)
}

const LIMIT: &str = "bandwidth_limit";
/// The most volts the middle of a range is asked for at (a probe's tip has more than its input).
const MIDDLE: f64 = 100_000.0;

fn parse_address(address: &str) -> Result<Address> {
    let (serial, how) = address.split_once('?').unwrap_or((address, ""));
    let mut set = Map::new();
    let bad = |o: &str, of: &[&str]| Error::Value(format!("picoscope:{address}: {o}: one of {}", of.join(", ")));
    let ranges: Vec<&str> = RANGES.iter().map(|r| r.0).collect();
    let (mut every, mut probes, mut middles) = (None, None, None);
    for o in how.split('&').filter(|o| !o.is_empty()) {
        let (key, v) = o.split_once('=').unwrap_or((o, ""));
        let one = |of: &[&str]| -> Result<Value> {
            let v = v.to_ascii_lowercase();
            of.contains(&v.as_str()).then(|| json!(v)).ok_or_else(|| bad(o, of))
        };
        let volts = || -> Result<Value> {
            let n = v.parse::<f64>().ok().filter(|n| n.abs() <= MIDDLE);
            n.map(|n| json!(n))
                .ok_or_else(|| Error::Value(format!("picoscope:{address}: {o}: a voltage")))
        };
        match key {
            "range" => every = Some(one(&ranges)?),
            _ if input(key).is_some() => {
                set.insert(range_key(input(key).unwrap_or(0)), one(&ranges)?);
            }
            "probe" => probes = Some(one(&PROBES)?),
            _ if key.strip_prefix("probe_").and_then(input).is_some() => {
                let ch = key.strip_prefix("probe_").and_then(input).unwrap_or(0);
                set.insert(probe_key(ch), one(&PROBES)?);
            }
            "offset" => middles = Some(volts()?),
            _ if key.strip_prefix("offset_").and_then(input).is_some() => {
                let ch = key.strip_prefix("offset_").and_then(input).unwrap_or(0);
                set.insert(offset_key(ch), volts()?);
            }
            LIMIT => {
                let v = if v.is_empty() {
                    json!("true")
                } else {
                    one(&["true", "false"])?
                };
                set.insert(LIMIT.into(), json!(v == "true"));
            }
            "coupling" => {
                set.insert("coupling".into(), one(&COUPLING.map(|c| c.0))?);
            }
            "bits" => {
                set.insert("bits".into(), one(&BITS)?);
            }
            _ => {
                return Err(Error::Value(format!(
                    "picoscope:{address}: {o} is not known (range=5: every input's volts, A=0.5: one's; offset=1.65: the \
                     middle of every range, offset_A=1.65: of one; probe=10: a 10x probe on every input, probe_A=10: \
                     on one; coupling=ac; bandwidth_limit; bits=12)"
                )));
            }
        }
    }
    for (key, v) in [
        (range_key as fn(usize) -> String, every),
        (probe_key, probes),
        (offset_key, middles),
    ] {
        for ch in 0..INPUTS {
            if let Some(v) = &v {
                set.entry(key(ch)).or_insert_with(|| v.clone());
            }
        }
    }
    Ok(Address {
        serial: serial.trim().to_string(),
        set,
    })
}

/// What a variant has: its analog inputs (its number's second digit: 3206B 2, 5444D 4, 4824A 8) and its digital lines.
fn inputs(variant: &str) -> (usize, usize) {
    let digits: Vec<char> = variant.chars().filter(|c| c.is_ascii_digit()).collect();
    let analog = match digits.get(1) {
        Some('1') => 1,
        Some('8') => 8,
        Some('4') => 4,
        _ => 2,
    };
    (
        analog,
        if variant.to_ascii_uppercase().contains("MSO") {
            16
        } else {
            0
        },
    )
}

struct Scope {
    unit: Unit,
    variant: String,
    serial: String,
    library: String,
    analog: usize,
    /// its digital lines, by eights
    ports: Vec<usize>,
    set: Map<String, Value>,
    /// Where the library writes samples, by the input: kept as long as the scope is open, as it may write there.
    room: HashMap<i32, Vec<i16>>,
    /// Parts read together, before each is asked for.
    ahead: Ahead,
}

/// Parts of a scope's memory read with one call: from which on, of how many samples each, and which analog inputs
/// went past their range in each (as many as were read).
#[derive(Default)]
struct Ahead {
    from: u64,
    n: usize,
    over: Vec<i16>,
    /// each input's samples, one part's after another's (kept as `Scope::room` is)
    room: HashMap<i32, Vec<i16>>,
    /// one call for several did not go well: each by itself, till the next capture
    alone: bool,
}

/// What is said where PicoSDK is not found.
fn missing() -> String {
    format!(
        "PicoSDK is not installed here (for the 64 bits this program is of): get it from Pico Technology's downloads \
         page; one in another directory: {}=DIR",
        api::WHERE
    )
}
/// What is said where none of these is found; `what`: the scope looked for.
fn unseen(what: &str, all: &[Arc<Api>]) -> String {
    let known: Vec<&str> = all.iter().map(|a| a.series.name).collect();
    format!(
        "no {what} of the {} series found (one another program has open is not seen)",
        known.join(" / ")
    )
}

impl Driver for Pico {
    fn kind(&self) -> &'static str {
        "picoscope"
    }
    fn about(&self) -> &'static str {
        "a PicoScope 2000 / 3000 / 4000 / 5000 / 6000 through PicoSDK, installed here: picoscope:, picoscope:SERIAL"
    }
    fn list(&self) -> Result<Vec<Found>> {
        let mut out = vec![];
        for api in (self.libraries)() {
            // (one library that fails hides no other's)
            for serial in api.connected().unwrap_or_default() {
                let mut facts = Map::new();
                facts.insert("driver".into(), json!("picoscope"));
                facts.insert("serial".into(), json!(serial));
                facts.insert("series".into(), json!(api.series.name));
                out.push(Found {
                    source: format!("picoscope:{serial}"),
                    label: format!("PicoScope {} series {serial}", api.series.name),
                    facts,
                });
            }
        }
        Ok(out)
    }
    fn none(&self) -> Option<String> {
        let all = (self.libraries)();
        Some(if all.is_empty() {
            missing()
        } else {
            // (one that could not be asked says why)
            let why = all.iter().find_map(|api| api.connected().err());
            why.map_or_else(|| unseen("PicoScope", &all), |e| e.to_string())
        })
    }
    fn open(&self, address: &str, _how: &Open) -> Result<Box<dyn Device>> {
        let at = parse_address(address)?;
        let all = (self.libraries)();
        if all.is_empty() {
            return Err(Error::NotFound(format!("picoscope: {}", missing())));
        }
        if at.serial.is_empty() {
            let there: Vec<String> = all.iter().flat_map(|a| a.connected().unwrap_or_default()).collect();
            if there.len() > 1 {
                let each: Vec<String> = there.iter().map(|s| format!("picoscope:{s}")).collect();
                return Err(Error::Value(format!(
                    "picoscope: {} are connected, say which: {}",
                    there.len(),
                    each.join(", ")
                )));
            }
        }
        let mut why = None;
        for api in &all {
            match api.open(&at.serial) {
                Ok(Some(unit)) => return Ok(Box::new(Scope::of(unit, at.set)?)),
                Ok(None) => {}
                Err(e) => why = Some(e),
            }
        }
        let what = format!("PicoScope {}", at.serial);
        Err(why.unwrap_or_else(|| Error::NotFound(format!("picoscope: {}", unseen(what.trim_end(), &all)))))
    }
}

/// An analog input's number; None: a digital line.
fn input(id: &str) -> Option<usize> {
    match id.as_bytes() {
        [c @ b'A'..=b'H'] => Some((c - b'A') as usize),
        _ => None,
    }
}

fn digital(id: &str) -> Result<usize> {
    let d = id.strip_prefix('D').and_then(|d| d.parse().ok());
    d.ok_or_else(|| Error::Value(format!("picoscope: {id}: no such line")))
}

/// What a capture turns on.
struct On {
    /// (the input, how it is on)
    analog: Vec<(usize, Input)>,
    ports: Vec<usize>,
}

impl On {
    /// As the library numbers them: the analog inputs, then the digital lines by eights.
    fn sources(&self) -> Vec<i32> {
        let ports = self.ports.iter().map(|p| api::port_source(*p as i32));
        self.analog.iter().map(|a| a.0 as i32).chain(ports).collect()
    }
}

/// Why fewer blocks were taken than asked for.
#[derive(Clone, Copy)]
enum Short {
    Stopped,
    NoTrigger,
}

/// How the scope is set for a capture.
struct SetUp {
    on: On,
    ranges: [usize; INPUTS],
    /// what the probe on each divides by
    probes: [f64; INPUTS],
    /// the volts in the middle of each range, at the probe's tip
    middles: [f64; INPUTS],
    /// the count its ranges' volts are
    full: f64,
    coupling: String,
    bits: String,
}

impl SetUp {
    /// How the voltages of an input are kept.
    fn kept(&self, id: &str) -> Kept {
        let ch = input(id).unwrap_or(0);
        Kept::of(self.most(ch), self.middles[ch], self.full)
    }
    /// The volts an input takes to either side of its range's middle, at its probe's tip.
    fn most(&self, ch: usize) -> f64 {
        RANGES[self.ranges[ch]].1 * self.probes[ch]
    }
    /// From where to where that is, in words.
    fn takes(&self, ch: usize) -> String {
        let (most, middle) = (self.most(ch), self.middles[ch]);
        if middle == 0.0 {
            return format!("±{most} V");
        }
        // (as many digits as tell: 1.65 - 2 is -0.35)
        let round = |v: f64| (v * 1e6).round() / 1e6;
        format!("{} to {} V", round(middle - most), round(middle + most))
    }
}

/// The rate of samples this far apart, as a recording has it and as a number.
fn tick_of(ns: f64) -> Result<((u64, u64), f64)> {
    let hz = rate_of(ns * 1e-9)?;
    // (a rate under a hertz, or of a fraction of one, as thousandths)
    let tick_hz = if (hz - hz.round()).abs() < 1e-9 * hz {
        (hz.round() as u64, 1)
    } else {
        ((hz * 1000.0).round().max(1.0) as u64, 1000)
    };
    Ok((tick_hz, hz))
}

/// More to say of a capture after it.
fn noted(meta: &mut Map<String, Value>, notes: Vec<String>) {
    if notes.is_empty() {
        return;
    }
    let all = meta.entry("capture_notes").or_insert_with(|| json!([]));
    if let Some(all) = all.as_array_mut() {
        all.extend(notes.into_iter().map(Value::from));
    }
}

impl Scope {
    fn of(unit: Unit, mut set: Map<String, Value>) -> Result<Scope> {
        let variant = unit.info(3)?;
        if variant.starts_with("6407") {
            // (its inputs are one way only)
            for (key, one) in (0..4)
                .map(|ch| (range_key(ch), "0.1"))
                .chain([("coupling".into(), "dc50")])
            {
                if set.get(&key).is_some_and(|v| v != one) {
                    return Err(Error::Value(format!("picoscope: {key}: a 6407 has {one} alone")));
                }
                set.insert(key, json!(one));
            }
        }
        if variant.starts_with("4444") {
            return Err(Error::Value(
                "picoscope: a 4444, whose inputs are what its probes are: not one it can be read from yet".into(),
            ));
        }
        let (analog, logic) = inputs(&variant);
        let ports = if unit.api.series.later {
            // (those whose pod is there: they can be turned on)
            let there = |p: &usize| unit.port(*p as i32, Some(LEVEL)).is_ok() && unit.port(*p as i32, None).is_ok();
            (0..2).filter(there).collect()
        } else {
            (0..logic / 8).collect()
        };
        let known = unit.api.series.bits;
        if let Some(b) = set.get("bits").and_then(|b| b.as_str()).filter(|b| *b != "8")
            && !known.iter().any(|k| k.0 == b)
        {
            let of: Vec<&str> = known.iter().map(|k| k.0).collect();
            return Err(Error::Value(if of.is_empty() {
                format!("picoscope: bits={b}: a {variant} has no such setting")
            } else {
                format!("picoscope: bits={b}: a {variant} takes one of {}", of.join(", "))
            }));
        }
        Ok(Scope {
            serial: unit.info(4)?,
            library: unit.info(0)?,
            unit,
            variant,
            analog,
            ports,
            set,
            room: HashMap::new(),
            ahead: Ahead::default(),
        })
    }

    /// An input so turned on, checked against what the scope allows.
    fn turned(&self, ch: usize, set: Input, probe: f64) -> Result<Input> {
        if set.add == 0.0 {
            return Ok(set);
        }
        let id = (b'A' + ch as u8) as char;
        let none = || {
            Err(Error::Value(format!(
                "picoscope: offset_{id}: this one's ranges are around 0 V"
            )))
        };
        if !self.unit.api.series.offsets() {
            return none();
        }
        let Some((least, most)) = self.unit.adds(&set)? else {
            return Ok(set);
        };
        if least == 0.0 && most == 0.0 {
            return none();
        }
        // (a hair past them is the rounding of theirs)
        let hair = 1e-6 * set.volts;
        if set.add < least - hair || set.add > most + hair {
            let tip = |v: f64| (-v * probe * 1e4).round() / 1e4;
            return Err(Error::Value(format!(
                "picoscope: offset_{id}={}: with a range of ±{} V its middle can be {} to {} V",
                tip(set.add),
                set.volts * probe,
                tip(most),
                tip(least)
            )));
        }
        Ok(set)
    }

    /// Its inputs are of ±0.1 V into 50 ohms, and nothing else.
    fn one_way(&self) -> bool {
        self.variant.starts_with("6407")
    }

    /// A setting: the request's, the address's, or what it is without either.
    fn chosen(&self, req: Option<&Request>, key: &str, else_: &str) -> String {
        let asked = req.and_then(|r| r.options.get(key)).or(self.set.get(key));
        asked.and_then(|v| v.as_str()).unwrap_or(else_).to_string()
    }
    /// The same of the middle of a range.
    fn middle(&self, req: Option<&Request>, ch: usize) -> f64 {
        let key = offset_key(ch);
        let asked = req.and_then(|r| r.options.get(&key)).or(self.set.get(&key));
        asked.and_then(|v| v.as_f64()).unwrap_or(0.0)
    }
    /// The same of the limit of its bandwidth (None: it has none).
    fn limited(&self, req: Option<&Request>) -> Option<bool> {
        let asked = req.and_then(|r| r.options.get(LIMIT)).or(self.set.get(LIMIT));
        let has = self.unit.api.series.limits(&self.variant);
        has.then(|| asked.and_then(|v| v.as_bool()).unwrap_or(false))
    }

    fn turn(&self, on: &On, level: f64) -> Result<()> {
        // (off first: some only go together with fewer others)
        for ch in 0..self.analog {
            if !on.analog.iter().any(|a| a.0 == ch) {
                self.unit.channel(ch as i32, None)?;
            }
        }
        for port in self.ports.iter().filter(|p| !on.ports.contains(p)) {
            self.unit.port(*port as i32, None)?;
        }
        for &(ch, input) in &on.analog {
            self.unit.channel(ch as i32, Some(input))?;
        }
        for &port in &on.ports {
            self.unit.port(port as i32, Some(level))?;
        }
        Ok(())
    }

    /// The fastest its clock goes with the inputs that are on.
    fn fastest(&self, samples: u64) -> Result<Timebase> {
        for n in 0..16 {
            if let Some(t) = self.unit.timebase(n, samples)? {
                return Ok(t);
            }
        }
        Err(Error::Value(
            "the PicoScope takes no sampling rate with these lines: fewer of them, or fewer bits".into(),
        ))
    }

    /// The clock's setting nearest to `hz`: the time between samples grows with its number.
    fn nearest(&self, hz: u64, samples: u64) -> Result<Timebase> {
        let want = 1e9 / hz.max(1) as f64;
        let at = |n: u32| self.unit.timebase(n, samples);
        let mut below = self.fastest(samples)?;
        if below.ns > want * 1.01 {
            return Err(Error::Value(format!(
                "{hz} Hz: the PicoScope takes {} Hz at most with these lines",
                rate_of(below.ns * 1e-9)?.round()
            )));
        }
        if below.ns >= want {
            return Ok(below);
        }
        // the first setting as slow as asked, or slower: past it by doubling (or past the last there is), then between
        let slow = || Error::Value(format!("{hz} Hz: slower than the PicoScope's clock goes"));
        let mut step = 1u32;
        let (mut past, mut above) = loop {
            let n = below.n.saturating_add(step);
            match at(n)? {
                Some(t) if t.ns < want && n < u32::MAX => below = t,
                Some(t) if t.ns < want => return Err(slow()),
                got => break (n, got),
            }
            step = step.saturating_mul(2);
        };
        while past - below.n > 1 {
            let n = below.n + (past - below.n) / 2;
            match at(n)? {
                Some(t) if t.ns < want => below = t,
                got => (above, past) = (got, n),
            }
        }
        let above = above.ok_or_else(slow)?;
        Ok(if want / below.ns < above.ns / want {
            below
        } else {
            above
        })
    }

    /// Where the samples of those read go, those of a part of its memory.
    fn rooms(&mut self, of: &[i32], len: usize, part: u64) -> Result<()> {
        for source in self.room.keys() {
            if !of.contains(source) {
                // SAFETY: an empty one takes the room back
                unsafe { self.unit.buffer(*source, &mut [], false, part) }.ok();
            }
        }
        // (one too small is let go only once the library has the other in its place)
        let mut before = vec![];
        for (k, source) in of.iter().enumerate() {
            let room = self.room.entry(*source).or_default();
            if room.len() < len {
                before.push(std::mem::replace(room, vec![0; len.max(AT_ONCE)]));
            }
            // SAFETY: the room stays as it is until another is given, and is dropped after the scope is closed (`unit`
            // before it)
            unsafe { self.unit.buffer(*source, &mut room[..len], k == 0, part) }?;
        }
        Ok(())
    }

    /// Where a part is among those read together: read now, with those after it, where it is not there yet. `None`:
    /// it is to be read by itself.
    fn read_ahead(&mut self, of: &[i32], n: usize, (part, parts): (u64, u64)) -> Option<usize> {
        let a = &self.ahead;
        if a.n == n && (a.from..a.from + a.over.len() as u64).contains(&part) {
            return Some((part - a.from) as usize);
        }
        let many = (parts - part).min((AT_ONCE / n.max(1)) as u64).min(PARTS_AT_ONCE);
        if a.alone || many < 2 || !self.unit.reads_many() {
            return None;
        }
        let got = self.read_together(of, n, part, many);
        // (each part's room is taken back: a part read by itself has another)
        for k in part..part + many {
            for source in of {
                // SAFETY: an empty one takes the room back
                unsafe { self.unit.buffer(*source, &mut [], false, k) }.ok();
            }
        }
        match got {
            Ok((all, over)) if all == n => {
                (self.ahead.from, self.ahead.n, self.ahead.over) = (part, n, over);
                Some(0)
            }
            _ => {
                self.ahead.over.clear();
                self.ahead.alone = true;
                None
            }
        }
    }
    fn read_together(&mut self, of: &[i32], n: usize, part: u64, many: u64) -> Result<(usize, Vec<i16>)> {
        for source in self.room.keys().filter(|s| !of.contains(s)) {
            // SAFETY: an empty one takes the room back
            unsafe { self.unit.buffer(*source, &mut [], false, part) }.ok();
        }
        // (one too small is let go only once the library has the other in its place)
        let mut before = vec![];
        let len = n * many as usize;
        for source in of {
            let room = self.ahead.room.entry(*source).or_default();
            if room.len() < len {
                before.push(std::mem::replace(room, vec![0; len]));
            }
        }
        let mut first = true;
        for k in 0..many as usize {
            for source in of {
                let room = self.ahead.room.get_mut(source).expect("made above");
                // SAFETY: as in `rooms`
                unsafe {
                    self.unit
                        .buffer(*source, &mut room[k * n..][..n], first, part + k as u64)
                }?;
                first = false;
            }
        }
        self.unit.values_of(part, many, n)
    }

    /// Waits for what it was started to take, `parts` blocks of `seconds` each: how many there are, and why no more.
    fn taken(&mut self, seconds: f64, parts: u64, req: &Request, ctl: &Ctl) -> Result<(u64, Option<Short>)> {
        let t0 = Instant::now();
        // (the last there was, when it was seen, and when it was looked for)
        let (mut last, mut asked) = ((0u64, t0), t0);
        while !self.unit.ready()? {
            let el = t0.elapsed().as_secs_f64();
            ctl.tell(&Progress {
                stage: Stage::Taking,
                elapsed_s: el,
                bytes: 0,
                of_bytes: None,
                backlog: 0,
                losses: 0,
            });
            if parts > 1 && asked.elapsed() > Duration::from_millis(100) {
                // (one that does not tell while it runs is waited for all the same)
                let n = self.unit.filled().unwrap_or(last.0);
                asked = Instant::now();
                if n != last.0 {
                    last = (n, asked);
                }
            }
            let short = if ctl.stopped() {
                Short::Stopped
            } else if req.trigger.is_some() && last.1.elapsed().as_secs_f64() > req.timeout_s + seconds {
                Short::NoTrigger
            } else if req.trigger.is_none() && el > seconds * 1.5 * parts as f64 + 10.0 {
                self.unit.stop()?;
                return Err(Error::Timeout("the PicoScope does not end its capture".into()));
            } else {
                std::thread::sleep(Duration::from_millis(5));
                continue;
            };
            self.unit.stop()?;
            // those taken before that are there (the last of them over some time before it was stopped)
            ctl.idle();
            let n = if parts > 1 { self.unit.filled()?.min(parts) } else { 0 };
            return match short {
                _ if n > 0 => Ok((n, Some(short))),
                Short::Stopped => Err(Error::Runtime(
                    "the PicoScope: stopped before it had taken its samples".into(),
                )),
                Short::NoTrigger => Err(Error::Timeout(format!(
                    "the PicoScope: no trigger came in {} s (--timeout)",
                    req.timeout_s
                ))),
            };
        }
        Ok((parts, None))
    }

    /// The scope set as `req` asks: what is on, its ranges, its bits.
    fn set_up(&mut self, req: &Request) -> Result<SetUp> {
        let ranges: [usize; INPUTS] = std::array::from_fn(|ch| {
            let v = self.chosen(Some(req), &range_key(ch), RANGE);
            RANGES.iter().position(|r| r.0 == v).unwrap_or(8)
        });
        let probes: [f64; INPUTS] =
            std::array::from_fn(|ch| self.chosen(Some(req), &probe_key(ch), "1").parse().unwrap_or(1.0));
        let middles: [f64; INPUTS] = std::array::from_fn(|ch| self.middle(Some(req), ch));
        let coupling = self.chosen(Some(req), "coupling", "dc");
        let by = COUPLING.iter().find(|c| c.0 == coupling).map_or(1, |c| c.1);
        let limited = self.limited(Some(req));
        let mut on = On {
            analog: vec![],
            ports: vec![],
        };
        for (_, id, _) in &req.analog {
            let ch = input(id).ok_or_else(|| Error::Value(format!("picoscope: {id}: no analog input")))?;
            if !on.analog.iter().any(|a| a.0 == ch) {
                let set = Input {
                    coupling: by,
                    range: ranges[ch] as i32,
                    volts: RANGES[ranges[ch]].1,
                    add: -middles[ch] / probes[ch],
                    limited,
                };
                on.analog.push((ch, self.turned(ch, set, probes[ch])?));
            }
        }
        for (_, id) in &req.channels {
            let port = digital(id)? / 8;
            if !on.ports.contains(&port) {
                on.ports.push(port);
            }
        }
        let bits = self.chosen(Some(req), "bits", "8");
        let bits_of = self.unit.api.series.bits;
        let which = bits_of
            .iter()
            .find(|b| b.0 == bits)
            .or(bits_of.first())
            .map_or(0, |b| b.1);
        if !bits_of.is_empty() {
            self.unit.resolution(which)?;
        }
        self.turn(&on, req.threshold_v.unwrap_or(LEVEL))?;
        let full = self.unit.full(which)? as f64;
        Ok(SetUp {
            on,
            ranges,
            probes,
            middles,
            full,
            coupling,
            bits,
        })
    }

    /// What a recording says of its capture; `over`: the analog inputs that went past their range, a bit each.
    fn told(&self, req: &Request, set: &SetUp, over: i16) -> Map<String, Value> {
        let mut meta = Map::new();
        let pc: Map<String, Value> = req.channels.iter().map(|(n, id)| (n.clone(), json!(id))).collect();
        meta.insert("probe_channels".into(), Value::Object(pc));
        let mut facts = self.facts();
        if !set.on.ports.is_empty() {
            facts.insert("threshold_v".into(), json!(req.threshold_v.unwrap_or(LEVEL)));
        }
        if !set.on.analog.is_empty() {
            let each = |of: &dyn Fn(usize) -> f64| -> Value {
                let one = |a: &(usize, Input)| (((b'A' + a.0 as u8) as char).to_string(), json!(of(a.0)));
                Value::Object(set.on.analog.iter().map(one).collect())
            };
            facts.insert("range_v".into(), each(&|ch| set.most(ch)));
            if set.on.analog.iter().any(|a| set.probes[a.0] != 1.0) {
                facts.insert("divided_by".into(), each(&|ch| set.probes[ch]));
            }
            if set.on.analog.iter().any(|a| set.middles[a.0] != 0.0) {
                facts.insert("offset_v".into(), each(&|ch| set.middles[ch]));
            }
            if set.on.analog.iter().any(|a| a.1.limited == Some(true)) {
                facts.insert("bandwidth_limit_hz".into(), json!(20_000_000));
            }
            facts.insert("coupling".into(), json!(set.coupling));
            if !self.unit.api.series.bits.is_empty() {
                facts.insert("bits".into(), json!(set.bits.parse::<u32>().unwrap_or(8)));
            }
        }
        meta.insert("probe".into(), Value::Object(facts));
        let past: Vec<String> = req
            .analog
            .iter()
            .filter_map(|(name, id, _)| {
                let ch = input(id)?;
                (over >> ch & 1 == 1).then(|| {
                    format!(
                        "{name}: went past {}, the range of {id}{}, and is cut there",
                        set.takes(ch),
                        match set.probes[ch] {
                            1.0 => String::new(),
                            by => format!(" with its {by}x probe"),
                        }
                    )
                })
            })
            .collect();
        noted(&mut meta, past);
        meta
    }

    /// Whether it can be asked for, beyond what `Caps::check` sees.
    fn allows(&self, req: &Request) -> Result<()> {
        let no = |what: &str| Err(Error::Value(format!("picoscope: {what}")));
        if req.keep != Keep::All {
            return no("everything it takes is kept (no --keep losses)");
        }
        if req.mode != Mode::Stream && req.soft_trigger.is_some() {
            return no("a software trigger is of a stream (mode stream)");
        }
        if req.arm_now {
            return no("its trigger is looked for once the samples before it are taken (no arm now)");
        }
        if req.glitch_filter_ns.is_some() || req.input_hysteresis.is_some() {
            return no("no glitch filter and no hysteresis to set");
        }
        if req.analog_rate_hz.is_some_and(|r| r != req.rate_hz) || req.analog_samples.is_some_and(|n| n != req.samples)
        {
            return no("its analog inputs are sampled with its digital lines: one rate and one length for both");
        }
        if let Some((_, id, _)) = req.analog.iter().find(|a| a.2.is_some()) {
            return no(&format!(
                "{id}: an input's range is given in volts, in the source: picoscope:?{id}=2"
            ));
        }
        if req.mode != Mode::Stream && req.samples == 0 {
            return no("how many samples?");
        }
        Ok(())
    }
}

impl Device for Scope {
    fn facts(&self) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("driver".into(), json!("picoscope"));
        m.insert("model".into(), json!(format!("PicoScope {}", self.variant)));
        m.insert("serial".into(), json!(self.serial));
        m.insert("library".into(), json!(self.library));
        m
    }
    fn hold(&self) -> Hold {
        Hold::Lock {
            what: "the scope, open in PicoSDK".into(),
        }
    }
    fn caps(&mut self) -> Result<Caps> {
        // the fastest and the longest there is, asked of it with the fewest lines on; with more it takes less, which
        // a capture asks for its own
        let series = self.unit.api.series;
        let most = series.widest;
        let one_way = self.one_way();
        let has = |r: &&(&str, f64)| if one_way { r.0 == "0.1" } else { r.1 <= most };
        let ranges: Vec<String> = RANGES.iter().filter(has).map(|r| r.0.to_string()).collect();
        let (usual, by) = if one_way { ("0.1", 50) } else { (RANGE, 1) };
        let usual = RANGES.iter().position(|r| r.0 == usual).unwrap_or(8);
        let ask = |ports: Vec<usize>| -> Result<(RateLimit, Held)> {
            let lines = ports.len().max(1) * 8;
            let input = Input {
                coupling: by,
                range: usual as i32,
                volts: RANGES[usual].1,
                add: 0.0,
                limited: self.limited(None).map(|_| false),
            };
            let analog = if ports.is_empty() { vec![(0, input)] } else { vec![] };
            self.turn(&On { analog, ports }, LEVEL)?;
            let t = self.fastest(1)?;
            let max_hz = rate_of(t.ns * 1e-9)?.round() as u64;
            let held = Held {
                mode: Mode::OneShot,
                trigger: false,
                lines,
                max_hz,
                samples: t.most,
                seconds: None,
            };
            Ok((RateLimit { lines, max_hz }, held))
        };
        if !series.bits.is_empty() {
            self.unit.resolution(series.bits[0].1)?;
        }
        let mut both = vec![ask(self.ports.iter().copied().take(1).collect())?];
        if self.ports.len() > 1 {
            both.push(ask(self.ports.clone())?);
        }
        let choice = |key: &str, label: String, of: Vec<String>, default: String, unit: &str, help: &str| {
            OptionCap::new(key, &label, OptionKind::Choice(of), json!(default), unit, help)
        };
        let mut options = vec![OptionCap::new(
            "timeout_s",
            "Trigger timeout",
            OptionKind::Float {
                min: 0.01,
                max: 86_400.0,
            },
            json!(10.0),
            "s",
            "How long the trigger is waited for before the capture fails.",
        )];
        for ch in 0..self.analog {
            let key = range_key(ch);
            options.push(choice(
                &key,
                format!("{} range", (b'A' + ch as u8) as char),
                ranges.clone(),
                self.chosen(None, &key, RANGE),
                "V",
                "The volts the input takes to either side of 0; past them it is cut. Not every model has every one. \
                 With a 10x probe it is ten times as much at the probe's tip.",
            ));
        }
        for ch in (0..self.analog).filter(|_| series.offsets()) {
            options.push(OptionCap::new(
                &offset_key(ch),
                &format!("{} middle of the range", (b'A' + ch as u8) as char),
                OptionKind::Float {
                    min: -MIDDLE,
                    max: MIDDLE,
                },
                json!(self.middle(None, ch)),
                "V",
                "The voltage in the middle of the range, at the probe's tip: 1.65 V with a range of 2 V takes -0.35 to \
                 3.65 V, a 3.3 V signal in finer steps than a range of 5 V. How far it goes depends on the range.",
            ));
        }
        for ch in 0..self.analog {
            let key = probe_key(ch);
            options.push(choice(
                &key,
                format!("{} probe", (b'A' + ch as u8) as char),
                PROBES.map(String::from).to_vec(),
                self.chosen(None, &key, "1"),
                "x",
                "What the probe on the input divides by, as its switch says (1x, 10x): the voltages are recorded as they \
                 are at its tip.",
            ));
        }
        let couplings = &COUPLING[if one_way { 2 } else { 0 }..if series.fifty() { 3 } else { 2 }];
        options.push(choice(
            "coupling",
            "Coupling".into(),
            couplings.iter().map(|c| c.0.to_string()).collect(),
            self.chosen(None, "coupling", "dc"),
            "",
            if series.fifty() {
                "dc: the voltage as it is; ac: without its steady part; dc50: as it is, into 50 ohms."
            } else {
                "dc: the voltage as it is; ac: without its steady part."
            },
        ));
        if series.limits(&self.variant) {
            options.push(OptionCap::new(
                LIMIT,
                "20 MHz bandwidth limit",
                OptionKind::Bool,
                json!(self.limited(None).unwrap_or(false)),
                "",
                "The scope's own filter: what is faster than 20 MHz, most of it noise, is left out of the voltages.",
            ));
        }
        if !series.bits.is_empty() {
            options.push(choice(
                "bits",
                "Bits a value".into(),
                series.bits.iter().map(|b| b.0.to_string()).collect(),
                self.chosen(None, "bits", "8"),
                "",
                if series.later {
                    "More bits: a finer voltage, at a lower rate and with fewer inputs at once."
                } else {
                    "More bits: a finer voltage, at a lower rate; 15 takes two inputs, 16 one."
                },
            ));
        }
        let line = |id: String, analog| LineCap { id, analog };
        let eights = self.ports.len().max(1);
        let streams = StreamCaps {
            limits: (1..=eights)
                .map(|n| RateLimit {
                    lines: n * 8,
                    max_hz: series.streams(n),
                })
                .collect(),
            sample_bits: vec![(8, 8), (16, 16)],
            ..StreamCaps::default()
        };
        Ok(Caps {
            lines: self
                .ports
                .iter()
                .flat_map(|p| p * 8..p * 8 + 8)
                .map(|d| line(format!("D{d}"), false))
                .chain((0..self.analog).map(|c| line(((b'A' + c as u8) as char).to_string(), true)))
                .collect(),
            memory: Some(MemoryCaps {
                limits: both.iter().map(|b| b.0).collect(),
                held: both
                    .iter()
                    .flat_map(|b| [Mode::OneShot, Mode::Repeat].map(|mode| Held { mode, ..b.1 }))
                    .flat_map(|h| [h, Held { trigger: true, ..h }])
                    .filter(|h| h.mode == Mode::OneShot || !series.first())
                    .collect(),
                pretrigger: true,
                ..MemoryCaps::default()
            }),
            stream: Some(streams),
            modes: if series.first() {
                vec![Mode::OneShot, Mode::Stream]
            } else {
                vec![Mode::OneShot, Mode::Stream, Mode::Repeat]
            },
            repeats_analog: true,
            triggers: ["rise", "fall", "both", "high", "low"].map(String::from).to_vec(),
            external: series.external(&self.variant).then_some(External {
                volts: Some((-api::EXTERNAL_VOLTS, api::EXTERNAL_VOLTS)),
            }),
            thresholds: if !self.ports.is_empty() {
                Thresholds::Range {
                    min: -5.0,
                    max: 5.0,
                    step: 0.01,
                }
            } else {
                Thresholds::Fixed
            },
            options,
            ..Caps::default()
        })
    }

    fn capture(&mut self, req: &Request, ctl: &Ctl) -> Result<Acquired> {
        self.allows(req)?;
        self.caps()?.check(req)?;
        if req.mode == Mode::Stream {
            return self.stream(req, ctl);
        }
        if req.mode == Mode::Repeat {
            // its memory whole again after it, whatever became of it
            let got = self.blocks(req, ctl);
            let whole = self.unit.parts(1);
            let mut got = got?;
            if let Err(e) = whole {
                wireskein_capture::parts::end_error(&mut got.meta, e.to_string());
            }
            return Ok(got);
        }
        self.blocks(req, ctl)
    }

    fn close(self: Box<Self>) -> Result<()> {
        Ok(())
    }
}

/// A block read: its lines, how many samples, and the inputs that went past their range.
type Block = (Vec<Chan>, u64, i16);

impl Scope {
    /// One block of its memory, or as many as it is divided into.
    fn blocks(&mut self, req: &Request, ctl: &Ctl) -> Result<Acquired> {
        let set = self.set_up(req)?;
        let full = set.full;
        let parts = req.segments.unwrap_or(1);
        if req.mode == Mode::Repeat {
            // (once it is set: how many it takes depends on the bits a value has)
            self.unit.parts(parts)?;
        }

        let clock = self.nearest(req.rate_hz, req.samples)?;
        if req.samples > clock.most {
            return Err(Error::Value(format!(
                "{} samples: the PicoScope keeps {} with these lines{}",
                req.samples,
                clock.most,
                if parts > 1 {
                    format!(" in each of {parts} acquisitions")
                } else {
                    String::new()
                }
            )));
        }
        let (tick_hz, hz) = tick_of(clock.ns)?;

        let trigger = match &req.trigger {
            None => Trigger::None,
            Some((name, kind)) => {
                if let Some((_, id)) = req.channels.iter().find(|c| &c.0 == name) {
                    let how = ["low", "high", "rise", "fall", "both"].iter().position(|k| k == kind);
                    Trigger::Digital(digital(id)? as i32, how.unwrap_or(2) as i32 + 1)
                } else if req.external() {
                    let v = req.trigger_volts.unwrap_or(0.0) / api::EXTERNAL_VOLTS;
                    let how = 2 + (kind == "fall") as i32;
                    Trigger::Analog(api::EXTERNAL_INPUT, (v * i16::MAX as f64).round() as i16, how)
                } else {
                    let id = req.analog.iter().find(|a| &a.0 == name).map_or("", |a| &a.1);
                    let ch = input(id).unwrap_or(0);
                    let most = set.most(ch);
                    let v = req.trigger_volts.unwrap_or(0.0);
                    let from = v - set.middles[ch];
                    if from.abs() > most {
                        return Err(Error::Value(format!(
                            "trigger {name}:{kind}:{v}: past the input's range ({})",
                            set.takes(ch)
                        )));
                    }
                    let how = ["high", "low", "rise", "fall"].iter().position(|k| k == kind);
                    if self.unit.api.series.first() && !matches!(how, Some(2 | 3)) {
                        return Err(Error::Value(format!(
                            "trigger {name}:{kind}: a {} triggers as the voltage rises or falls",
                            self.variant
                        )));
                    }
                    Trigger::Analog(ch as i32, (from / most * full).round() as i16, how.unwrap_or(2) as i32)
                }
            }
        };
        let n = req.samples;
        let before = match trigger {
            Trigger::None => 0,
            _ => req.pretrigger.unwrap_or(0).min(n - 1),
        };
        self.unit.trigger(trigger, !self.ports.is_empty(), (before, n))?;
        ctl.starting();
        self.unit.run(before, n - before, clock.n)?;
        let (there, short) = self.taken(n as f64 / hz, parts, req, ctl)?;

        let t0 = Instant::now();
        let read = |s: &mut Scope, part: u64| s.block(req, &set, tick_hz, (part, there), t0, ctl);
        if req.mode != Mode::Repeat {
            let (channels, have, over) = read(self, 0)?;
            self.unit.stop()?;
            if have == 0 {
                return Err(Error::Runtime("the PicoScope holds no samples".into()));
            }
            let mut meta = self.told(req, &set, over);
            if trigger != Trigger::None {
                meta.insert("trigger_tick".into(), json!(before));
            }
            let lost = if have < n {
                vec![Loss::new(
                    0,
                    format!("the PicoScope gave {have} of its {n} samples"),
                    true,
                )]
            } else {
                vec![]
            };
            return Ok(Acquired {
                tick_hz,
                channels,
                meta,
                parts: None,
                lost,
                layout: "timeline".into(),
                temp_dir: None,
                samples: Some(have),
            });
        }

        let (mut all, mut lost, mut past) = (vec![], vec![], 0i16);
        self.ahead.over.clear();
        self.ahead.alone = false;
        for part in 0..there {
            let (channels, have, over) = read(self, part)?;
            past |= over;
            if have == 0 {
                lost.push(Loss::new(part as i64 - 1, "the PicoScope holds no more samples", true));
                break;
            }
            let mut meta = Map::new();
            if trigger != Trigger::None {
                meta.insert("trigger_tick".into(), json!(before));
            }
            all.push(Part {
                channels,
                meta,
                tick0: None,
                samples: Some(have),
            });
            if have < n {
                let why = format!("the PicoScope gave {have} of its {n} samples");
                lost.push(Loss::new(part as i64, why, false));
            }
        }
        if all.is_empty() {
            return Err(Error::Runtime("the PicoScope holds no samples".into()));
        }
        // where each is from the first, of one that says when its triggers came (none before the end of the one before)
        let times = (trigger != Trigger::None && all.len() > 1)
            .then(|| self.unit.trigger_times(all.len() as u64))
            .flatten()
            .filter(|t| t.windows(2).all(|w| w[1] - w[0] >= n && w[1] <= i64::MAX as u64));
        self.unit.stop()?;
        let mut meta = self.told(req, &set, past);
        match &times {
            Some(times) => {
                for (p, t) in all.iter_mut().zip(times) {
                    p.tick0 = Some(*t as i64);
                }
            }
            None if all.len() > 1 => noted(
                &mut meta,
                vec![format!(
                    "how long it was from one acquisition to the next is not known: {}",
                    if trigger == Trigger::None {
                        "the scope tells it of triggers alone"
                    } else {
                        "this scope does not tell"
                    }
                )],
            ),
            None => {}
        }
        match short {
            Some(Short::Stopped) => noted(
                &mut meta,
                vec![format!("stopped after {there} of {parts} acquisitions")],
            ),
            Some(Short::NoTrigger) => lost.push(Loss::new(
                all.len() as i64 - 1,
                format!(
                    "no trigger came in {} s (--timeout): {there} of {parts} acquisitions",
                    req.timeout_s
                ),
                true,
            )),
            None => {}
        }
        Ok(Acquired {
            tick_hz,
            channels: all[0].channels.clone(),
            meta,
            parts: Some(all),
            lost,
            layout: "segments".into(),
            temp_dir: None,
            samples: None,
        })
    }

    /// The samples of a part (`of`: which, of how many) read out, some at a time.
    fn block(
        &mut self,
        req: &Request,
        set: &SetUp,
        tick_hz: (u64, u64),
        of: (u64, u64),
        t0: Instant,
        ctl: &Ctl,
    ) -> Result<Block> {
        let (n, (part, parts)) = (req.samples, of);
        let sources = set.on.sources();
        let ahead = match req.mode {
            Mode::Repeat => self.read_ahead(&sources, n as usize, (part, parts)),
            _ => None,
        };
        if ahead.is_none() {
            self.rooms(&sources, AT_ONCE.min(n as usize), part)?;
        }
        let mut bits: Vec<Vec<u8>> = vec![Vec::with_capacity(n.div_ceil(8) as usize); req.channels.len()];
        let kept: Vec<Kept> = req.analog.iter().map(|a| set.kept(&a.1)).collect();
        let mut volts: Vec<Vec<u8>> = vec![vec![]; req.analog.len()];
        let (mut have, mut over) = (0u64, 0i16);
        while have < n {
            let want = AT_ONCE.min((n - have) as usize);
            let (got, past) = match ahead {
                Some(k) => (want, self.ahead.over[k]),
                None => self.unit.values(part, have, want)?,
            };
            let got = got.min(want);
            let room = |source: i32| match ahead {
                Some(k) => &self.ahead.room[&source][k * want..][..got],
                None => &self.room[&source][..got],
            };
            over |= past;
            for s in &sources {
                samples(api::OF, &format!("samples of {s}"), room(*s));
            }
            for ((_, id), to) in req.channels.iter().zip(&mut bits) {
                let d = digital(id)?;
                let from = room(api::port_source(d as i32 / 8));
                let of = |eight: &[i16]| {
                    let bit = |(k, v): (usize, &i16)| ((*v >> (d % 8) & 1) as u8) << k;
                    eight.iter().enumerate().map(bit).fold(0, |a, b| a | b)
                };
                to.extend(from.chunks(8).map(of));
            }
            for (((_, id, _), how), to) in req.analog.iter().zip(&kept).zip(&mut volts) {
                how.add(room(input(id).unwrap_or(0) as i32), to);
            }
            have += got as u64;
            let each = 2 * sources.len() as u64;
            ctl.tell(&Progress {
                stage: Stage::Reading,
                elapsed_s: t0.elapsed().as_secs_f64(),
                bytes: (part * n + have) * each,
                of_bytes: Some(parts * n * each),
                backlog: 0,
                losses: 0,
            });
            if ctl.stopped() && req.mode != Mode::Repeat {
                self.unit.stop()?;
                return Err(Error::Runtime(
                    "the PicoScope: stopped while its memory was read".into(),
                ));
            }
            if got < want {
                break;
            }
        }
        if part > 0 && ahead.is_none() {
            for source in &sources {
                // SAFETY: an empty one takes the room back (the next part's is given anew)
                unsafe { self.unit.buffer(*source, &mut [], false, part) }.ok();
            }
        }
        let mut channels = vec![];
        for ((name, id), data) in req.channels.iter().zip(bits) {
            channels.push(Chan::Bits {
                name: name.clone(),
                data: Data::Mem(data),
                n: have,
                step: 1,
                pin: digital(id)? as u16,
            });
        }
        for (((name, _, _), how), data) in req.analog.iter().zip(&kept).zip(volts) {
            channels.push(Chan::Analog(Box::new(AnalogChan {
                name: name.clone(),
                data,
                n: have,
                rate: Ratio::new(tick_hz.0 as i128, tick_hz.1 as i128),
                t0: Ratio::int(0),
                width: how.width,
                value_bits: None,
                zero: Some(how.zero),
                scale_nv: Some(how.scale_nv),
                unit: "V",
                float: false,
                acquisition: Map::new(),
            })));
        }
        Ok((channels, have, over))
    }
}

#[cfg(test)]
#[path = "picoscope/tests.rs"]
mod tests;
