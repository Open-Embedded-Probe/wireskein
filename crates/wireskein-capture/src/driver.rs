//! A capture device's driver: how WireSkein finds a device, opens and holds it, asks what it can do, captures from
//! it (one-shot, repeat, stream), stops and closes it. Every kind of device (`oep`, `demo`, ...) is one `Driver`;
//! the built-in kinds are WireSkein's own (nothing is plugged in from outside), listed by wireskein-sources.
//!
//! Two shapes of device are told apart by what they can do (`Caps`): one that sends its samples as it takes them
//! (`Caps::stream`: the host must keep up, its limit a rate in bytes) and one that keeps them in its own memory and
//! is read out once done (`Caps::memory`: the memory bounds how long, a trigger with samples kept before it). A
//! device may need its firmware or FPGA configuration sent each time it is opened (`Caps::firmware`): WireSkein does
//! not ship such files; `find_firmware` looks for them where the user put them (or where the vendor's application
//! installed them) and says plainly where it looked when they are not there.

use crate::error::{Error, Result};
use crate::parts::Acquired;
pub use crate::request::Field;
use crate::request::{Mode, Refused, Request};
use serde_json::{Map, Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// A kind of device.
pub trait Driver: Send + Sync {
    /// the kind's name, the source's prefix (`oep` in `oep:oep://30eda0123456`)
    fn kind(&self) -> &'static str;
    /// one line: what it is and the address forms it opens
    fn about(&self) -> &'static str;
    /// the devices of this kind that can be seen now (those a host cannot list, e.g. on a network, are not)
    fn list(&self) -> Result<Vec<Found>>;
    /// where `list` found nothing: what may be missing, for one who asked for this kind alone
    fn none(&self) -> Option<String> {
        None
    }
    /// the device at `address` (the source without `<kind>:`), opened and held for `how.owner`
    fn open(&self, address: &str, how: &Open) -> Result<Box<dyn Device>>;
}

/// An open device, held until closed (or dropped).
pub trait Device: Send {
    /// what it says about itself (model, serial, firmware, ...): the capture's meta.probe
    fn facts(&self) -> Map<String, Value>;
    /// how it is held against other users
    fn hold(&self) -> Hold;
    /// what it can do (a device that must be asked asks it)
    fn caps(&mut self) -> Result<Caps>;
    /// one capture: the request checked against what it can do, set on the device, started, taken, stopped and put
    /// together; `ctl` stops it early and hears how it goes. Data lost on the way is in the result's `lost` (a
    /// failure, what was taken kept), not an error.
    fn capture(&mut self, req: &Request, ctl: &Ctl) -> Result<Acquired>;
    /// let it go (the hold with it)
    fn close(self: Box<Self>) -> Result<()>;
}

/// A device that can be opened: its source (`<kind>:<address>`), a label to show, and what it said.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub source: String,
    pub label: String,
    pub facts: Map<String, Value>,
}

impl Found {
    pub fn to_json(&self) -> Value {
        json!({"source": self.source, "label": self.label, "facts": self.facts})
    }
}

/// How a device is opened.
#[derive(Debug, Clone)]
pub struct Open {
    /// who holds it (an OEP lease's owner, shown to whoever finds it busy)
    pub owner: String,
    /// how long to wait for one who holds it to let it go
    pub wait: Duration,
}

impl Open {
    pub fn new(owner: &str) -> Open {
        Open {
            owner: owner.into(),
            wait: Duration::from_secs(5),
        }
    }
}

/// How a device is held against other users while open.
#[derive(Debug, Clone, PartialEq)]
pub enum Hold {
    /// not at all (a demo)
    None,
    /// a lease the device keeps (OEP: renewed while it runs, lapsing if the host dies), with its owner's name
    Lease { owner: String, ms: u32 },
    /// a lock the host keeps (a claimed USB interface, a tty's TIOCEXCL and flock, a lock file): what it is
    Lock { what: String },
}

impl Hold {
    pub fn to_json(&self) -> Value {
        match self {
            Hold::None => json!({"kind": "none"}),
            Hold::Lease { owner, ms } => json!({"kind": "lease", "owner": owner, "ms": ms}),
            Hold::Lock { what } => json!({"kind": "lock", "what": what}),
        }
    }
}

/// How fast it goes with this many lines on: up to `lines` lines, up to `max_hz` samples a second (a device whose
/// limit is its link or its memory's bandwidth goes faster with fewer lines).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RateLimit {
    pub lines: usize,
    pub max_hz: u64,
}

/// How much a device keeps of a capture in its own memory: a part of up to `samples` samples with up to `lines` lines
/// on, at up to `max_hz` samples a second, in `mode`, with a trigger to wait for or without (some keep more, or take
/// slower, when they wait for one).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Held {
    pub mode: Mode,
    pub trigger: bool,
    pub lines: usize,
    pub max_hz: u64,
    pub samples: u64,
    /// the longest it lasts, whatever the rate (None: no such bound): fewer samples at a lower rate
    pub seconds: Option<f64>,
}

/// The fastest of `limits` with `lines` lines on (None: more lines than any allows).
pub fn max_rate(limits: &[RateLimit], lines: usize) -> Option<u64> {
    limits.iter().filter(|l| lines <= l.lines).map(|l| l.max_hz).max()
}

/// A device that sends its samples as it takes them.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct StreamCaps {
    /// the lines it streams, by their ids (empty: any of the device's)
    pub lines: Vec<String>,
    /// the lines that go together, where not any do (a CH32's sampler reads one port at a time): two of different sets
    /// are not taken at once; a line in none is not known of (empty: any with any)
    pub together: Vec<Vec<String>>,
    pub limits: Vec<RateLimit>,
    /// the slowest it takes (0: none known)
    pub min_hz: u64,
    /// what its link carries at most, bytes a second (None: not known, or `limits` has it already)
    pub bytes_per_s: Option<u64>,
    /// how a sample crosses the link: bits a sample with up to so many lines on, fewest lines first (empty: the
    /// fewest whole bytes of 1, 2 or 4)
    pub sample_bits: Vec<(usize, usize)>,
    /// bytes it holds back itself while the host is late (None: not known)
    pub buffer_bytes: Option<u64>,
    /// whether a one-shot sent as it is taken keeps samples before its trigger
    pub pretrigger: bool,
}

