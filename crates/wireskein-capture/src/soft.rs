//! A trigger decided on the host, for any device that streams (bench/notes/2026-11-25-gui-study.ja.md §18.21): a
//! stream carries every sample to the host, so the host can look for what no device's own trigger (edge / level)
//! finds - a pattern over lines in stages, a pulse's width, a decoded value (a UART byte, an I2C address, an SPI
//! word) - and keep only the samples around each one.
//!
//! It rides on the shared flow as the live view does (`live`): the spool, which already turns the stream's bytes into
//! each line's bits, hands them to a [`Gate`] instead of its files. The gate keeps the latest of them in a ring of
//! bounded bytes (the pretrigger), and passes them to an evaluator on a thread of its own by a weak reference: the
//! evaluator never holds the stream back. When it is slower than the stream the ring lets the oldest bits go
//! before they were looked at, and the evaluator skips them (counted: the evaluation is dropped, never the data the
//! device sent, which is all put together and checked for losses as before). A trigger found comes back as a tick;
//! the gate opens a window from the pretrigger before it to the samples after it, written out as a part of its own
//! (`layout: "segments"`, `meta.trigger_tick` in the part's ticks). After `count` windows it stops the capture
//! (`Ctl::stop`), as a caller's stop would.
//!
//! A driver does nothing for it: `driver::capture_with` puts the request's software trigger on the `Ctl`, and the
//! spool takes it from there (`spool::SpoolWorker::watch`, which every driver of the shared spool already calls).
//!
//! The spec (`--soft-trigger`), parsed by [`Condition::parse`]:
//!
//! - a pattern: `TERM[,TERM...]`, each term `LINE=0|1|low|high|x|rise|fall|edge`, `pulse(LINE)>T`, `pulse(LINE)<T`,
//!   `pulse(LINE)=T..T` (the pulse of the line that ends at the hit), `gap>T` / `gap<T` / `gap=T..T` (the time since
//!   the last change on the pattern's lines); stages one after another separated by `;`, a stage after the first with
//!   `within=T` (its hit at most that long after the stage before's). As the pattern search finds them: with an edge,
//!   where the edges and levels are as asked (and the width); with a width and no edge, at the change that ends it;
//!   levels alone, where the lines become as asked.
//! - a decoded value: `uart(LINE,BAUD[,8n1][,inv])=V`, `i2c(SCL,SDA)=ADDR[/r|/w]`,
//!   `spi(CLK,DATA[,CS][,mode=N][,bits=N][,lsb])=V`; V a number (`0x55`, `85`, `'U'`), `V&MASK` for some bits only.
//!   The trigger is at the UART byte's stop bit, the I2C address's acknowledge clock, the SPI word's last clock.

use crate::error::{Error, Result};
use crate::parts::Acquired;
use crate::request::{Field, Refused};
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

/// The ring's bound by default: the samples before a trigger, and what the evaluator has not reached yet.
pub const RING_BYTES: u64 = 64 << 20;
/// The samples of a piece the ring keeps and hands over, at most (whole bytes of each line).
pub const PIECE: u64 = 1 << 16;
/// How long the end of a capture waits for the evaluator to reach the last samples.
pub const EVAL_END: Duration = Duration::from_secs(1);
/// A "until stopped" software-triggered stream's duration (no end of its own).
pub const UNTIL_STOPPED_S: f64 = 1e9;

/// A level asked of a line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Level {
    #[default]
    X,
    Low,
    High,
}

/// An edge asked of a line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Edge {
    #[default]
    None,
    Rising,
    Falling,
    Any,
}

/// What a stage asks of a line.
#[derive(Clone, Debug, PartialEq)]
pub struct Term {
    pub line: String,
    pub level: Level,
    pub edge: Edge,
}

/// How a width compares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cmp {
    /// longer than a
    Gt,
    /// shorter than a
    Lt,
    /// a to b
    Between,
}

/// A width condition, in seconds: the pulse of a line that ends at the hit (`Some(line)`), or the time since the
/// last change on the stage's lines (None).
#[derive(Clone, Debug, PartialEq)]
pub struct Width {
    pub pulse: Option<String>,
    pub cmp: Cmp,
    pub a: f64,
    pub b: f64,
}

impl Width {
    fn holds(&self, w: f64, a: f64, b: f64) -> bool {
        match self.cmp {
            Cmp::Gt => w > a,
            Cmp::Lt => w < a,
            Cmp::Between => w >= a.min(b) && w <= a.max(b),
        }
    }
}

/// A stage of a pattern: its terms, a width, and (after the first) how soon after the stage before's hit (seconds).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stage {
    pub terms: Vec<Term>,
    pub width: Option<Width>,
    pub within: Option<f64>,
}

/// UART's parity.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Parity {
    None,
    Even,
    Odd,
}

/// A decoder read as the samples come.
#[derive(Clone, Debug, PartialEq)]
pub enum Proto {
    /// a byte (LSB first, idle high unless `invert`), at its stop bit
    Uart {
        line: String,
        baud: f64,
        bits: u8,
        parity: Parity,
        stop: u8,
        invert: bool,
    },
    /// a 7-bit address after a start (`read`: the R/W bit asked, None either), at its acknowledge clock
    I2c {
        scl: String,
        sda: String,
        read: Option<bool>,
    },
    /// a word shifted in on the clock's sampling edge (mode 0-3) while CS is low (no CS: counted from the stream's
    /// start), at its last clock
    Spi {
        clk: String,
        data: String,
        cs: Option<String>,
        mode: u8,
        bits: u8,
        lsb_first: bool,
    },
}

/// What the trigger looks for.
#[derive(Clone, Debug, PartialEq)]
pub enum Condition {
    /// stages one after another (one: a plain pattern)
    Pattern(Vec<Stage>),
    /// a decoded value: (value & mask) == (want & mask)
    Decoded { proto: Proto, value: u64, mask: u64 },
}

/// How long: samples, or seconds at the capture's rate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Len {
    Samples(u64),
    Seconds(f64),
}

impl Len {
    pub fn samples(self, rate_hz: f64) -> u64 {
        match self {
            Len::Samples(n) => n,
            Len::Seconds(s) => (s.max(0.0) * rate_hz).round() as u64,
        }
    }
    /// "1000", "1k", "20us", "1.5ms".
    pub fn parse(text: &str) -> std::result::Result<Len, String> {
        let t = text.trim();
        if t.ends_with('s') {
            return seconds(t).map(Len::Seconds);
        }
        count(t).map(Len::Samples)
    }
    pub fn to_text(self) -> String {
        match self {
            Len::Samples(n) => n.to_string(),
            Len::Seconds(s) => fmt_time(s),
        }
    }
}

/// A software trigger: what it looks for, the samples kept before and after each, how many windows (None: until
/// the capture ends or is stopped), the ring's bound.
#[derive(Clone, Debug, PartialEq)]
pub struct SoftTrigger {
    pub condition: Condition,
    pub pre: Len,
    pub post: Len,
    pub count: Option<u64>,
    /// the ring's bound in bytes (None: `RING_BYTES`)
    pub ring_bytes: Option<u64>,
    /// a test's: each piece's evaluation held this long (an evaluator slower than the stream)
    pub hold: Option<Duration>,
}