impl StreamCaps {
    /// The bits a sample of `lines` lines crosses the link in.
    pub fn bits(&self, lines: usize) -> usize {
        self.sample_bits
            .iter()
            .find(|(n, _)| lines <= *n)
            .map(|(_, b)| *b)
            .unwrap_or_else(|| crate::packed::Packing::bytes_for(lines.max(1)).width)
            .max(1)
    }
    /// The fastest its link carries with `lines` lines on (None: the link's speed is not known).
    pub fn link_hz(&self, lines: usize) -> Option<u64> {
        self.bytes_per_s.map(|b| b.saturating_mul(8) / self.bits(lines) as u64)
    }
}

/// A device that keeps its samples in its own memory and is read out once done.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct MemoryCaps {
    /// the lines it keeps in it, by their ids (empty: any of the device's)
    pub lines: Vec<String>,
    /// the lines that go together, where not any do (a CH32's sampler reads one port at a time): two of different sets
    /// are not taken at once; a line in none is not known of (empty: any with any)
    pub together: Vec<Vec<String>>,
    pub limits: Vec<RateLimit>,
    /// the slowest it takes (0: none known)
    pub min_hz: u64,
    /// its memory for samples, in bytes (None: it has one, how large is not known)
    pub bytes: Option<u64>,
    /// what it keeps by the mode, the lines, the rate and the trigger, where it says so
    pub held: Vec<Held>,
    /// how a sample of `lines` lines is packed in it: bits a sample, the fewest whole bytes of 1, 2 or 4 (None)
    /// or a width of its own
    pub sample_bits: Option<usize>,
    /// whether samples before a trigger are kept (how many: the request's pretrigger)
    pub pretrigger: bool,
}

impl MemoryCaps {
    /// The most samples its memory keeps with `lines` lines on (None: not known).
    pub fn samples_for(&self, lines: usize) -> Option<u64> {
        let bits = self
            .sample_bits
            .unwrap_or_else(|| crate::packed::Packing::bytes_for(lines.max(1)).width) as u64;
        Some(self.bytes?.saturating_mul(8) / bits.max(1))
    }
    /// What it says it keeps in `mode` with `lines` lines on, with a trigger or without.
    fn held(&self, mode: Mode, lines: usize, trigger: bool) -> impl Iterator<Item = &Held> {
        self.held
            .iter()
            .filter(move |h| h.mode == mode && h.trigger == trigger && lines <= h.lines)
    }
    /// The most samples of a part (one of `segments`) at `rate_hz` (None: not known).
    pub fn part_samples(&self, mode: Mode, lines: usize, trigger: bool, rate_hz: u64, segments: u64) -> Option<u64> {
        let said = self
            .held(mode, lines, trigger)
            .filter(|h| rate_hz <= h.max_hz)
            .map(|h| match h.seconds {
                Some(s) => h.samples.min((s * rate_hz as f64).round() as u64),
                None => h.samples,
            })
            .max();
        let whole = self.samples_for(lines).map(|n| n / segments.max(1));
        match (said, whole) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }
}

/// The logic lines' threshold a device sets.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Thresholds {
    /// none to set (fixed by its hardware)
    #[default]
    Fixed,
    /// one of these, volts
    Steps(Vec<f64>),
    /// any from `min` to `max` volts in steps of `step`
    Range { min: f64, max: f64, step: f64 },
}

/// A file a device needs sent each time it is opened (its firmware, an FPGA configuration), which WireSkein does not
/// ship: the user's copy (often installed with the vendor's application).
#[derive(Debug, Clone, PartialEq)]
pub struct FirmwareNeed {
    /// the file's name
    pub file: String,
    /// what it is ("the FPGA configuration")
    pub what: String,
    /// where a user gets it ("installed with the vendor's application ...")
    pub from: String,
    /// where the vendor's application puts it, looked in last
    pub vendor_dirs: Vec<PathBuf>,
}

/// What values a device's option takes.
#[derive(Debug, Clone, PartialEq)]
pub enum OptionKind {
    Bool,
    /// a whole number from `min` to `max`
    Int {
        min: i64,
        max: i64,
    },
    /// a number from `min` to `max`
    Float {
        min: f64,
        max: f64,
    },
    /// one of these
    Choice(Vec<String>),
    /// a list of whole numbers each from `min` to `max` (empty: none)
    IntList {
        min: i64,
        max: i64,
    },
}

/// A setting of a capture a device takes beyond the form every device shares (`Caps::options`): a request's field
/// by its name (`Request::set_option`: `arm_now`, `timeout_s`, `glitch_filter_ns`, `input_hysteresis`, `fast`,
/// `analog_rate_hz`, `analog_samples`), or one of the device's own (`Request::options`). A form draws each from
/// this alone: no screen of its own for a device.
#[derive(Debug, Clone, PartialEq)]
pub struct OptionCap {
    pub key: String,
    /// what it is called, in a few words
    pub label: String,
    pub kind: OptionKind,
    /// its value when not set (`null`: none, the device's own)
    pub default: Value,
    /// its unit ("s", "ns", "Hz", "baud"; empty: none)
    pub unit: String,
    /// one or two sentences: what it does
    pub help: String,
}

impl OptionCap {
    pub fn new(key: &str, label: &str, kind: OptionKind, default: Value, unit: &str, help: &str) -> OptionCap {
        OptionCap {
            key: key.into(),
            label: label.into(),
            kind,
            default,
            unit: unit.into(),
            help: help.into(),
        }
    }
    /// Whether `v` is a value it takes (`null`: unset, always taken): the reason when not.
    pub fn check(&self, v: &Value) -> std::result::Result<(), String> {
        if v.is_null() {
            return Ok(());
        }
        let bad = |what: String| Err(format!("{} {v}: {what}", self.key));
        let int = |x: &Value, min: i64, max: i64| x.as_i64().filter(|n| (min..=max).contains(n)).is_some();
        match &self.kind {
            OptionKind::Bool if v.is_boolean() => Ok(()),
            OptionKind::Bool => bad("true or false".into()),
            OptionKind::Int { min, max } if int(v, *min, *max) => Ok(()),
            OptionKind::Int { min, max } => bad(format!("a whole number from {min} to {max}")),
            OptionKind::Float { min, max } if v.as_f64().is_some_and(|x| *min <= x && x <= *max) => Ok(()),
            OptionKind::Float { min, max } => bad(format!("a number from {min} to {max}")),
            OptionKind::Choice(c) if v.as_str().is_some_and(|s| c.iter().any(|x| x == s)) => Ok(()),
            OptionKind::Choice(c) => bad(format!("one of {}", c.join(", "))),
            OptionKind::IntList { min, max } if v.as_array().is_some_and(|a| a.iter().all(|x| int(x, *min, *max))) => {
                Ok(())
            }
            OptionKind::IntList { min, max } => bad(format!("a list of whole numbers from {min} to {max}")),
        }
    }
    pub fn to_json(&self) -> Value {
        let kind = match &self.kind {
            OptionKind::Bool => json!({"bool": {}}),
            OptionKind::Int { min, max } => json!({"int": [min, max]}),
            OptionKind::Float { min, max } => json!({"float": [min, max]}),
            OptionKind::Choice(c) => json!({"choice": c}),
            OptionKind::IntList { min, max } => json!({"ints": [min, max]}),
        };
        json!({"key": self.key, "label": self.label, "kind": kind, "default": self.default, "unit": self.unit,
               "help": self.help})
    }
}

/// One logic or analog line of a device.
#[derive(Debug, Clone, PartialEq)]
pub struct LineCap {
    /// the id a request names it by
    pub id: String,
    pub analog: bool,
}

/// What a device can do. A capture asked beyond it is refused with the reason (`Caps::check`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Caps {
    pub lines: Vec<LineCap>,
    /// it takes its lines from the first up to the last one on, whole (an FX2: a byte, or two once a line past D7 is
    /// on): what counts against its limits is where the last line on is, not how many are (`count`)
    pub from_first: bool,
    /// the rates it takes (empty: any up to its limits, the nearest it keeps taken)
    pub rates: Vec<u64>,
    pub stream: Option<StreamCaps>,
    pub memory: Option<MemoryCaps>,
    pub modes: Vec<Mode>,
    /// its analog lines too are taken in mode repeat (else: logic lines alone)
    pub repeats_analog: bool,
    /// trigger kinds on a logic line (empty: none)
    pub triggers: Vec<String>,
    /// It has an input for a trigger alone (`request::EXTERNAL`)
    pub external: Option<External>,
    pub thresholds: Thresholds,
    /// lines kept reduced over intervals (wireskein.sources.REDUCTIONS: empty for none)
    pub reductions: Vec<String>,
    /// files sent at each open
    pub firmware: Vec<FirmwareNeed>,
    /// the settings of a capture it takes beyond the shared form (named, with their type, range, default and help):
    /// a form draws them as they are, `check` refuses what is not among them or out of their range
    pub options: Vec<OptionCap>,
    /// anything else it says (facts, not settings)
    pub extra: Map<String, Value>,
}

/// Line ids as they are read, those numbered one after the other as a run: "PA0-PA15 PB3".
fn runs(ids: &[String]) -> String {
    let split = |id: &str| -> Option<(String, u64)> {
        let at = id.trim_end_matches(|c: char| c.is_ascii_digit()).len();
        Some((id[..at].to_string(), id[at..].parse().ok()?))
    };
    let mut out: Vec<(&str, &str)> = vec![];
    for id in ids {
        match out.last_mut() {
            Some((_, last)) if split(last).map(|(p, n)| (p, n + 1)) == split(id) && split(id).is_some() => *last = id,
            _ => out.push((id, id)),
        }
    }
    let said = |(a, b): &(&str, &str)| if a == b { a.to_string() } else { format!("{a}-{b}") };
    out.iter().map(said).collect::<Vec<_>>().join(" ")
}

/// A trigger's own input.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct External {
    /// Its level is given in volts, from the one to the other (None: it has a level of its own)
    pub volts: Option<(f64, f64)>,
}

impl External {
    fn check(&self, name: &str, kind: &str, volts: Option<f64>) -> std::result::Result<(), String> {
        match (self.volts, volts) {
            (Some(_), None) => Err(format!(
                "trigger {name}:{kind}: give the volts it crosses ({name}:{kind}:1.5)"
            )),
            (Some((least, most)), Some(v)) if !(least..=most).contains(&v) => Err(format!(
                "trigger {name}:{kind}:{v}: this input takes {least} to {most} V"
            )),
            (None, Some(_)) => Err(format!(
                "trigger {name}:{kind}: this input has a level of its own (no volts)"
            )),
            _ => Ok(()),
        }
    }
}