impl SoftTrigger {
    pub fn new(condition: Condition) -> SoftTrigger {
        SoftTrigger {
            condition,
            pre: Len::Samples(0),
            post: Len::Samples(1000),
            count: Some(1),
            ring_bytes: None,
            hold: None,
        }
    }
    /// From the spec (`Condition::parse`).
    pub fn parse(spec: &str) -> std::result::Result<SoftTrigger, String> {
        Ok(SoftTrigger::new(Condition::parse(spec)?))
    }
    pub fn ring(&self) -> u64 {
        self.ring_bytes.unwrap_or(RING_BYTES)
    }
    /// From JSON (Python's request, a form's settings): `{"spec": SPEC, "pretrigger": N | "20us", "post": N | "1ms",
    /// "count": N | null (until stopped), "ring_bytes": N | null}`.
    pub fn from_json(v: &serde_json::Value) -> std::result::Result<SoftTrigger, String> {
        let spec = v.get("spec").and_then(|s| s.as_str()).ok_or("soft_trigger: its spec")?;
        let mut t = SoftTrigger::parse(spec)?;
        let len = |k: &str| -> std::result::Result<Option<Len>, String> {
            match v.get(k) {
                None | Some(serde_json::Value::Null) => Ok(None),
                Some(serde_json::Value::String(s)) => Len::parse(s).map(Some),
                Some(x) => x
                    .as_u64()
                    .map(|n| Some(Len::Samples(n)))
                    .ok_or(format!("soft_trigger: {k}: samples or a time")),
            }
        };
        if let Some(p) = len("pretrigger")? {
            t.pre = p;
        }
        if let Some(p) = len("post")? {
            t.post = p;
        }
        if let Some(c) = v.get("count") {
            t.count = match c {
                serde_json::Value::Null => None,
                c => Some(c.as_u64().ok_or("soft_trigger: count: a number or null")?),
            };
        }
        t.ring_bytes = v.get("ring_bytes").and_then(|x| x.as_u64());
        Ok(t)
    }
    /// As `from_json` takes it.
    pub fn to_json(&self) -> serde_json::Value {
        let len = |l: Len| match l {
            Len::Samples(n) => serde_json::json!(n),
            Len::Seconds(_) => serde_json::json!(l.to_text()),
        };
        serde_json::json!({"spec": self.condition.to_spec(), "pretrigger": len(self.pre), "post": len(self.post),
                           "count": self.count, "ring_bytes": self.ring_bytes})
    }
    /// The lines it reads, by name.
    pub fn lines(&self) -> Vec<String> {
        self.condition.lines()
    }
    /// Whether a request with these lines at this rate can take it: the reason when not, with its field.
    pub fn check(&self, lines: &[&str], rate_hz: u64) -> std::result::Result<(), Refused> {
        let bad = |s: String| Refused::new(Field::Trigger, s);
        for l in self.lines() {
            if !lines.contains(&l.as_str()) {
                return Err(bad(format!(
                    "software trigger {}: no line {l} captured (lines: {})",
                    self.condition.to_spec(),
                    lines.join(", ")
                )));
            }
        }
        if let Condition::Pattern(st) = &self.condition {
            if st.is_empty() || st.iter().any(|s| s.terms.is_empty() && s.width.is_none()) {
                return Err(bad("software trigger: a stage asks for nothing".into()));
            }
            if st[0].within.is_some() {
                return Err(bad("software trigger: within is for a stage after the first".into()));
            }
        }
        if let Condition::Decoded {
            proto: Proto::Uart { baud, .. },
            ..
        } = &self.condition
            && (*baud <= 0.0 || rate_hz as f64 / baud < 4.0)
        {
            return Err(bad(format!(
                "software trigger: uart at {baud} baud needs 4 samples a bit at least ({rate_hz} Hz)"
            )));
        }
        let rate = rate_hz as f64;
        let post = self.post.samples(rate);
        if post == 0 {
            return Err(Refused::new(
                Field::Length,
                "software trigger: the samples after it must be 1 or more",
            ));
        }
        let pre_bytes = self.pre.samples(rate) * lines.len() as u64 / 8;
        if pre_bytes > self.ring() / 2 {
            return Err(Refused::new(
                Field::Pretrigger,
                format!(
                    "software trigger: a pretrigger of {} samples of {} lines needs {pre_bytes} bytes, more than half its \
                 ring's {} (fewer samples before it, or fewer lines)",
                    self.pre.samples(rate),
                    lines.len(),
                    self.ring()
                ),
            ));
        }
        if self.count == Some(0) {
            return Err(Refused::new(
                Field::Segments,
                "software trigger: a count of 1 or more (none: until stopped)",
            ));
        }
        Ok(())
    }
}

/// "0x55", "85", "'U'".
fn number(t: &str) -> std::result::Result<u64, String> {
    let t = t.trim();
    if let Some(c) = t.strip_prefix('\'').and_then(|r| r.strip_suffix('\'')) {
        let mut it = c.chars();
        if let (Some(ch), None) = (it.next(), it.next()) {
            return Ok(ch as u64);
        }
    }
    let r = if let Some(h) = t.strip_prefix("0x").or(t.strip_prefix("0X")) {
        u64::from_str_radix(h, 16)
    } else if let Some(b) = t.strip_prefix("0b") {
        u64::from_str_radix(b, 2)
    } else {
        t.parse::<u64>()
    };
    r.map_err(|_| format!("{t}: a number (0x55, 85, 'U')"))
}

/// "1k" -> 1000 (k, M, G).
fn count(t: &str) -> std::result::Result<u64, String> {
    let t = t.trim();
    let (num, mul) = match t.chars().last() {
        Some('k' | 'K') => (&t[..t.len() - 1], 1e3),
        Some('M') => (&t[..t.len() - 1], 1e6),
        Some('G') => (&t[..t.len() - 1], 1e9),
        _ => (t, 1.0),
    };
    num.parse::<f64>()
        .ok()
        .filter(|x| *x >= 0.0 && x.is_finite())
        .map(|x| (x * mul).round() as u64)
        .ok_or_else(|| format!("{t}: a count of samples (1000, 10k) or a time (20us)"))
}

/// "20us", "1.5ms", "2s", "100ns" -> seconds.
pub fn seconds(text: &str) -> std::result::Result<f64, String> {
    let t = text.trim();
    let split = t
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == 'e' || c == '-' || c == '+'))
        .unwrap_or(t.len());
    let (num, unit) = (t[..split].trim(), t[split..].trim());
    let div = match unit {
        "ns" => 1e9,
        "us" | "µs" => 1e6,
        "ms" => 1e3,
        "s" => 1.0,
        _ => return Err(format!("{t}: a time (100ns, 20us, 1.5ms, 2s)")),
    };
    num.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && *v >= 0.0)
        .map(|v| v / div)
        .ok_or_else(|| format!("{t}: a time (100ns, 20us, 1.5ms, 2s)"))
}

/// Seconds as the spec writes them.
pub fn fmt_time(s: f64) -> String {
    let (v, u) = if s >= 1.0 {
        (s, "s")
    } else if s >= 1e-3 {
        (s * 1e3, "ms")
    } else if s >= 1e-6 {
        (s * 1e6, "us")
    } else {
        (s * 1e9, "ns")
    };
    let r = (v * 1e6).round() / 1e6;
    format!("{r}{u}")
}

fn width_text(w: &Width) -> String {
    let what = match &w.pulse {
        Some(l) => format!("pulse({l})"),
        None => "gap".into(),
    };
    match w.cmp {
        Cmp::Gt => format!("{what}>{}", fmt_time(w.a)),
        Cmp::Lt => format!("{what}<{}", fmt_time(w.a)),
        Cmp::Between => format!("{what}={}..{}", fmt_time(w.a), fmt_time(w.b)),
    }
}

fn parse_width(what: Option<String>, rest: &str) -> std::result::Result<Width, String> {
    let rest = rest.trim();
    let (cmp, a, b) = if let Some(r) = rest.strip_prefix('>') {
        (Cmp::Gt, seconds(r)?, 0.0)
    } else if let Some(r) = rest.strip_prefix('<') {
        (Cmp::Lt, seconds(r)?, 0.0)
    } else if let Some(r) = rest.strip_prefix('=') {
        let (x, y) = r
            .split_once("..")
            .ok_or_else(|| format!("{rest}: a width is >T, <T or =T..T"))?;
        (Cmp::Between, seconds(x)?, seconds(y)?)
    } else {
        return Err(format!("{rest}: a width is >T, <T or =T..T"));
    };
    Ok(Width { pulse: what, cmp, a, b })
}