impl Caps {
    /// How many lines the ones on (by their ids) are to its limits: as many as they are, or up to the last of them
    /// (`from_first`).
    pub fn count<'a>(&self, on: impl Iterator<Item = &'a str>) -> usize {
        if !self.from_first {
            return on.count();
        }
        let logic: Vec<&str> = self.lines.iter().filter(|l| !l.analog).map(|l| l.id.as_str()).collect();
        on.map(|id| logic.iter().position(|l| *l == id).map_or(1, |k| k + 1))
            .max()
            .unwrap_or(0)
    }
    /// A trigger on the external input, where it has one, as it takes it (`Request::external`).
    fn external_check(&self, req: &Request) -> std::result::Result<(), Refused> {
        let Some((name, kind)) = req.trigger.as_ref().filter(|_| req.external()) else {
            return Ok(());
        };
        let none = || Err(format!("trigger {name}: this device has no external trigger input"));
        let got = self
            .external
            .map_or_else(none, |e| e.check(name, kind, req.trigger_volts));
        got.map_err(|why| Refused::new(Field::Trigger, why))
    }
    /// Whether a capture's samples cross the link as they are taken (a stream, or a one-shot of a device with no
    /// memory of its own): a host that is late loses them.
    pub fn live(&self, mode: Mode) -> bool {
        mode == Mode::Stream || self.memory.is_none()
    }
    /// The lines a capture in `mode` takes, by their ids (empty: any of the device's): some have a part that streams
    /// only a few of them.
    pub fn lines_of(&self, mode: Mode) -> &[String] {
        match (&self.stream, &self.memory) {
            (Some(s), _) if self.live(mode) => &s.lines,
            (_, Some(m)) if !self.live(mode) => &m.lines,
            _ => &[],
        }
    }
    /// The sets of lines a capture in `mode` takes together (empty: any with any).
    pub fn together(&self, mode: Mode) -> &[Vec<String>] {
        match (&self.stream, &self.memory) {
            (Some(s), _) if self.live(mode) => &s.together,
            (_, Some(m)) if !self.live(mode) => &m.together,
            _ => &[],
        }
    }
    /// Two of these lines that a capture in `mode` does not take at once.
    pub fn apart<'a>(&self, mode: Mode, on: impl Iterator<Item = &'a str>) -> Option<(&'a str, &'a str)> {
        let sets = self.together(mode);
        let mut first: Option<(&str, usize)> = None;
        for id in on {
            let Some(k) = sets.iter().position(|s| s.iter().any(|l| l == id)) else {
                continue;
            };
            match first {
                Some((a, of)) if of != k => return Some((a, id)),
                Some(_) => {}
                None => first = Some((id, k)),
            }
        }
        None
    }
    /// Whether it does `mode` with these lines on.
    pub fn does<'a>(&self, mode: Mode, on: impl Iterator<Item = &'a str>) -> bool {
        let of = self.lines_of(mode);
        let on: Vec<&str> = on.collect();
        self.modes.contains(&mode)
            && (of.is_empty() || on.iter().all(|id| of.iter().any(|l| l == id)))
            && self.apart(mode, on.into_iter()).is_none()
    }
    /// The fastest a capture can go with `lines` lines on (`count`): what the device takes, and where the samples
    /// cross the link as they are taken, what the link carries.
    pub fn ceiling(&self, mode: Mode, lines: usize, trigger: bool) -> Option<u64> {
        let most = self.max_rate(lines, mode == Mode::Stream)?;
        let least = if self.live(mode) {
            self.stream.as_ref().and_then(|s| s.link_hz(lines))
        } else {
            let m = self.memory.as_ref();
            m.and_then(|m| m.held(mode, lines, trigger).map(|h| h.max_hz).max())
        };
        Some(least.map_or(most, |l| most.min(l)))
    }
    /// The slowest it takes in `mode` (0: none known).
    pub fn min_rate(&self, mode: Mode) -> u64 {
        if self.live(mode) {
            self.stream.as_ref().map_or(0, |s| s.min_hz)
        } else {
            self.memory.as_ref().map_or(0, |m| m.min_hz)
        }
    }
    /// Whether samples before a one-shot's trigger can be kept.
    pub fn pretrigger(&self) -> bool {
        match &self.memory {
            Some(m) => m.pretrigger,
            None => self.stream.as_ref().is_some_and(|s| s.pretrigger),
        }
    }
    /// The fastest it takes with `lines` lines on, streaming or into its memory.
    pub fn max_rate(&self, lines: usize, stream: bool) -> Option<u64> {
        let limits = if stream {
            self.stream.as_ref().map(|s| &s.limits[..])
        } else {
            self.memory
                .as_ref()
                .map(|m| &m.limits[..])
                .or(self.stream.as_ref().map(|s| &s.limits[..]))
        };
        max_rate(limits.unwrap_or(&[]), lines)
    }

    /// Whether `req` is within what it can do: Error::Value with the reason when not.
    pub fn check(&self, req: &Request) -> Result<()> {
        self.check_field(req).map_err(Error::from)
    }

    /// The same checks (the request's own first), the reason with the field it is about (a form shows it there).
    pub fn check_field(&self, req: &Request) -> std::result::Result<(), Refused> {
        req.check_field()?;
        if req.soft_trigger.is_some() && self.stream.is_none() {
            return Err(Refused::new(
                Field::Trigger,
                "a software trigger needs a device that streams (this one keeps its samples in its own memory)",
            ));
        }
        let known: Vec<&str> = self.lines.iter().filter(|l| !l.analog).map(|l| l.id.as_str()).collect();
        for (name, id) in &req.channels {
            if !known.contains(&id.as_str()) {
                return Err(Refused::new(
                    Field::Lines,
                    format!(
                        "{name}={id}: no such line on this device (its lines: {})",
                        known.join(", ")
                    ),
                ));
            }
        }
        let aknown: Vec<&str> = self.lines.iter().filter(|l| l.analog).map(|l| l.id.as_str()).collect();
        for (name, id, _) in &req.analog {
            if !aknown.contains(&id.as_str()) {
                return Err(Refused::new(
                    Field::Lines,
                    format!(
                        "{name}={id}: no such analog line on this device{}",
                        if aknown.is_empty() {
                            " (it has none)".to_string()
                        } else {
                            format!(" (its analog lines: {})", aknown.join(", "))
                        }
                    ),
                ));
            }
        }
        if !self.modes.contains(&req.mode) {
            let can: Vec<&str> = self.modes.iter().map(|m| m.name()).collect();
            return Err(Refused::new(
                Field::Mode,
                format!("mode {}: this device does {}", req.mode.name(), can.join(", ")),
            ));
        }
        if req.mode == Mode::Repeat && !req.analog.is_empty() && !self.repeats_analog {
            return Err(Refused::new(
                Field::Lines,
                "repeat: this device takes logic lines only, no analog one",
            ));
        }
        let stream = req.mode == Mode::Stream;
        let of = self.lines_of(req.mode);
        if let Some((_, id)) = req
            .channels
            .iter()
            .find(|(_, id)| !of.is_empty() && !of.contains(id) && known.contains(&id.as_str()))
        {
            return Err(Refused::new(
                Field::Lines,
                format!(
                    "{id}: this device does not take it in mode {} (the lines it takes so: {})",
                    req.mode.name(),
                    of.join(", ")
                ),
            ));
        }
        if let Some((a, b)) = self.apart(req.mode, req.channels.iter().map(|(_, id)| id.as_str())) {
            let sets: Vec<String> = self.together(req.mode).iter().map(|s| runs(s)).collect();
            return Err(Refused::new(
                Field::Lines,
                format!(
                    "{a} and {b}: this device does not take them together in mode {} (choose from one of: {})",
                    req.mode.name(),
                    sets.join(" / ")
                ),
            ));
        }
        let on = req.channels.len();
        let n = self.count(req.channels.iter().map(|(_, id)| id.as_str()));
        if n > 0 {
            match self.max_rate(n, stream) {
                None => {
                    return Err(Refused::new(
                        Field::Lines,
                        format!(
                            "{on} lines: more than this device takes{}",
                            if stream { " streaming" } else { "" }
                        ),
                    ));
                }
                Some(max) if req.rate_hz > max => {
                    return Err(Refused::new(
                        Field::Rate,
                        format!(
                            "{} Hz with {on} lines{}: this device takes {max} Hz at most{}",
                            req.rate_hz,
                            if n > on {
                                format!(
                                    " up to {}",
                                    self.lines.iter().filter(|l| !l.analog).nth(n - 1).map_or("", |l| &l.id)
                                )
                            } else {
                                String::new()
                            },
                            if stream { " streaming" } else { "" }
                        ),
                    ));
                }
                _ => {}
            }
            let min = self.min_rate(req.mode);
            if req.rate_hz < min {
                return Err(Refused::new(
                    Field::Rate,
                    format!("{} Hz: this device takes {min} Hz at least", req.rate_hz),
                ));
            }
            if !self.rates.is_empty() && !self.rates.contains(&req.rate_hz) {
                return Err(Refused::new(
                    Field::Rate,
                    format!(
                        "{} Hz: this device takes {}",
                        req.rate_hz,
                        self.rates.iter().map(|r| r.to_string()).collect::<Vec<_>>().join(", ")
                    ),
                ));
            }
        }
        if !stream && let Some(m) = &self.memory {
            let segments = req.segments.unwrap_or(1);
            let want = req.samples.saturating_mul(segments);
            let keeps = |most: u64, how: &str| {
                Refused::new(
                    Field::Length,
                    format!("{want} samples of {on} lines: this device keeps {most} at most{how}"),
                )
            };
            if n > 0
                && let Some(most) = m.samples_for(n).filter(|most| want > *most)
            {
                return Err(keeps(
                    most,
                    &format!(" ({} bytes of memory)", m.bytes.unwrap_or_default()),
                ));
            }
            if n > 0
                && let Some(part) = m
                    .part_samples(req.mode, n, req.trigger.is_some(), req.rate_hz, 1)
                    .filter(|part| req.samples > *part)
            {
                return Err(keeps(
                    part.saturating_mul(segments),
                    if segments > 1 {
                        " in so many parts"
                    } else {
                        " at this rate"
                    },
                ));
            }
            if req.pretrigger.is_some_and(|p| p > 0) && !m.pretrigger {
                return Err(Refused::new(
                    Field::Pretrigger,
                    "a pretrigger: this device keeps no samples before its trigger",
                ));
            }
        }
        // (a device that only sends as it takes, asked for so many samples)
        if !stream
            && self.memory.is_none()
            && req.trigger.is_some()
            && req.pretrigger.is_some_and(|p| p > 0)
            && !self.pretrigger()
        {
            return Err(Refused::new(
                Field::Pretrigger,
                "a pretrigger: this device keeps no samples before its trigger",
            ));
        }
        self.external_check(req)?;
        if let Some((_, kind)) = req.trigger.as_ref().filter(|_| !req.external())
            && req.trigger_volts.is_none()
            && !self.triggers.contains(kind)
        {
            return Err(Refused::new(
                Field::Trigger,
                format!(
                    "trigger {kind}: this device {}",
                    if self.triggers.is_empty() {
                        "has no trigger".to_string()
                    } else {
                        format!("takes {}", self.triggers.join(", "))
                    }
                ),
            ));
        }
        for (name, (mode, _)) in &req.resolution {
            if !self.reductions.contains(mode) {
                return Err(Refused::new(
                    Field::Reductions,
                    format!("{name}: this device does not reduce a line ({mode})"),
                ));
            }
        }
        // the settings beyond the shared form: those it declares in their range; one of its own it does not declare
        // refused (a request's own fields it does not declare are left as they were: the device's to take or not)
        for o in &self.options {
            if let Some(v) = req.option_value(&o.key) {
                o.check(&v).map_err(|why| Refused::new(Field::of_option(&o.key), why))?;
            }
        }
        if let Some(key) = req.options.keys().find(|k| !self.options.iter().any(|o| &o.key == *k)) {
            return Err(Refused::new(
                Field::Other,
                format!(
                    "{key}: not a setting of this device{}",
                    if self.options.is_empty() {
                        String::new()
                    } else {
                        format!(
                            " (its own: {})",
                            self.options
                                .iter()
                                .map(|o| o.key.as_str())
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                    }
                ),
            ));
        }
        if let Some(v) = req.threshold_v {
            let ok = match &self.thresholds {
                Thresholds::Fixed => false,
                Thresholds::Steps(s) => s.iter().any(|x| (x - v).abs() < 1e-9),
                Thresholds::Range { min, max, .. } => *min <= v && v <= *max,
            };
            if !ok {
                return Err(Refused::new(
                    Field::Threshold,
                    format!(
                        "threshold {v} V: this device {}",
                        match &self.thresholds {
                            Thresholds::Fixed => "sets none".to_string(),
                            Thresholds::Steps(s) => format!("takes {s:?} V"),
                            Thresholds::Range { min, max, .. } => format!("takes {min} to {max} V"),
                        }
                    ),
                ));
            }
        }
        Ok(())
    }

    pub fn to_json(&self) -> Value {
        let lim = |l: &[RateLimit]| -> Value {
            l.iter()
                .map(|x| json!({"lines": x.lines, "max_hz": x.max_hz}))
                .collect()
        };
        json!({
            "lines": self.lines.iter().map(|l| json!({"id": l.id, "analog": l.analog})).collect::<Vec<_>>(),
            "from_first": self.from_first,
            "rates": self.rates,
            "stream": self.stream.as_ref().map(|s| json!({"lines": s.lines, "together": s.together, "limits": lim(&s.limits), "min_hz": s.min_hz, "bytes_per_s": s.bytes_per_s,
                                                           "sample_bits": s.sample_bits, "pretrigger": s.pretrigger,
                                                           "buffer_bytes": s.buffer_bytes})),
            "memory": self.memory.as_ref().map(|m| json!({"lines": m.lines, "together": m.together, "limits": lim(&m.limits), "min_hz": m.min_hz, "bytes": m.bytes,
                                                           "held": m.held.iter().map(|h| json!({
                                                               "mode": h.mode.name(), "trigger": h.trigger,
                                                               "lines": h.lines, "max_hz": h.max_hz,
                                                               "samples": h.samples, "seconds": h.seconds})).collect::<Vec<_>>(),
                                                           "sample_bits": m.sample_bits, "pretrigger": m.pretrigger})),
            "modes": self.modes.iter().map(|m| m.name()).collect::<Vec<_>>(),
            "triggers": self.triggers,
            "external": self.external.map(|e| json!({"volts": e.volts})),
            "thresholds": match &self.thresholds {
                Thresholds::Fixed => Value::Null,
                Thresholds::Steps(s) => json!(s),
                Thresholds::Range { min, max, step } => json!({"min": min, "max": max, "step": step}),
            },
            "reductions": self.reductions,
            "firmware": self.firmware.iter().map(|f| json!({"file": f.file, "what": f.what, "from": f.from}))
                .collect::<Vec<_>>(),
            "options": self.options.iter().map(|o| o.to_json()).collect::<Vec<_>>(),
            "extra": self.extra,
        })
    }
}