fn args(inner: &str) -> Vec<String> {
    inner
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

impl Condition {
    /// The spec's condition (see the module's doc).
    pub fn parse(spec: &str) -> std::result::Result<Condition, String> {
        let s = spec.trim();
        if s.is_empty() {
            return Err("software trigger: an empty spec".into());
        }
        for p in ["uart(", "i2c(", "spi("] {
            if s.to_ascii_lowercase().starts_with(p) {
                return Condition::parse_decoded(s);
            }
        }
        let mut stages = vec![];
        for (k, st) in s.split(';').enumerate() {
            let mut stage = Stage::default();
            for item in st.split(',').map(str::trim).filter(|x| !x.is_empty()) {
                if let Some(r) = item.strip_prefix("within=") {
                    if k == 0 {
                        return Err(
                            "software trigger: within is for a stage after the first (A=rise; B=fall,within=10us)"
                                .into(),
                        );
                    }
                    stage.within = Some(seconds(r)?);
                } else if let Some(r) = item.strip_prefix("pulse(") {
                    let (line, rest) = r.split_once(')').ok_or_else(|| format!("{item}: pulse(LINE)>T"))?;
                    if stage.width.is_some() {
                        return Err(format!("{item}: one width a stage"));
                    }
                    stage.width = Some(parse_width(Some(line.trim().into()), rest)?);
                } else if let Some(rest) = item.strip_prefix("gap") {
                    if stage.width.is_some() {
                        return Err(format!("{item}: one width a stage"));
                    }
                    stage.width = Some(parse_width(None, rest)?);
                } else {
                    let (line, v) = item
                        .split_once('=')
                        .ok_or_else(|| format!("{item}: LINE=0|1|rise|fall|edge, pulse(LINE)>T, gap>T"))?;
                    let (level, edge) = match v.trim().to_ascii_lowercase().as_str() {
                        "0" | "low" | "l" => (Level::Low, Edge::None),
                        "1" | "high" | "h" => (Level::High, Edge::None),
                        "x" => (Level::X, Edge::None),
                        "rise" | "r" | "rising" => (Level::X, Edge::Rising),
                        "fall" | "f" | "falling" => (Level::X, Edge::Falling),
                        "edge" | "e" | "any" | "both" => (Level::X, Edge::Any),
                        _ => return Err(format!("{item}: a line is 0, 1, x, rise, fall or edge")),
                    };
                    let line = line.trim().to_string();
                    if line.is_empty() {
                        return Err(format!("{item}: which line"));
                    }
                    stage.terms.retain(|t| t.line != line);
                    if level != Level::X || edge != Edge::None {
                        stage.terms.push(Term { line, level, edge });
                    }
                }
            }
            if stage.terms.is_empty() && stage.width.is_none() {
                return Err(format!("software trigger: stage {} asks for nothing", k + 1));
            }
            stages.push(stage);
        }
        Ok(Condition::Pattern(stages))
    }

    fn parse_decoded(s: &str) -> std::result::Result<Condition, String> {
        let open = s.find('(').expect("checked");
        let close = s.find(')').ok_or_else(|| format!("{s}: a closing )"))?;
        let name = s[..open].to_ascii_lowercase();
        let a = args(&s[open + 1..close]);
        let rest = s[close + 1..].trim();
        let v = rest
            .strip_prefix('=')
            .ok_or_else(|| format!("{s}: the value after = ({name}(...)=0x55)"))?
            .trim();
        let (v, read) = match (name.as_str(), v.rsplit_once('/')) {
            ("i2c", Some((x, "r"))) => (x, Some(true)),
            ("i2c", Some((x, "w"))) => (x, Some(false)),
            _ => (v, None),
        };
        let (value, mask) = match v.split_once('&') {
            Some((x, m)) => (number(x)?, number(m)?),
            None => (number(v)?, u64::MAX),
        };
        let proto = match name.as_str() {
            "uart" => {
                if a.len() < 2 {
                    return Err(format!("{s}: uart(LINE,BAUD[,8n1][,inv])=V"));
                }
                let baud = count(&a[1]).map_err(|_| format!("{}: a baud rate", a[1]))? as f64;
                let (mut bits, mut parity, mut stop, mut invert) = (8u8, Parity::None, 1u8, false);
                for o in &a[2..] {
                    let lo = o.to_ascii_lowercase();
                    if lo == "inv" || lo == "invert" {
                        invert = true;
                    } else if lo.len() == 3 {
                        let c: Vec<char> = lo.chars().collect();
                        bits = c[0]
                            .to_digit(10)
                            .filter(|b| (5..=9).contains(b))
                            .ok_or_else(|| format!("{o}: 8n1"))? as u8;
                        parity = match c[1] {
                            'n' => Parity::None,
                            'e' => Parity::Even,
                            'o' => Parity::Odd,
                            _ => return Err(format!("{o}: parity n, e or o")),
                        };
                        stop = c[2]
                            .to_digit(10)
                            .filter(|b| (1..=2).contains(b))
                            .ok_or_else(|| format!("{o}: 8n1"))? as u8;
                    } else {
                        return Err(format!("{o}: uart takes 8n1 (bits, parity, stop) and inv"));
                    }
                }
                Proto::Uart {
                    line: a[0].clone(),
                    baud,
                    bits,
                    parity,
                    stop,
                    invert,
                }
            }
            "i2c" => {
                if a.len() != 2 {
                    return Err(format!("{s}: i2c(SCL,SDA)=ADDR[/r|/w]"));
                }
                if value > 0x7f && mask == u64::MAX {
                    return Err(format!("{s}: a 7-bit address (0x00 to 0x7f)"));
                }
                Proto::I2c {
                    scl: a[0].clone(),
                    sda: a[1].clone(),
                    read,
                }
            }
            "spi" => {
                if a.len() < 2 {
                    return Err(format!("{s}: spi(CLK,DATA[,CS][,mode=N][,bits=N][,lsb])=V"));
                }
                let (mut cs, mut mode, mut bits, mut lsb) = (None, 0u8, 8u8, false);
                for o in &a[2..] {
                    if let Some(m) = o.strip_prefix("mode=") {
                        mode = m
                            .parse()
                            .ok()
                            .filter(|m| *m <= 3)
                            .ok_or_else(|| format!("{o}: mode 0 to 3"))?;
                    } else if let Some(b) = o.strip_prefix("bits=") {
                        bits = b
                            .parse()
                            .ok()
                            .filter(|b| (1..=64).contains(b))
                            .ok_or_else(|| format!("{o}: bits 1 to 64"))?;
                    } else if o == "lsb" {
                        lsb = true;
                    } else if o == "msb" {
                        lsb = false;
                    } else if let Some(c) = o.strip_prefix("cs=") {
                        cs = Some(c.to_string());
                    } else if cs.is_none() && !o.contains('=') {
                        cs = Some(o.clone());
                    } else {
                        return Err(format!("{o}: spi takes CS, mode=N, bits=N, lsb"));
                    }
                }
                Proto::Spi {
                    clk: a[0].clone(),
                    data: a[1].clone(),
                    cs,
                    mode,
                    bits,
                    lsb_first: lsb,
                }
            }
            _ => unreachable!(),
        };
        let mask = match &proto {
            Proto::I2c { .. } => mask & 0x7f,
            _ => mask,
        };
        Ok(Condition::Decoded { proto, value, mask })
    }

    /// The spec it is written as (in a recording's meta, a form's text).
    pub fn to_spec(&self) -> String {
        match self {
            Condition::Pattern(stages) => stages
                .iter()
                .map(|s| {
                    let mut items: Vec<String> = s
                        .terms
                        .iter()
                        .map(|t| {
                            let v = match (t.edge, t.level) {
                                (Edge::Rising, _) => "rise",
                                (Edge::Falling, _) => "fall",
                                (Edge::Any, _) => "edge",
                                (Edge::None, Level::High) => "1",
                                (Edge::None, Level::Low) => "0",
                                (Edge::None, Level::X) => "x",
                            };
                            format!("{}={v}", t.line)
                        })
                        .collect();
                    if let Some(w) = &s.width {
                        items.push(width_text(w));
                    }
                    if let Some(w) = s.within {
                        items.push(format!("within={}", fmt_time(w)));
                    }
                    items.join(",")
                })
                .collect::<Vec<_>>()
                .join("; "),
            Condition::Decoded { proto, value, mask } => {
                let v = if *mask == u64::MAX || matches!(proto, Proto::I2c { .. }) && *mask == 0x7f {
                    format!("0x{value:x}")
                } else {
                    format!("0x{value:x}&0x{mask:x}")
                };
                match proto {
                    Proto::Uart {
                        line,
                        baud,
                        bits,
                        parity,
                        stop,
                        invert,
                    } => {
                        let p = match parity {
                            Parity::None => 'n',
                            Parity::Even => 'e',
                            Parity::Odd => 'o',
                        };
                        format!(
                            "uart({line},{baud},{bits}{p}{stop}{})={v}",
                            if *invert { ",inv" } else { "" }
                        )
                    }
                    Proto::I2c { scl, sda, read } => format!(
                        "i2c({scl},{sda})={v}{}",
                        match read {
                            Some(true) => "/r",
                            Some(false) => "/w",
                            None => "",
                        }
                    ),
                    Proto::Spi {
                        clk,
                        data,
                        cs,
                        mode,
                        bits,
                        lsb_first,
                    } => {
                        let mut a = vec![clk.clone(), data.clone()];
                        if let Some(c) = cs {
                            a.push(c.clone());
                        }
                        if *mode != 0 {
                            a.push(format!("mode={mode}"));
                        }
                        if *bits != 8 {
                            a.push(format!("bits={bits}"));
                        }
                        if *lsb_first {
                            a.push("lsb".into());
                        }
                        format!("spi({})={v}", a.join(","))
                    }
                }
            }
        }
    }

    /// The lines it reads, by name, in order of first use.
    pub fn lines(&self) -> Vec<String> {
        let mut out: Vec<String> = vec![];
        let mut add = |l: &str| {
            if !out.iter().any(|x| x == l) {
                out.push(l.to_string());
            }
        };
        match self {
            Condition::Pattern(st) => {
                for s in st {
                    for t in &s.terms {
                        add(&t.line);
                    }
                    if let Some(Width { pulse: Some(l), .. }) = &s.width {
                        add(l);
                    }
                }
            }
            Condition::Decoded { proto, .. } => match proto {
                Proto::Uart { line, .. } => add(line),
                Proto::I2c { scl, sda, .. } => {
                    add(scl);
                    add(sda);
                }
                Proto::Spi { clk, data, cs, .. } => {
                    add(clk);
                    add(data);
                    if let Some(c) = cs {
                        add(c);
                    }
                }
            },
        }
        out
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The evaluator: changes of the lines it reads, one by one, in ticks.

/// What reads the changes: told each tick at which some of its lines change (`changed`, a mask over the lines read;
/// `before` and `after` their levels), and that time has come to a tick with no change (`until`), it says where its
/// triggers are.
trait Watch: Send {
    fn reset(&mut self, levels: u64);
    fn event(&mut self, t: i64, changed: u64, before: u64, after: u64, out: &mut Vec<i64>);
    fn until(&mut self, _t: i64, _out: &mut Vec<i64>) {}
}

/// A stage of a pattern as masks over the lines read.
struct StageM {
    lines: u64,
    hi: u64,
    lo: u64,
    rise: u64,
    fall: u64,
    edges: u64,
    /// (the pulse's line, or None the gap), ticks a and b
    width: Option<(Option<usize>, Width, f64, f64)>,
    within: Option<f64>,
    last: Vec<Option<i64>>,
    last_any: Option<i64>,
    was_ok: bool,
}

impl StageM {
    fn ok(&self, levels: u64) -> bool {
        levels & self.hi == self.hi && !levels & self.lo == self.lo
    }
    fn reset(&mut self, levels: u64) {
        self.last.iter_mut().for_each(|x| *x = None);
        self.last_any = None;
        self.was_ok = self.ok(levels);
    }
    /// Whether it is hit at t (its lines' changes `changed`, levels after them `levels`).
    fn at(&mut self, t: i64, changed: u64, levels: u64) -> bool {
        let changed = changed & self.lines;
        if changed == 0 {
            return false;
        }
        let ok = self.ok(levels);
        let width_ok = |w: &(Option<usize>, Width, f64, f64), last: &[Option<i64>], last_any: Option<i64>| {
            let from = match w.0 {
                Some(k) => {
                    if changed >> k & 1 == 0 {
                        return false;
                    }
                    match last[k] {
                        Some(f) => f,
                        None => return false,
                    }
                }
                None => match last_any {
                    Some(f) => f,
                    None => return false,
                },
            };
            w.1.holds((t - from) as f64, w.2, w.3)
        };
        let hit = if self.edges != 0 {
            changed & self.edges == self.edges
                && levels & self.rise == self.rise
                && !levels & self.fall == self.fall
                && ok
                && self
                    .width
                    .as_ref()
                    .is_none_or(|w| width_ok(w, &self.last, self.last_any))
        } else if let Some(w) = &self.width {
            ok && width_ok(w, &self.last, self.last_any)
        } else {
            ok && !self.was_ok
        };
        let mut c = changed;
        while c != 0 {
            let k = c.trailing_zeros() as usize;
            self.last[k] = Some(t);
            c &= c - 1;
        }
        self.last_any = Some(t);
        self.was_ok = ok;
        hit
    }
}

/// A pattern in stages, followed as its hits come: a newer hit of the first stage while the second is awaited starts
/// it again from there; a stage whose time runs out starts it over.
struct PatternM {
    stages: Vec<StageM>,
    /// (the stage awaited, the tick of the stage before's hit)
    at: Option<(usize, i64)>,
}

impl Watch for PatternM {
    fn reset(&mut self, levels: u64) {
        for s in &mut self.stages {
            s.reset(levels);
        }
        self.at = None;
    }
    fn event(&mut self, t: i64, changed: u64, _before: u64, after: u64, out: &mut Vec<i64>) {
        let n = self.stages.len();
        let hits: Vec<bool> = self.stages.iter_mut().map(|s| s.at(t, changed, after)).collect();
        if let Some((j, c)) = self.at
            && self.stages[j].within.is_some_and(|w| (t - c) as f64 > w)
        {
            self.at = None;
        }
        if let Some((j, c)) = self.at
            && hits[j]
            && t > c
        {
            if j + 1 == n {
                out.push(t);
                self.at = None;
            } else {
                self.at = Some((j + 1, t));
            }
            return;
        }
        if hits[0] && (self.at.is_none() || self.at.is_some_and(|(j, _)| j == 1)) {
            if n == 1 {
                out.push(t);
            } else {
                self.at = Some((1, t));
            }
        }
    }
}

/// A UART byte read as its bits come (sampled at each bit's middle).
struct UartM {
    k: usize,
    bit: f64,
    bits: u8,
    parity: Parity,
    invert: bool,
    want: u64,
    mask: u64,
    lvl: u8,
    /// a byte under way: (its start, the next sample's number, its value, its ones)
    byte: Option<(i64, u32, u64, u32)>,
}

impl UartM {
    fn idle(&self) -> u8 {
        if self.invert { 0 } else { 1 }
    }
    /// The samples of the byte under way before tick t, at the level the line has now.
    fn sample_before(&mut self, t: i64, out: &mut Vec<i64>) {
        let nbits = self.bits as u32 + (self.parity != Parity::None) as u32;
        while let Some((s0, j, v, ones)) = self.byte {
            let at = s0 as f64 + (j as f64 + 0.5) * self.bit;
            if at >= t as f64 {
                return;
            }
            let b = (self.lvl ^ self.invert as u8) as u64;
            if j == 0 {
                // the start bit's middle: still low, else a glitch
                self.byte = if b == 0 { Some((s0, 1, v, ones)) } else { None };
            } else if j <= self.bits as u32 {
                self.byte = Some((s0, j + 1, v | b << (j - 1), ones + b as u32));
            } else if j <= nbits {
                let even = (ones + b as u32).is_multiple_of(2);
                let good = match self.parity {
                    Parity::Even => even,
                    Parity::Odd => !even,
                    Parity::None => true,
                };
                self.byte = if good { Some((s0, j + 1, v, ones)) } else { None };
            } else {
                // the stop bit
                if b == 1 && v & self.mask == self.want & self.mask {
                    out.push(at.floor() as i64);
                }
                self.byte = None;
            }
        }
    }
}

impl Watch for UartM {
    fn reset(&mut self, levels: u64) {
        self.lvl = (levels >> self.k & 1) as u8;
        self.byte = None;
    }
    fn event(&mut self, t: i64, changed: u64, _before: u64, after: u64, out: &mut Vec<i64>) {
        if changed >> self.k & 1 == 0 {
            return;
        }
        self.sample_before(t, out);
        self.lvl = (after >> self.k & 1) as u8;
        if self.byte.is_none() && self.lvl != self.idle() {
            self.byte = Some((t, 0, 0, 0));
        }
    }
    fn until(&mut self, t: i64, out: &mut Vec<i64>) {
        self.sample_before(t, out);
    }
}

/// An I2C address after a start (bits on SCL's rising edges).
struct I2cM {
    scl: usize,
    sda: usize,
    read: Option<bool>,
    want: u64,
    mask: u64,
    /// the address's bits so far after a start (None: not after a start)
    bits: Option<(u64, u32)>,
}

impl Watch for I2cM {
    fn reset(&mut self, _levels: u64) {
        self.bits = None;
    }
    fn event(&mut self, t: i64, changed: u64, before: u64, after: u64, out: &mut Vec<i64>) {
        let scl_changed = changed >> self.scl & 1 == 1;
        let sda_changed = changed >> self.sda & 1 == 1;
        let scl = after >> self.scl & 1;
        let sda = after >> self.sda & 1;
        if sda_changed && !scl_changed && scl == 1 {
            // SDA falls while SCL is high: a start (a repeated one too); rises: a stop
            self.bits = if sda == 0 { Some((0, 0)) } else { None };
            return;
        }
        if scl_changed
            && scl == 1
            && let Some((v, n)) = self.bits
        {
            let b = before >> self.sda & 1;
            if n < 8 {
                self.bits = Some((v << 1 | b, n + 1));
            } else {
                // the acknowledge's clock: the address and R/W known
                let addr = v >> 1;
                let rd = v & 1 == 1;
                if addr & self.mask == self.want & self.mask && self.read.is_none_or(|r| r == rd) {
                    out.push(t);
                }
                self.bits = None;
            }
        }
    }
}

/// An SPI word shifted in on the clock's sampling edge.
struct SpiM {
    clk: usize,
    data: usize,
    cs: Option<usize>,
    rising: bool,
    bits: u8,
    lsb: bool,
    want: u64,
    mask: u64,
    v: u64,
    n: u8,
}

impl Watch for SpiM {
    fn reset(&mut self, _levels: u64) {
        self.v = 0;
        self.n = 0;
    }
    fn event(&mut self, t: i64, changed: u64, before: u64, after: u64, out: &mut Vec<i64>) {
        if let Some(c) = self.cs {
            if changed >> c & 1 == 1 {
                self.v = 0;
                self.n = 0;
            }
            if after >> c & 1 == 1 {
                return;
            }
        }
        if changed >> self.clk & 1 == 0 || (after >> self.clk & 1 == 1) != self.rising {
            return;
        }
        let b = before >> self.data & 1;
        if self.lsb {
            self.v |= b << self.n;
        } else {
            self.v = self.v << 1 | b;
        }
        self.n += 1;
        if self.n == self.bits {
            if self.v & self.mask == self.want & self.mask {
                out.push(t);
            }
            self.v = 0;
            self.n = 0;
        }
    }
}

/// A piece of the stream: `n` samples from tick `t`, each line's bits (in the capture's order of lines).
#[derive(Debug)]
pub struct Piece {
    pub t: i64,
    pub n: u64,
    pub cols: Vec<Vec<u8>>,
}

impl Piece {
    fn bytes(&self) -> u64 {
        self.cols.iter().map(|c| c.len() as u64).sum()
    }
}

/// The word of 64 samples at word `k` of a line's bits (zeros past the end).
#[inline]
fn word(bits: &[u8], k: usize) -> u64 {
    let a = k * 8;
    if a + 8 <= bits.len() {
        u64::from_le_bytes(bits[a..a + 8].try_into().expect("8 bytes"))
    } else {
        let mut b = [0u8; 8];
        let rest = bits.len().saturating_sub(a);
        b[..rest].copy_from_slice(&bits[a..a + rest]);
        u64::from_le_bytes(b)
    }
}

/// The condition read over the stream's pieces in order: the changes of its lines found word by word.
pub struct Evaluator {
    /// the capture's line of each line read
    cols: Vec<usize>,
    watch: Box<dyn Watch>,
    levels: u64,
    /// where the next piece follows on (None: the start, or after a skip)
    next: Option<i64>,
    d: Vec<u64>,
}

impl Evaluator {
    /// The condition over a capture's lines (`names`, in order) at `rate_hz`.
    pub fn new(c: &Condition, names: &[String], rate_hz: f64) -> Result<Evaluator> {
        let mut read = c.lines();
        let gap_all = matches!(c, Condition::Pattern(st) if st.iter().any(|s| s.terms.is_empty()
            && s.width.as_ref().is_some_and(|w| w.pulse.is_none())));
        if gap_all {
            for n in names {
                if !read.contains(n) {
                    read.push(n.clone());
                }
            }
        }
        if read.len() > 64 {
            return Err(Error::Value("software trigger: 64 lines at most".into()));
        }
        let cols = read
            .iter()
            .map(|l| {
                names
                    .iter()
                    .position(|n| n == l)
                    .ok_or_else(|| Error::Value(format!("software trigger: no line {l} captured")))
            })
            .collect::<Result<Vec<_>>>()?;
        let idx = |l: &str| read.iter().position(|x| x == l).expect("read");
        let ticks = |s: f64| s * rate_hz;
        let watch: Box<dyn Watch> = match c {
            Condition::Pattern(st) => Box::new(PatternM {
                stages: st
                    .iter()
                    .map(|s| {
                        let mut m = StageM {
                            lines: 0,
                            hi: 0,
                            lo: 0,
                            rise: 0,
                            fall: 0,
                            edges: 0,
                            width: None,
                            within: s.within.map(ticks),
                            last: vec![None; read.len()],
                            last_any: None,
                            was_ok: false,
                        };
                        for t in &s.terms {
                            let b = 1u64 << idx(&t.line);
                            m.lines |= b;
                            match t.level {
                                Level::High => m.hi |= b,
                                Level::Low => m.lo |= b,
                                Level::X => {}
                            }
                            match t.edge {
                                Edge::Rising => {
                                    m.rise |= b;
                                    m.edges |= b;
                                }
                                Edge::Falling => {
                                    m.fall |= b;
                                    m.edges |= b;
                                }
                                Edge::Any => m.edges |= b,
                                Edge::None => {}
                            }
                        }
                        if let Some(w) = &s.width {
                            let line = w.pulse.as_deref().map(idx);
                            if let Some(k) = line {
                                m.lines |= 1 << k;
                            }
                            if m.lines == 0 {
                                // a gap alone: on every line
                                m.lines = if read.len() == 64 {
                                    u64::MAX
                                } else {
                                    (1u64 << read.len()) - 1
                                };
                            }
                            m.width = Some((line, w.clone(), ticks(w.a), ticks(w.b)));
                        }
                        m
                    })
                    .collect(),
                at: None,
            }),
            Condition::Decoded { proto, value, mask } => match proto {
                Proto::Uart {
                    line,
                    baud,
                    bits,
                    parity,
                    invert,
                    ..
                } => Box::new(UartM {
                    k: idx(line),
                    bit: rate_hz / baud,
                    bits: *bits,
                    parity: *parity,
                    invert: *invert,
                    want: *value,
                    mask: *mask,
                    lvl: 1,
                    byte: None,
                }),
                Proto::I2c { scl, sda, read } => Box::new(I2cM {
                    scl: idx(scl),
                    sda: idx(sda),
                    read: *read,
                    want: *value,
                    mask: *mask,
                    bits: None,
                }),
                Proto::Spi {
                    clk,
                    data,
                    cs,
                    mode,
                    bits,
                    lsb_first,
                } => Box::new(SpiM {
                    clk: idx(clk),
                    data: idx(data),
                    cs: cs.as_deref().map(idx),
                    rising: *mode == 0 || *mode == 3,
                    bits: *bits,
                    lsb: *lsb_first,
                    want: *value,
                    mask: *mask,
                    v: 0,
                    n: 0,
                }),
            },
        };
        Ok(Evaluator {
            d: vec![0; cols.len()],
            cols,
            watch,
            levels: 0,
            next: None,
        })
    }

    /// A piece read: the triggers in it, in order, into `out`. A piece that does not follow on from the last starts
    /// it over (nothing known before it).
    pub fn feed(&mut self, p: &Piece, out: &mut Vec<i64>) {
        let n = p.n as usize;
        if n == 0 {
            return;
        }
        if self.next != Some(p.t) {
            let mut lv = 0u64;
            for (u, &c) in self.cols.iter().enumerate() {
                lv |= (p.cols[c].first().copied().unwrap_or(0) as u64 & 1) << u;
            }
            self.levels = lv;
            self.watch.reset(lv);
        }
        let words = n.div_ceil(64);
        for k in 0..words {
            let m = (n - k * 64).min(64) as u32;
            let mask = if m == 64 { u64::MAX } else { (1u64 << m) - 1 };
            let mut any = 0u64;
            for (u, &c) in self.cols.iter().enumerate() {
                let w = word(&p.cols[c], k) & mask;
                let prev = self.levels >> u & 1;
                let d = (w ^ ((w << 1) | prev)) & mask;
                self.d[u] = d;
                any |= d;
            }
            let base = p.t + (k as i64) * 64;
            let mut x = any;
            while x != 0 {
                let b = x.trailing_zeros();
                x &= x - 1;
                let mut changed = 0u64;
                for (u, d) in self.d.iter().enumerate() {
                    changed |= (d >> b & 1) << u;
                }
                let before = self.levels;
                self.levels ^= changed;
                self.watch.event(base + b as i64, changed, before, self.levels, out);
            }
        }
        let end = p.t + n as i64;
        self.watch.until(end, out);
        self.next = Some(end);
    }

    /// What it knew let go: the next piece starts it over.
    pub fn skip(&mut self) {
        self.next = None;
    }
}

// ---------------------------------------------------------------------------------------------------------------
// The gate: the ring, the evaluator's thread, the windows.

/// What a software-triggered capture came to, as it goes (`SoftRun::report`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SoftReport {
    /// a spool took it (a driver without the shared spool leaves it false: refused after)
    pub installed: bool,
    /// samples the evaluator read, and those it skipped (the ring let them go before it reached them)
    pub evaluated: u64,
    pub skipped: u64,
    /// triggers found (one a window's length at most), windows kept, triggers whose samples were let go before
    /// their window opened
    pub found: u64,
    pub kept: u64,
    pub missed: u64,
    /// windows cut short (the capture ended or a loss cut it), and with fewer samples before than asked
    pub short: u64,
    pub short_pre: u64,
    /// the most bytes the ring held
    pub ring_most: u64,
    /// the triggers kept, ticks of the stream
    pub ticks: Vec<i64>,
    /// the count reached (the capture stopped for it)
    pub done: bool,
}

/// A software trigger as a capture runs it: its settings and what came of it (shared by the caller and the spool).
#[derive(Debug)]
pub struct SoftRun {
    pub trigger: SoftTrigger,
    pub report: Mutex<SoftReport>,
}

impl SoftRun {
    pub fn new(trigger: SoftTrigger) -> Arc<SoftRun> {
        Arc::new(SoftRun {
            trigger,
            report: Mutex::new(SoftReport::default()),
        })
    }
    pub fn report(&self) -> SoftReport {
        self.report.lock().map(|r| r.clone()).unwrap_or_default()
    }
    fn with(&self, f: impl FnOnce(&mut SoftReport)) {
        if let Ok(mut r) = self.report.lock() {
            f(&mut r)
        }
    }

    /// The capture's meta for it (`meta.soft_trigger`).
    pub fn meta(&self, rate_hz: f64) -> serde_json::Value {
        let r = self.report();
        let t = &self.trigger;
        serde_json::json!({
            "software": true,
            "spec": t.condition.to_spec(),
            "pretrigger": t.pre.samples(rate_hz),
            "post": t.post.samples(rate_hz),
            "count": t.count,
            "ring_bytes": t.ring(),
            "ring_most": r.ring_most,
            "evaluated_samples": r.evaluated,
            "skipped_samples": r.skipped,
            "found": r.found,
            "kept": r.kept,
            "missed": r.missed,
            "short": r.short,
            "short_pretrigger": r.short_pre,
            "done": r.done,
        })
    }
}

/// A software-triggered capture's result: its windows as segments, its record in `meta.soft_trigger`; refused when
/// the driver did not put its samples through the shared spool (nothing was gated), and a failure that kept no window
/// says the trigger did not come.
pub fn finish(got: Result<Acquired>, run: &SoftRun, rate_hz: f64) -> Result<Acquired> {
    let r = run.report();
    if !r.installed {
        return match got {
            Err(e) => Err(e),
            Ok(_) => Err(Error::Value(
                "a software trigger: this device's driver does not put its samples through the shared spool".into(),
            )),
        };
    }
    let spec = run.trigger.condition.to_spec();
    match got {
        Err(e) if r.kept == 0 => Err(Error::Runtime(format!(
            "{e}: the software trigger {spec} did not come ({} samples evaluated{})",
            r.evaluated,
            if r.skipped > 0 {
                format!(", {} skipped: the evaluator was slower than the stream", r.skipped)
            } else {
                String::new()
            }
        ))),
        Err(e) => Err(e),
        Ok(mut a) => {
            a.layout = "segments".into();
            a.meta.insert("soft_trigger".into(), run.meta(rate_hz));
            Ok(a)
        }
    }
}

/// The work the gate asks of the spool: a window opened at a tick (its trigger at a tick), bits written to it, it
/// closed.
#[derive(Debug)]
pub enum Out {
    Open { tick0: i64, trigger: i64 },
    Write { n: u64, cols: Vec<Vec<u8>> },
    Close { short: bool },
}

/// A piece handed to the evaluator: its tick, its samples, and the piece while the ring keeps it.
type Handed = (i64, u64, Weak<Piece>);

/// What the evaluator's thread and the gate share.
#[derive(Default)]
struct Shared {
    triggers: Mutex<VecDeque<i64>>,
    /// the tick the evaluator has read (or skipped) up to; its triggers before it are in `triggers`
    done_to: AtomicI64,
    evaluated: AtomicU64,
    skipped: AtomicU64,
    found: AtomicU64,
    stop: AtomicBool,
}

enum State {
    Waiting,
    Window { trigger: i64, w: i64, end: i64 },
    Done,
}

/// `n` bits from bit `from` of `src`.
pub fn slice_bits(src: &[u8], from: usize, n: usize) -> Vec<u8> {
    let nb = n.div_ceil(8);
    let s = from % 8;
    let a = from / 8;
    let mut out = vec![0u8; nb];
    if s == 0 {
        let end = (a + nb).min(src.len());
        out[..end - a].copy_from_slice(&src[a..end]);
    } else {
        for (i, o) in out.iter_mut().enumerate() {
            let lo = src.get(a + i).copied().unwrap_or(0) >> s;
            let hi = src.get(a + i + 1).copied().unwrap_or(0) << (8 - s);
            *o = lo | hi;
        }
    }
    if !n.is_multiple_of(8) {
        out[nb - 1] &= (1u8 << (n % 8)) - 1;
    }
    out
}

/// A stream's samples kept around its software triggers (on the spool's thread; `spool::Spool::gate`).
pub struct Gate {
    run: Arc<SoftRun>,
    pre: i64,
    post: i64,
    bound: u64,
    ring: VecDeque<Arc<Piece>>,
    ring_bytes: u64,
    tx: Option<Sender<Handed>>,
    thread: Option<std::thread::JoinHandle<()>>,
    shared: Arc<Shared>,
    state: State,
    /// a window may start no earlier (the last one's end)
    rearm: i64,
    kept: u64,
    stop: Arc<AtomicBool>,
}

impl Gate {
    /// A gate over a capture's lines (`names`) at `rate_hz`, its evaluator started; `stop` the capture's own stop,
    /// set when the count is reached.
    pub fn new(run: Arc<SoftRun>, names: &[String], rate_hz: f64, stop: Arc<AtomicBool>) -> Result<Gate> {
        let t = &run.trigger;
        let mut ev = Evaluator::new(&t.condition, names, rate_hz)?;
        let pre = t.pre.samples(rate_hz) as i64;
        let post = (t.post.samples(rate_hz) as i64).max(1);
        let hold = t.hold;
        let shared = Arc::new(Shared {
            done_to: AtomicI64::new(i64::MIN),
            ..Default::default()
        });
        let sh = shared.clone();
        let (tx, rx): (Sender<Handed>, Receiver<Handed>) = channel();
        let thread = std::thread::Builder::new()
            .name("capture-soft-trigger".into())
            .spawn(move || {
                let mut out = vec![];
                // a trigger found within a window's length of the last is of no use (the window is open then)
                let mut next_ok = i64::MIN;
                for (t, n, w) in rx {
                    if sh.stop.load(Ordering::Relaxed) {
                        break;
                    }
                    match w.upgrade() {
                        Some(p) => {
                            if let Some(h) = hold {
                                std::thread::sleep(h);
                            }
                            out.clear();
                            ev.feed(&p, &mut out);
                            let mut keep = vec![];
                            for &x in &out {
                                if x >= next_ok {
                                    keep.push(x);
                                    next_ok = x.saturating_add(post);
                                }
                            }
                            if !keep.is_empty() {
                                sh.found.fetch_add(keep.len() as u64, Ordering::Relaxed);
                                sh.triggers.lock().expect("triggers").extend(keep);
                            }
                            sh.evaluated.fetch_add(n, Ordering::Relaxed);
                        }
                        None if sh.stop.load(Ordering::Relaxed) => break,
                        None => {
                            // let go before it was reached: the evaluation is dropped, not the data
                            ev.skip();
                            sh.skipped.fetch_add(n, Ordering::Relaxed);
                        }
                    }
                    sh.done_to.store(t + n as i64, Ordering::Release);
                }
            })
            .expect("a thread");
        run.with(|r| r.installed = true);
        Ok(Gate {
            bound: t.ring(),
            run,
            pre,
            post,
            ring: VecDeque::new(),
            ring_bytes: 0,
            tx: Some(tx),
            thread: Some(thread),
            shared,
            state: State::Waiting,
            rearm: i64::MIN,
            kept: 0,
            stop,
        })
    }

    /// Whether its count was reached (what comes after is let go).
    pub fn done(&self) -> bool {
        matches!(self.state, State::Done)
    }

    /// `n` samples from tick `t` (each line's bits): kept in the ring, handed to the evaluator, written to a window
    /// when one is open. The work for the spool goes into `out`.
    pub fn put(&mut self, t: i64, n: u64, cols: Vec<Vec<u8>>, out: &mut Vec<Out>) {
        if self.done() || n == 0 {
            return;
        }
        // pieces of whole bytes, at most PIECE samples and an eighth of the ring
        let lines = cols.len().max(1) as u64;
        let most = PIECE.min(self.bound / lines / 64 * 64).max(64);
        let mut at = 0u64;
        let whole = n <= most;
        let mut cols = Some(cols);
        while at < n {
            let k = if whole { n } else { most.min(n - at) };
            let pc = if whole {
                cols.take().expect("once")
            } else {
                cols.as_ref()
                    .expect("cols")
                    .iter()
                    .map(|c| slice_bits(c, at as usize, k as usize))
                    .collect()
            };
            let p = Arc::new(Piece {
                t: t + at as i64,
                n: k,
                cols: pc,
            });
            self.ring_bytes += p.bytes();
            if let Some(tx) = &self.tx {
                let _ = tx.send((p.t, p.n, Arc::downgrade(&p)));
            }
            self.ring.push_back(p);
            at += k;
            // the ring back within its bound before the next piece
            self.step(out, false);
            let held = self.ring_bytes;
            self.run.with(|r| r.ring_most = r.ring_most.max(held));
        }
    }

    fn ring_end(&self) -> Option<i64> {
        self.ring.back().map(|p| p.t + p.n as i64)
    }

    /// Windows opened, written and closed as far as the ring and the triggers found allow; the ring kept within
    /// what may still be needed and its bound. `fin`: the stream ended, a window open is closed short.
    fn step(&mut self, out: &mut Vec<Out>, fin: bool) {
        loop {
            match self.state {
                State::Done => {
                    self.ring.clear();
                    self.ring_bytes = 0;
                    return;
                }
                State::Window { trigger, w, end } => {
                    let lim = self.ring_end().unwrap_or(w).min(end);
                    let mut w = w;
                    for p in &self.ring {
                        let pe = p.t + p.n as i64;
                        if pe <= w || p.t >= lim {
                            continue;
                        }
                        let from = (w - p.t) as usize;
                        let k = (pe.min(lim) - w) as usize;
                        let cols = p.cols.iter().map(|c| slice_bits(c, from, k)).collect();
                        out.push(Out::Write { n: k as u64, cols });
                        w += k as i64;
                    }
                    if w >= end || fin {
                        let short = w < end;
                        out.push(Out::Close { short });
                        self.kept += 1;
                        let kept = self.kept;
                        self.run.with(|r| {
                            r.kept = kept;
                            r.ticks.push(trigger);
                            if short {
                                r.short += 1;
                            }
                        });
                        self.rearm = end;
                        if self.run.trigger.count.is_some_and(|c| kept >= c) {
                            self.state = State::Done;
                            self.shared.stop.store(true, Ordering::Relaxed);
                            self.run.with(|r| r.done = true);
                            self.stop.store(true, Ordering::SeqCst);
                            continue;
                        }
                        self.state = State::Waiting;
                        if fin {
                            continue;
                        }
                    } else {
                        self.state = State::Window { trigger, w, end };
                    }
                    self.trim(w.min(end));
                    if matches!(self.state, State::Window { .. }) {
                        return;
                    }
                }
                State::Waiting => {
                    // where the evaluator is, read before its triggers: every trigger before it is already there
                    let done_to = self.shared.done_to.load(Ordering::Acquire);
                    let next = {
                        let mut q = self.shared.triggers.lock().expect("triggers");
                        loop {
                            match q.front() {
                                Some(&x) if x < self.rearm => {
                                    q.pop_front();
                                }
                                Some(&x) => break Some(x),
                                None => break None,
                            }
                        }
                    };
                    let oldest = self.ring.front().map(|p| p.t);
                    match (next, oldest) {
                        (Some(x), Some(o)) if x >= o => {
                            self.shared.triggers.lock().expect("triggers").pop_front();
                            let ws = (x - self.pre).max(self.rearm).max(o);
                            if ws > x - self.pre {
                                self.run.with(|r| r.short_pre += 1);
                            }
                            out.push(Out::Open { tick0: ws, trigger: x });
                            self.state = State::Window {
                                trigger: x,
                                w: ws,
                                end: x + self.post,
                            };
                        }
                        (Some(x), _) if oldest.is_none_or(|o| x < o) => {
                            // its samples already let go (the ring at its bound)
                            self.shared.triggers.lock().expect("triggers").pop_front();
                            self.run.with(|r| r.missed += 1);
                        }
                        _ => {
                            // nothing to open yet: the ring keeps what a trigger still to be found may need
                            let need = done_to.saturating_sub(self.pre).max(self.rearm);
                            self.trim(need);
                            return;
                        }
                    }
                }
            }
        }
    }

    /// The ring's pieces that end at or before `need` let go, and the oldest past its bound.
    fn trim(&mut self, need: i64) {
        while let Some(p) = self.ring.front() {
            let pe = p.t + p.n as i64;
            if pe <= need || self.ring_bytes > self.bound {
                self.ring_bytes -= p.bytes();
                self.ring.pop_front();
            } else {
                break;
            }
        }
    }

    /// The stream broke (a loss): a window open is closed short, the ring let go (the evaluator starts over at the
    /// next piece, which does not follow on).
    pub fn cut(&mut self, out: &mut Vec<Out>) {
        if let State::Window { .. } = self.state {
            self.step(out, true);
        }
        self.ring.clear();
        self.ring_bytes = 0;
    }

    /// The stream's end: the evaluator given a while to reach the last samples, the triggers it found opened, a
    /// window still open closed short.
    pub fn finish(&mut self, out: &mut Vec<Out>) {
        self.tx = None;
        if !self.done() {
            let end = self.ring_end();
            let t0 = Instant::now();
            while end.is_some_and(|e| self.shared.done_to.load(Ordering::Acquire) < e) && t0.elapsed() < EVAL_END {
                std::thread::sleep(Duration::from_millis(2));
            }
            self.step(out, false);
            self.step(out, true);
        }
        self.shared.stop.store(true, Ordering::Relaxed);
        self.report();
    }

    /// The evaluator's counts into the run's report.
    fn report(&self) {
        let (e, s, f) = (
            self.shared.evaluated.load(Ordering::Relaxed),
            self.shared.skipped.load(Ordering::Relaxed),
            self.shared.found.load(Ordering::Relaxed),
        );
        self.run.with(|r| {
            r.evaluated = e;
            r.skipped = s;
            r.found = f;
        });
    }
}

impl Drop for Gate {
    fn drop(&mut self) {
        self.tx = None;
        self.shared.stop.store(true, Ordering::Relaxed);
        self.report();
        if let Some(t) = self.thread.take()
            && t.is_finished()
        {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pack(levels: &[u8]) -> Vec<u8> {
        let mut out = vec![0u8; levels.len().div_ceil(8)];
        for (i, &l) in levels.iter().enumerate() {
            out[i / 8] |= (l & 1) << (i % 8);
        }
        out
    }

    /// The triggers of `spec` over lines of levels, fed in pieces of `step`.
    fn run(spec: &str, names: &[&str], lines: &[Vec<u8>], rate: f64, step: usize) -> Vec<i64> {
        let c = Condition::parse(spec).unwrap();
        let names: Vec<String> = names.iter().map(|s| s.to_string()).collect();
        let mut ev = Evaluator::new(&c, &names, rate).unwrap();
        let n = lines[0].len();
        let mut out = vec![];
        let mut at = 0;
        while at < n {
            let k = step.min(n - at);
            let cols = lines.iter().map(|l| pack(&l[at..at + k])).collect();
            ev.feed(
                &Piece {
                    t: at as i64,
                    n: k as u64,
                    cols,
                },
                &mut out,
            );
            at += k;
        }
        out
    }

    #[test]
    fn specs_read_and_write_back() {
        for s in [
            "A=rise,B=1",
            "A=fall,pulse(A)>10us",
            "gap>1ms",
            "A=rise; B=fall,within=50us",
            "uart(RX,115200,8n1)=0x55",
            "uart(RX,9600,7e2,inv)=0x41&0x7f",
            "i2c(SCL,SDA)=0x50/w",
            "spi(CLK,MOSI,CS,mode=3,bits=16)=0xa5a5",
        ] {
            let c = Condition::parse(s).unwrap();
            assert_eq!(Condition::parse(&c.to_spec()).unwrap(), c, "{s}");
        }
        for bad in [
            "",
            "A",
            "A=up",
            "pulse(A)~3us",
            "uart(RX)=1",
            "A=rise,within=1us",
            "i2c(SCL,SDA)=0x80",
        ] {
            assert!(Condition::parse(bad).is_err(), "{bad}");
        }
        assert_eq!(Len::parse("20us").unwrap(), Len::Seconds(20e-6));
        let mut t = SoftTrigger::parse("A=rise").unwrap();
        t.pre = Len::Seconds(20e-6);
        t.post = Len::Samples(500);
        t.count = None;
        assert_eq!(SoftTrigger::from_json(&t.to_json()).unwrap(), t);
        assert_eq!(Len::parse("10k").unwrap(), Len::Samples(10_000));
    }

    #[test]
    fn a_pattern_is_found_where_the_pattern_search_finds_it() {
        // A: period 8, B: period 32 (a counter's bits 2 and 4)
        let n = 400;
        let a: Vec<u8> = (0..n).map(|i| ((i >> 2) & 1) as u8).collect();
        let b: Vec<u8> = (0..n).map(|i| ((i >> 4) & 1) as u8).collect();
        for step in [7, 64, 1000] {
            let got = run("A=rise,B=1", &["A", "B"], &[a.clone(), b.clone()], 1e6, step);
            let want: Vec<i64> = (1..n)
                .filter(|&i| a[i] == 1 && a[i - 1] == 0 && b[i] == 1)
                .map(|i| i as i64)
                .collect();
            assert_eq!(got, want, "step {step}");
            // levels alone: where they become as asked
            let got = run("A=1,B=0", &["A", "B"], &[a.clone(), b.clone()], 1e6, step);
            let ok = |i: usize| a[i] == 1 && b[i] == 0;
            let want: Vec<i64> = (1..n).filter(|&i| ok(i) && !ok(i - 1)).map(|i| i as i64).collect();
            assert_eq!(got, want, "step {step}");
        }
    }

    #[test]
    fn a_pulse_width_and_stages() {
        // a line with pulses high of 3, 10, 5 samples
        let mut l = vec![0u8; 100];
        for (s, w) in [(10, 3), (30, 10), (60, 5)] {
            for x in &mut l[s..s + w] {
                *x = 1;
            }
        }
        // 1 MHz: a sample is 1 us
        assert_eq!(
            run("A=fall,pulse(A)>4us", &["A"], std::slice::from_ref(&l), 1e6, 13),
            vec![40, 65]
        );
        assert_eq!(
            run("A=fall,pulse(A)=4us..6us", &["A"], std::slice::from_ref(&l), 1e6, 13),
            vec![65]
        );
        assert_eq!(
            run("A=fall,pulse(A)<4us", &["A"], std::slice::from_ref(&l), 1e6, 13),
            vec![13]
        );
        // stages: a rise, then a fall within 4 us
        assert_eq!(
            run("A=rise; A=fall,within=4us", &["A"], std::slice::from_ref(&l), 1e6, 9),
            vec![13]
        );
        assert_eq!(run("A=rise; A=fall", &["A"], &[l], 1e6, 9), vec![13, 40, 65]);
    }

    fn uart_line(bytes: &[u8], bit: usize, lead: usize) -> Vec<u8> {
        let mut l = vec![1u8; lead];
        for &b in bytes {
            l.extend(std::iter::repeat_n(0, bit));
            for k in 0..8 {
                l.extend(std::iter::repeat_n((b >> k) & 1, bit));
            }
            l.extend(std::iter::repeat_n(1, bit * 2));
        }
        l
    }

    #[test]
    fn decoded_values() {
        // UART at 100 kbaud, 1 MHz: 10 samples a bit
        let l = uart_line(&[0x12, 0x55, 0x34, 0x55], 10, 25);
        let got = run("uart(RX,100k)=0x55", &["RX"], std::slice::from_ref(&l), 1e6, 37);
        // the stop bit's middle of bytes 2 and 4: lead + k*110 + 9.5 bits
        assert_eq!(got, vec![25 + 110 + 95, 25 + 3 * 110 + 95]);
        assert_eq!(run("uart(RX,100k)=0x50&0xf0", &["RX"], &[l], 1e6, 64).len(), 2);

        // I2C: a start, 0x50 write, ack, then a start, 0x51 read
        let mut scl = vec![];
        let mut sda = vec![];
        let mut put = |c: u8, d: u8, k: usize| {
            for _ in 0..k {
                scl.push(c);
                sda.push(d);
            }
        };
        for byte in [0xa0u8, 0xa3] {
            put(1, 1, 5);
            put(1, 0, 5); // start
            for k in (0..8).rev() {
                let b = (byte >> k) & 1;
                put(0, b, 5);
                put(1, b, 5);
            }
            put(0, 0, 5);
            put(1, 0, 5); // ack clock
            put(0, 0, 5);
            put(1, 0, 5);
            put(1, 1, 5); // stop
        }
        let got = run(
            "i2c(SCL,SDA)=0x50",
            &["SCL", "SDA"],
            &[scl.clone(), sda.clone()],
            1e6,
            50,
        );
        assert_eq!(got.len(), 1);
        assert_eq!(
            run(
                "i2c(SCL,SDA)=0x51/r",
                &["SCL", "SDA"],
                &[scl.clone(), sda.clone()],
                1e6,
                50
            )
            .len(),
            1
        );
        assert!(run("i2c(SCL,SDA)=0x50/r", &["SCL", "SDA"], &[scl, sda], 1e6, 50).is_empty());

        // SPI mode 0, CS low around two words 0x3c, 0xa5
        let (mut clk, mut mosi, mut cs) = (vec![], vec![], vec![]);
        let mut put = |c: u8, d: u8, s: u8| {
            clk.push(c);
            mosi.push(d);
            cs.push(s);
        };
        for _ in 0..4 {
            put(0, 0, 1);
        }
        for byte in [0x3cu8, 0xa5] {
            for k in (0..8).rev() {
                let b = (byte >> k) & 1;
                put(0, b, 0);
                put(0, b, 0);
                put(1, b, 0);
                put(1, b, 0);
            }
        }
        put(0, 0, 1);
        let got = run(
            "spi(CLK,MOSI,CS)=0xa5",
            &["CLK", "MOSI", "CS"],
            &[clk, mosi, cs],
            1e6,
            11,
        );
        assert_eq!(got, vec![4 + 32 + 7 * 4 + 2]);
    }

    #[test]
    fn bits_sliced_anywhere() {
        let lv: Vec<u8> = (0..100).map(|i| ((i * 7 / 3) & 1) as u8).collect();
        let src = pack(&lv);
        for from in [0, 3, 8, 13] {
            for n in [1, 8, 9, 50] {
                assert_eq!(slice_bits(&src, from, n), pack(&lv[from..from + n]), "{from} {n}");
            }
        }
    }
}