/// Where a capture is: taking samples (`Taking`) or reading a device's memory out (`Reading`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Taking,
    Reading,
}

/// How a capture goes, as it goes.
#[derive(Debug, Clone, PartialEq)]
pub struct Progress {
    pub stage: Stage,
    pub elapsed_s: f64,
    /// bytes received so far, and how many there will be when known (a memory read out, a stream's duration)
    pub bytes: u64,
    pub of_bytes: Option<u64>,
    /// bytes received and not yet put together and written out
    pub backlog: u64,
    pub losses: usize,
}

type Hear = Arc<dyn Fn(&Progress) + Send + Sync>;
/// A watcher of what a capture has taken (`Ctl::watching`).
pub type Watch = Arc<dyn Fn(&crate::live::Live) + Send + Sync>;

/// The caller's hold on a capture as it runs: stop it (from another thread: Ctrl-C, a window's button), hear how
/// it goes, and watch what it has taken.
#[derive(Clone, Default)]
pub struct Ctl {
    stop: Arc<AtomicBool>,
    hear: Option<Hear>,
    watch: Option<Watch>,
    /// the takes watched so far (`Live::run`)
    runs: Arc<std::sync::atomic::AtomicU64>,
    /// a software trigger the spool runs (`soft`; put here by `capture_with` from the request)
    soft: Option<Arc<crate::soft::SoftRun>>,
    /// "trigger now" asked (`force_trigger`): shared by every copy, taken by what waits for the trigger
    force: Arc<AtomicBool>,
    /// a stream's room on the disk and in the memory (`room`; put here by `capture_with` when the caller did not)
    room: Option<Arc<crate::room::Room>>,
    /// what ran out, when that ended it: shared by every copy
    ended: Arc<std::sync::OnceLock<crate::room::Full>>,
    /// what was seen of it as it went, for when it began (`when`): shared by every copy
    seen: Arc<std::sync::Mutex<crate::when::Seen>>,
}

impl Ctl {
    pub fn new() -> Ctl {
        Ctl::default()
    }
    pub fn hearing(mut self, f: impl Fn(&Progress) + Send + Sync + 'static) -> Ctl {
        self.hear = Some(Arc::new(f));
        self
    }
    /// What the capture has taken, as it comes (`live`): about every 200 ms, what came since the last call, per
    /// part and line (the changes, or bins of them when many). Called on a thread of its own, never on the
    /// capture's: a watcher slower than the capture misses some (`Live::missed`), the capture never waits for it.
    /// A driver whose samples go through the shared spool (`stream::collect`, or `spool::SpoolWorker::watch` for
    /// a loop of its own) gives it without more; another calls it itself (`Ctl::watcher`).
    pub fn watching(mut self, f: impl Fn(&crate::live::Live) + Send + Sync + 'static) -> Ctl {
        self.watch = Some(Arc::new(f));
        self
    }
    /// The watcher, if any.
    pub fn watcher(&self) -> Option<Watch> {
        self.watch.clone()
    }
    /// A software trigger for the stream (`soft`): the shared spool keeps only the windows around its triggers
    /// (`spool::SpoolWorker::watch` takes it from here, so a driver does nothing for it).
    pub fn with_soft(mut self, run: Arc<crate::soft::SoftRun>) -> Ctl {
        self.soft = Some(run);
        self
    }
    /// The software trigger, if any.
    pub fn soft_trigger(&self) -> Option<Arc<crate::soft::SoftRun>> {
        self.soft.clone()
    }
    /// The next take's number (a `Live`'s `run`), counted from 0.
    pub fn next_run(&self) -> u64 {
        self.runs.fetch_add(1, Ordering::SeqCst)
    }
    /// Stop the capture (what was taken so far is kept: a stream ends as at its duration, a memory still read out).
    pub fn stop(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }
    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }
    pub fn stop_flag(&self) -> Arc<AtomicBool> {
        self.stop.clone()
    }
    /// "Trigger now": a capture waiting for its trigger takes its samples from where it is, as if the trigger came
    /// there (a device that can: `Caps::extra`'s `force_trigger`; a software trigger always), once.
    pub fn force_trigger(&self) {
        self.force.store(true, Ordering::SeqCst);
    }
    /// Whether "trigger now" was asked since the last time (taken: asked once, done once).
    pub fn take_force(&self) -> bool {
        self.force.swap(false, Ordering::SeqCst)
    }
    pub fn force_flag(&self) -> Arc<AtomicBool> {
        self.force.clone()
    }
    /// The room its recording has (a test's; without one `capture_with` gives a stream this computer's).
    pub fn with_room(mut self, room: Arc<crate::room::Room>) -> Ctl {
        self.room = Some(room);
        self
    }
    pub fn room(&self) -> Option<&crate::room::Room> {
        self.room.as_deref()
    }
    /// What ran out, when the capture was ended for that (`room`): what it took is kept.
    pub fn ended(&self) -> Option<crate::room::Full> {
        self.ended.get().copied()
    }
    /// The watcher's calls counted in the room too.
    fn counting(mut self) -> Ctl {
        if let (Some(w), Some(r)) = (self.watch.take(), self.room.clone()) {
            self.watch = Some(Arc::new(move |l| {
                r.took(l);
                w(l)
            }));
        }
        self
    }
    fn see(&self, f: impl FnOnce(&mut crate::when::Seen)) {
        if let Ok(mut s) = self.seen.lock() {
            f(&mut s)
        }
    }
    /// The device is told to start now: a driver says so just before it tells it, so that the time of its first
    /// sample is known the nearer (`when`; without it, from when the capture was asked for).
    pub fn starting(&self) {
        self.see(|s| s.starting())
    }
    /// What it gives was taken before it was asked for (a trace an oscilloscope holds): when is not known.
    pub fn taken_before(&self) {
        self.see(|s| *s = Default::default())
    }
    /// It was seen waiting, not taking: until when it still took its samples is not known.
    pub fn idle(&self) {
        self.see(|s| s.idle())
    }
    /// Its first samples are here.
    pub(crate) fn heard(&self) {
        self.see(|s| s.heard())
    }
    pub fn tell(&self, p: &Progress) {
        self.see(|s| s.looked(p.stage));
        if !self.stopped()
            && let Some(why) = self.room.as_ref().and_then(|r| r.full())
        {
            let _ = self.ended.set(why);
            self.stop();
        }
        if let Some(h) = &self.hear {
            h(p)
        }
    }
}

/// Where a file a device needs is looked for, in this order: `WIRESKEIN_FIRMWARE_<KIND>` (the file, or a directory
/// with it), `WIRESKEIN_FIRMWARE_DIR`, WireSkein's firmware directory for the kind (`firmware/<kind>` in
/// [`wireskein_dir`]), then the vendor's own places.
pub fn firmware_places(kind: &str, need: &FirmwareNeed) -> Vec<PathBuf> {
    let mut out = vec![];
    let var = format!("WIRESKEIN_FIRMWARE_{}", kind.to_ascii_uppercase().replace('-', "_"));
    if let Some(v) = std::env::var_os(&var) {
        out.push(PathBuf::from(v));
    }
    if let Some(v) = std::env::var_os("WIRESKEIN_FIRMWARE_DIR") {
        out.push(PathBuf::from(v));
    }
    if let Some(c) = wireskein_dir() {
        out.push(c.join("firmware").join(kind));
    }
    out.extend(need.vendor_dirs.iter().cloned());
    out
}

/// The folder beside the program that makes it a portable app: what WireSkein keeps goes there, nothing to the PC.
pub const PORTABLE_DIR: &str = "wireskein-config";

/// WireSkein's own directory for what it keeps (the desktop app's settings, the firmware of devices, the sigrok-cli
/// tools file), the first of:
///
/// - `WIRESKEIN_CONFIG_DIR`, when set;
/// - a portable app's: `wireskein-config` beside the program, when it is there ([`portable_dir`]);
/// - `<config>/wireskein` ([`config_dir`]: on Linux $XDG_CONFIG_HOME or ~/.config, on macOS ~/Library/Application
///   Support, on Windows %APPDATA%).
pub fn wireskein_dir() -> Option<PathBuf> {
    wireskein_dir_with(
        std::env::var_os("WIRESKEIN_CONFIG_DIR")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from),
        portable_dir(),
        config_dir(),
    )
}

/// [`wireskein_dir`] from its three places (the variable's, the portable one, the OS's config directory).
pub fn wireskein_dir_with(var: Option<PathBuf>, portable: Option<PathBuf>, config: Option<PathBuf>) -> Option<PathBuf> {
    var.or(portable).or_else(|| config.map(|c| c.join("wireskein")))
}

/// A portable app's directory: `wireskein-config` beside this program, when there is one ([`portable_dir_of`]).
pub fn portable_dir() -> Option<PathBuf> {
    std::env::current_exe().ok().and_then(|e| portable_dir_of(&e))
}

/// `wireskein-config` beside the program `exe`, when it is a directory and the program is one of WireSkein's (its
/// name starts with `wireskein`: a Python, say, that loads WireSkein's library is not made portable by a folder of
/// that name beside it).
pub fn portable_dir_of(exe: &Path) -> Option<PathBuf> {
    let name = exe.file_name()?.to_str()?;
    if !name.starts_with("wireskein") {
        return None;
    }
    let d = exe.parent()?.join(PORTABLE_DIR);
    d.is_dir().then_some(d)
}

/// The OS's config directory (Linux: $XDG_CONFIG_HOME or ~/.config; macOS: ~/Library/Application Support; Windows:
/// %APPDATA%).
pub fn config_dir() -> Option<PathBuf> {
    let env = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    if cfg!(windows) {
        env("APPDATA")
    } else if cfg!(target_os = "macos") {
        env("HOME").map(|h| h.join("Library").join("Application Support"))
    } else {
        env("XDG_CONFIG_HOME").or_else(|| env("HOME").map(|h| h.join(".config")))
    }
}

/// The file a device of `kind` needs: the first of `firmware_places` that is it or holds it; Error::NotFound naming
/// what it is, where to get it and every place looked in, when none does.
pub fn find_firmware(kind: &str, need: &FirmwareNeed) -> Result<PathBuf> {
    let places = firmware_places(kind, need);
    for p in &places {
        let f = if p.is_dir() { p.join(&need.file) } else { p.clone() };
        if f.is_file() && f.file_name().is_some_and(|n| n == Path::new(&need.file).as_os_str()) {
            return Ok(f);
        }
    }
    let shown: Vec<String> = places.iter().map(|p| format!("  {}", p.display())).collect();
    Err(Error::NotFound(format!(
        "{kind}: this device needs {} ({}) sent each time it is opened, which WireSkein does not ship: {}. Looked \
         in:\n{}\nPut the file in one of these, or point WIRESKEIN_FIRMWARE_{} at it (or at its directory)",
        need.what,
        need.file,
        need.from,
        shown.join("\n"),
        kind.to_ascii_uppercase().replace('-', "_")
    )))
}

/// One capture from `driver`'s device at `address`: opened, captured, closed (closed whatever the capture ended in).
/// A request's software trigger (`Request::soft_trigger`) is put on the `Ctl` for the shared spool, a stream with
/// no duration made one until stopped, and its record put in the result (`soft::finish`).
pub fn capture_with(driver: &dyn Driver, address: &str, req: &Request, how: &Open, ctl: &Ctl) -> Result<Acquired> {
    req.check()?;
    capture_open(driver.open(address, how)?, req, ctl)
}

/// One capture from a device already open, which is closed whatever it ended in (`capture_with`; `req` checked).
pub fn capture_open(mut dev: Box<dyn Device>, req: &Request, ctl: &Ctl) -> Result<Acquired> {
    // (a driver that looks for its trigger among the channels would not find this one)
    if req.external() {
        let ok = dev.caps().and_then(|c| Ok(c.external_check(req)?));
        if let Err(e) = ok {
            let _ = dev.close();
            return Err(e);
        }
    }
    let (req, ctl, soft) = match &req.soft_trigger {
        Some(t) => {
            let mut r = req.clone();
            if r.duration_s.is_none() {
                r.duration_s = Some(crate::soft::UNTIL_STOPPED_S);
            }
            let run = crate::soft::SoftRun::forced_by(t.clone(), ctl.force_flag());
            (
                std::borrow::Cow::Owned(r),
                ctl.clone().with_soft(run.clone()),
                Some(run),
            )
        }
        None => (std::borrow::Cow::Borrowed(req), ctl.clone(), None),
    };
    let ctl = match req.mode {
        crate::request::Mode::Stream => {
            let room = ctl.room.clone();
            let room = room.unwrap_or_else(|| Arc::new(crate::room::Room::of(req.spool_dir.clone())));
            ctl.with_room(room).counting()
        }
        _ => ctl,
    };
    ctl.starting();
    let mut got = dev.capture(&req, &ctl);
    if let Ok(g) = &mut got {
        let seen = ctl.seen.lock().map(|s| s.clone()).unwrap_or_default();
        crate::when::stamp(g, &seen, req.mode == crate::request::Mode::Stream);
    }
    let closed = dev.close();
    let got = match &soft {
        Some(run) => crate::soft::finish(got, run, req.rate_hz as f64),
        None => got,
    };
    // a device that does not close after a capture taken whole: the capture kept, the failure said beside it
    let mut got = got?;
    if req.keep == crate::request::Keep::Losses && !crate::tally::is_tally(&got) {
        got.discard();
        return Err(Error::Value(
            "keep losses: this device's driver keeps a stream's samples (it does not tally its losses)".into(),
        ));
    }
    if let Some(why) = ctl.ended() {
        got.meta.insert("ended_by".into(), json!(why.name()));
        // (one until stopped is whole as it is; of a set length it is not what was asked for)
        if soft.is_none() && !crate::tally::is_tally(&got) {
            got.lost.extend(crate::room::short(&got, req.duration(), why));
        }
    }
    if let Err(e) = closed {
        crate::parts::end_error(&mut got.meta, format!("the device was not closed: {e}"));
    }
    Ok(got)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portable_dir_beside_the_program() {
        let d = std::env::temp_dir().join(format!("wsk-portable-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let gui = d.join("wireskein-gui");
        std::fs::write(&gui, b"").unwrap();
        // no folder: not portable
        assert_eq!(portable_dir_of(&gui), None);
        std::fs::create_dir(d.join(PORTABLE_DIR)).unwrap();
        assert_eq!(portable_dir_of(&gui), Some(d.join(PORTABLE_DIR)));
        assert_eq!(portable_dir_of(&d.join("wireskein-rs.exe")), Some(d.join(PORTABLE_DIR)));
        // another program beside it (a Python loading the library): not made portable
        assert_eq!(portable_dir_of(&d.join("python3")), None);
        // a file of that name is not the folder
        let e = d.join("other");
        std::fs::create_dir_all(&e).unwrap();
        std::fs::write(e.join(PORTABLE_DIR), b"").unwrap();
        assert_eq!(portable_dir_of(&e.join("wireskein-gui")), None);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn wireskein_dir_in_order() {
        let p = |s: &str| Some(PathBuf::from(s));
        assert_eq!(
            wireskein_dir_with(p("/v"), p("/app/wireskein-config"), p("/c")),
            p("/v")
        );
        assert_eq!(
            wireskein_dir_with(None, p("/app/wireskein-config"), p("/c")),
            p("/app/wireskein-config")
        );
        assert_eq!(
            wireskein_dir_with(None, None, p("/c")),
            Some(PathBuf::from("/c").join("wireskein"))
        );
        assert_eq!(wireskein_dir_with(None, None, None), None);
    }
}
