//! Meters that give a reading now and then - a multimeter, a bench supply, an electronic load - by a serial port (or
//! one carried over TCP): `meter:NAME@PORT`, `meter:NAME@tcp:HOST:PORT`. What a meter says and how it is asked is a
//! definition (`wireskein-meter/1`, TOML: `src/wireskein/decl/meters/`, the user's own beside WireSkein's settings in
//! `meters/`, or a file named by its path), so another one of a kind known here is a file, not code. What can be said
//! in one:
//!
//! - the link: its speed, and its frame (8n1, 7o1, 7e1, 7n2: all ten bits, the seven and their parity made here);
//! - what is sent once as a recording begins and ends (`start`, `stop`), and what is asked again and again (`ask`),
//!   every `every_ms`; a meter that sends by itself has no `ask`;
//! - `[text]`: lines up to `end`, read by patterns (`Pattern`), some of them only noted (`notes`: an alarm's name);
//! - `[modbus]`: registers of a Modbus RTU device;
//! - `[packet]`, `[lcd]`: bytes, codes at fixed places or the segments of the display (`packet.rs`).
//!
//! **A reading is held until the next.** A recording's analog line has a value every so often (100 a second unless
//! asked otherwise): the last reading, as the meter's own display shows it, from when it came. When none came for
//! three times as long as they should take, or the meter showed "over range", there is no value (NaN) until the next.
//! What a meter measures changes with its knob: each quantity is a line of its own (`Voltage`, `Resistance`), with no
//! value while the meter measures another.

use serde::Deserialize;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::sync::mpsc::RecvTimeoutError;
use std::time::Duration;
use wireskein_capture::clock::Instant;
use wireskein_capture::driver::{Hold, LineCap, OptionCap, OptionKind, RateLimit, Stage, StreamCaps};
use wireskein_capture::ratio::Ratio;
use wireskein_capture::{
    Acquired, AnalogChan, Caps, Chan, Ctl, Device, Driver, Error, Found, Loss, Mode, Open, Progress, Request, Result,
};
use wireskein_oep::transport::{self, Transport};

pub const FORMAT: &str = "wireskein-meter/1";

/// The meters WireSkein knows, by name.
const KNOWN: [(&str, &str); 7] = [
    (
        "xy-fz25",
        include_str!("../../../src/wireskein/decl/meters/xy-fz25.toml"),
    ),
    (
        "owon-xdm",
        include_str!("../../../src/wireskein/decl/meters/owon-xdm.toml"),
    ),
    (
        "metex-14",
        include_str!("../../../src/wireskein/decl/meters/metex-14.toml"),
    ),
    ("rd6006", include_str!("../../../src/wireskein/decl/meters/rd6006.toml")),
    ("ut61e", include_str!("../../../src/wireskein/decl/meters/ut61e.toml")),
    ("fs9721", include_str!("../../../src/wireskein/decl/meters/fs9721.toml")),
    (
        "dtm0660",
        include_str!("../../../src/wireskein/decl/meters/dtm0660.toml"),
    ),
];

/// The units a line may be in.
pub(crate) const UNITS: [&str; 16] = [
    "V", "A", "W", "Ohm", "F", "H", "Hz", "s", "Ah", "Wh", "VA", "°C", "°F", "K", "%", "dB",
];

/// Values a second, unless asked otherwise, and at most.
pub const RATE: u64 = 100;
const MOST_HZ: u64 = 1000;
/// Values of a recording's lines in all (as floats in memory).
const MOST: u64 = 60_000_000;
/// This many times as long as a reading should take without one: the last no longer holds.
const HOLDS: f64 = 3.0;

fn bad(what: impl std::fmt::Display) -> Error {
    Error::Value(format!("meter: {what}"))
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Definition {
    pub(crate) format: String,
    pub(crate) title: String,
    /// how often a reading comes, or is asked for
    pub(crate) every_ms: u64,
    /// each line's id and unit
    pub(crate) lines: Vec<(String, String)>,
    #[serde(default)]
    pub(crate) start: Vec<String>,
    #[serde(default)]
    pub(crate) stop: Vec<String>,
    #[serde(default)]
    pub(crate) ask: Vec<String>,
    pub(crate) link: LinkDef,
    pub(crate) text: Option<TextDef>,
    pub(crate) modbus: Option<ModbusDef>,
    pub(crate) packet: Option<crate::packet::PacketDef>,
    pub(crate) lcd: Option<crate::packet::LcdDef>,
    /// lines of JSON as `readings:` takes them (no file says so: `readings.rs`)
    #[serde(skip)]
    pub(crate) json: bool,
    /// the line of what the meter says it measures (`{mode}`; or the mode and the unit: "DC V")
    #[serde(default)]
    pub(crate) modes: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LinkDef {
    pub(crate) baud: u32,
    #[serde(default)]
    pub(crate) frame: Frame,
    /// the port's own two outputs, on unless said otherwise: some cables take their power from them
    #[serde(default = "yes")]
    pub(crate) dtr: bool,
    #[serde(default = "yes")]
    pub(crate) rts: bool,
}

/// A character on the line: all of ten bits, so the port always runs at 8N1 and seven bits get their parity here.
#[derive(Debug, Clone, Copy, PartialEq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum Frame {
    #[default]
    #[serde(rename = "8n1")]
    N8,
    #[serde(rename = "7o1")]
    O7,
    #[serde(rename = "7e1")]
    E7,
    #[serde(rename = "7n2")]
    N7,
}

impl Frame {
    fn out(self, b: u8) -> u8 {
        let odd = (b & 0x7F).count_ones() as u8 & 1;
        match self {
            Frame::N8 => b,
            Frame::O7 => b & 0x7F | (odd ^ 1) << 7,
            Frame::E7 => b & 0x7F | odd << 7,
            Frame::N7 => b | 0x80,
        }
    }
    /// None: its parity is wrong.
    fn taken(self, b: u8) -> Option<u8> {
        match self {
            Frame::N8 => Some(b),
            Frame::N7 => Some(b & 0x7F),
            _ => (self.out(b) == b).then_some(b & 0x7F),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TextDef {
    end: String,
    /// the lines it sends, the first that fits taken
    read: Vec<String>,
    /// lines that are no reading but worth telling (an alarm)
    #[serde(default)]
    notes: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ModbusDef {
    #[serde(default = "one")]
    unit: u8,
    /// 3: holding registers, 4: input registers
    #[serde(default = "three")]
    function: u8,
    address: u16,
    count: u16,
    read: Vec<Register>,
}

fn yes() -> bool {
    true
}
fn one() -> u8 {
    1
}
fn three() -> u8 {
    3
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct Register {
    line: String,
    at: u16,
    scale: f64,
    /// below 0 too (two's complement)
    #[serde(default)]
    signed: bool,
    /// of two registers: "high" word first, or "low"
    pair: Option<Pair>,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Pair {
    High,
    Low,
}

/// One piece of a line's pattern: text as it stands, or something in it.
#[derive(Debug, Clone, PartialEq)]
enum Piece {
    Text(String),
    /// `{NAME}` up to the text after it, `{NAME:N}` so many characters; `{}` anything, not looked at
    Field(String, Option<usize>),
}

/// How a line is read: `{Voltage}V,{Current}A,{}`. The names in braces are the definition's lines, or `value` (of the
/// line the mode says), `unit` (its unit, a prefix before it: "mV", "kOhm") and `mode`.
#[derive(Debug, Clone, PartialEq)]
struct Pattern(Vec<Piece>);

impl Pattern {
    fn of(text: &str) -> std::result::Result<Pattern, String> {
        let mut out = vec![];
        let mut rest = text;
        while !rest.is_empty() {
            let Some(at) = rest.find('{') else {
                out.push(Piece::Text(rest.into()));
                break;
            };
            if at > 0 {
                out.push(Piece::Text(rest[..at].into()));
            }
            let end = rest[at..].find('}').ok_or("a { without its }")? + at;
            let (name, n) = match rest[at + 1..end].split_once(':') {
                Some((name, n)) => (name, Some(n.parse().map_err(|_| format!("{{{name}:{n}}}: a count"))?)),
                None => (&rest[at + 1..end], None),
            };
            if n.is_none() && matches!(out.last(), Some(Piece::Field(_, None))) {
                return Err("two fields with nothing between them: give the first its length ({mode:2})".into());
            }
            out.push(Piece::Field(name.into(), n));
            rest = &rest[end + 1..];
        }
        Ok(Pattern(out))
    }
    fn names(&self) -> impl Iterator<Item = &str> {
        self.0.iter().filter_map(|p| match p {
            Piece::Field(n, _) if !n.is_empty() => Some(n.as_str()),
            _ => None,
        })
    }
    /// What the fields hold in `line`; None: it is another kind of line.
    fn fit<'a>(&'a self, line: &'a str) -> Option<Vec<(&'a str, &'a str)>> {
        let mut out = vec![];
        let mut rest = line;
        for (k, p) in self.0.iter().enumerate() {
            match p {
                Piece::Text(t) => rest = rest.strip_prefix(t.as_str())?,
                Piece::Field(name, n) => {
                    let end = match (n, self.0.get(k + 1)) {
                        (Some(n), _) => rest.char_indices().map(|c| c.0).chain([rest.len()]).nth(*n)?,
                        (None, Some(Piece::Text(t))) => rest.find(t.as_str())?,
                        (None, _) => rest.len(),
                    };
                    if !name.is_empty() {
                        out.push((name.as_str(), rest[..end].trim()));
                    }
                    rest = &rest[end..];
                }
            }
        }
        rest.trim().is_empty().then_some(out)
    }
}

/// A number as a meter writes it ("-0.012", " 11.90", "1.2E-03"); NaN where it shows none ("OL", ".OL", "----").
pub(crate) fn number(text: &str) -> Option<f64> {
    let t: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if let Ok(v) = t.parse::<f64>()
        && !t.to_ascii_lowercase().contains(['i', 'n'])
    {
        // (a bench meter's way to say "over range": 9.9E37, 1E9)
        return Some(if v.is_finite() && v.abs() < 9.8e36 { v } else { f64::NAN });
    }
    let bare: String = t.chars().filter(|c| !"+-. ".contains(*c)).collect();
    let over = ["OL", "0L", "L", "OVERLOAD", "OVLD", "OF", ""].contains(&bare.to_ascii_uppercase().as_str());
    over.then_some(f64::NAN)
}

/// A unit as a meter writes it: what it is times, and the unit ("mV": 0.001, "V").
pub(crate) fn unit(text: &str) -> Option<(f64, &'static str)> {
    let t = text.trim();
    let own = |t: &str| {
        let t = match t {
            "Ω" | "Ohms" | "ohm" | "OHM" | "ohms" => "Ohm",
            "C" | "degC" | "'C" | "℃" => "°C",
            "degF" | "'F" | "℉" => "°F",
            "HZ" | "hz" => "Hz",
            t => t,
        };
        UNITS.into_iter().find(|u| *u == t)
    };
    if let Some(u) = own(t) {
        return Some((1.0, u));
    }
    let first = t.chars().next()?;
    let times = match first {
        'p' => 1e-12,
        'n' => 1e-9,
        'u' | 'µ' | 'μ' => 1e-6,
        'm' => 1e-3,
        'k' | 'K' => 1e3,
        'M' => 1e6,
        'G' => 1e9,
        _ => return None,
    };
    Some((times, own(&t[first.len_utf8()..])?))
}

/// The CRC of Modbus RTU.
fn crc16(data: &[u8]) -> [u8; 2] {
    let mut crc = 0xFFFFu16;
    for b in data {
        crc ^= u16::from(*b);
        for _ in 0..8 {
            crc = if crc & 1 == 1 { crc >> 1 ^ 0xA001 } else { crc >> 1 };
        }
    }
    crc.to_le_bytes()
}

impl ModbusDef {
    fn request(&self) -> Vec<u8> {
        let mut out = vec![self.unit, self.function];
        out.extend(self.address.to_be_bytes());
        out.extend(self.count.to_be_bytes());
        out.extend(crc16(&out));
        out
    }
    /// The registers of the answer in `buf`, taken out of it (None: not all of it is there yet).
    fn answer(&self, buf: &mut Vec<u8>) -> Result<Option<Vec<u16>>> {
        let n = 2 * self.count as usize;
        while buf.len() >= 5 {
            let head = [self.unit, self.function];
            if buf[0] == self.unit && buf[1] == self.function | 0x80 && crc16(&buf[..3]) == buf[3..5] {
                let why = match buf[2] {
                    1 => "it does not know this function",
                    2 => "it has no such register",
                    _ => "it refused",
                };
                return Err(Error::Protocol(format!("meter: Modbus error {}: {why}", buf[2])));
            }
            if buf[..2] == head && buf[2] as usize == n {
                if buf.len() < n + 5 {
                    return Ok(None);
                }
                if crc16(&buf[..n + 3]) == buf[n + 3..n + 5] {
                    let words = buf[3..n + 3].as_chunks::<2>().0.iter().map(|w| u16::from_be_bytes(*w));
                    let words = words.collect();
                    buf.drain(..n + 5);
                    return Ok(Some(words));
                }
            }
            buf.remove(0); // (not where an answer begins)
        }
        Ok(None)
    }
    fn value(&self, r: &Register, words: &[u16]) -> f64 {
        let k = (r.at - self.address) as usize;
        let (raw, bits) = match r.pair {
            None => (u32::from(words[k]), 16),
            Some(p) => {
                let (a, b) = (u32::from(words[k]), u32::from(words[k + 1]));
                (if p == Pair::High { a << 16 | b } else { b << 16 | a }, 32)
            }
        };
        let v = if r.signed && raw >> (bits - 1) == 1 {
            f64::from(raw) - 2f64.powi(bits)
        } else {
            f64::from(raw)
        };
        v * r.scale
    }
}

impl Definition {
    /// A definition's text, checked: every name in it one of its lines.
    fn parse(text: &str, from: &str) -> Result<Definition> {
        let no = |e: String| bad(format!("{from}: {e}"));
        let d: Definition = toml::from_str(text).map_err(|e| no(e.to_string()))?;
        if d.format != FORMAT {
            return Err(no(format!("format {:?}, this version reads {FORMAT:?}", d.format)));
        }
        if d.every_ms == 0 || d.link.baud == 0 || d.lines.is_empty() {
            return Err(no("every_ms, baud: above 0; lines: one or more".into()));
        }
        for (l, u) in &d.lines {
            if !UNITS.contains(&u.as_str()) {
                return Err(no(format!("{l}: no unit {u} (known: {})", UNITS.join(", "))));
            }
        }
        let known = |l: &str| match d.unit_of(l) {
            Some(_) => Ok(()),
            None => Err(no(format!("{l}: not one of its lines"))),
        };
        d.modes.values().try_for_each(|l| known(l))?;
        if let Some(p) = &d.packet {
            p.check().map_err(|e| no(format!("packet: {e}")))?;
            p.case.iter().try_for_each(|c| known(&c.line))?;
        }
        if let Some(l) = &d.lcd {
            l.check().map_err(|e| no(format!("lcd: {e}")))?;
            if d.modes.is_empty() {
                return Err(no("lcd: which line each mode and unit is, [modes] says".into()));
            }
        }
        let bytes = usize::from(d.packet.is_some()) + usize::from(d.lcd.is_some());
        match (&d.text, &d.modbus) {
            (None, None) if bytes == 1 => {}
            _ if bytes > 0 => return Err(no("one of [text], [modbus], [packet] and [lcd]".into())),
            (Some(t), None) => {
                if t.end.is_empty() {
                    return Err(no("text.end: what a line ends with".into()));
                }
                for p in d.patterns().map_err(no)? {
                    let of_mode = p.names().any(|n| n == "value");
                    if of_mode && d.modes.is_empty() {
                        return Err(no("{value}: of which line, [modes] says".into()));
                    }
                    let own = |n: &&str| !["value", "unit", "mode"].contains(n);
                    p.names().filter(own).try_for_each(known)?;
                }
            }
            (None, Some(m)) => {
                if !d.ask.is_empty() {
                    return Err(no("ask: a Modbus device is asked for its registers".into()));
                }
                for r in &m.read {
                    known(&r.line)?;
                    let last = u32::from(r.at) + u32::from(r.pair.is_some());
                    if r.at < m.address || last >= u32::from(m.address) + u32::from(m.count) {
                        return Err(no(format!("{}: register {} is not among those read", r.line, r.at)));
                    }
                }
                if !(1..=125).contains(&m.count) || !(3..=4).contains(&m.function) {
                    return Err(no("modbus: function 3 or 4, count 1 to 125".into()));
                }
            }
            _ => return Err(no("one of [text], [modbus], [packet] and [lcd]".into())),
        }
        Ok(d)
    }
    fn unit_of(&self, line: &str) -> Option<&'static str> {
        let u = &self.lines.iter().find(|l| l.0 == line)?.1;
        // (one of another program's own: few, short, once a capture)
        let own = || self.json.then(|| &*Box::leak(u.clone().into_boxed_str()));
        UNITS.into_iter().find(|k| k == u).or_else(own)
    }
    fn patterns(&self) -> std::result::Result<Vec<Pattern>, String> {
        let t = self.text.iter().flat_map(|t| &t.read);
        t.map(|p| Pattern::of(p).map_err(|e| format!("{p}: {e}"))).collect()
    }
    fn every(&self) -> Duration {
        Duration::from_millis(self.every_ms)
    }
}

/// The user's own definitions: `meters/` beside WireSkein's settings.
fn own_dir() -> Option<std::path::PathBuf> {
    Some(wireskein_capture::driver::wireskein_dir()?.join("meters"))
}

/// The names that can be given, those of WireSkein first.
fn names() -> Vec<String> {
    let mut out: Vec<String> = KNOWN.iter().map(|k| k.0.to_string()).collect();
    let mut own: Vec<String> = (own_dir()
        .and_then(|d| std::fs::read_dir(d).ok())
        .into_iter()
        .flatten()
        .flatten())
    .filter_map(|e| Some(e.file_name().to_str()?.strip_suffix(".toml")?.to_string()))
    .collect();
    own.sort();
    out.extend(own);
    out
}

pub(crate) fn definition(name: &str) -> Result<Definition> {
    let read = |p: &std::path::Path| {
        let text = std::fs::read_to_string(p).map_err(|e| Error::NotFound(format!("meter: {}: {e}", p.display())))?;
        Definition::parse(&text, &p.display().to_string())
    };
    if name.ends_with(".toml") {
        return read(name.as_ref());
    }
    // (the user's before WireSkein's own: one put right for a meter that says it otherwise)
    if let Some(p) = own_dir()
        .map(|d| d.join(format!("{name}.toml")))
        .filter(|p| p.is_file())
    {
        return read(&p);
    }
    match KNOWN.iter().find(|k| k.0 == name) {
        Some((_, text)) => Definition::parse(text, name),
        None => Err(bad(format!(
            "no definition {name:?} (known: {}; or a file: ./mine.toml)",
            names().join(", ")
        ))),
    }
}

/// `NAME@PORT[?KEY=VALUE]` apart: the definition, with what the address changes in it, and the port.
fn at(address: &str) -> Result<(String, Definition, String)> {
    let (a, set) = address.split_once('?').unwrap_or((address, ""));
    let (name, port) = a.split_once('@').unwrap_or((a, ""));
    if name.is_empty() {
        return Err(bad(format!(
            "which one, and at which port: meter:NAME@PORT (NAME: {})",
            names().join(", ")
        )));
    }
    let mut d = definition(name)?;
    for kv in set.split('&').filter(|kv| !kv.is_empty()) {
        let known = match (kv.split_once('='), &mut d) {
            (Some(("baud", v)), d) => v.parse().ok().filter(|b| *b > 0).map(|b| d.link.baud = b),
            (Some(("unit", v)), Definition { modbus: Some(m), .. }) => v.parse().ok().map(|u| m.unit = u),
            _ => None,
        };
        known.ok_or_else(|| bad(format!("?{kv}: baud=RATE, or a Modbus device's unit=NUMBER")))?;
    }
    if port.is_empty() {
        return Err(bad(format!(
            "at which port: meter:{name}@/dev/ttyUSB0, meter:{name}@COM5 or meter:{name}@tcp:HOST:PORT"
        )));
    }
    Ok((name.into(), d, port.into()))
}

/// The lines of the meter `source` names, for a capture that was not told which: None: another kind of source.
pub fn settled(source: &str) -> Result<Option<crate::scope::Settled>> {
    let d = match (source.strip_prefix("meter:"), source.strip_prefix("readings:")) {
        (Some(address), _) => at(address)?.1,
        (_, Some(address)) => crate::readings::told(address)?,
        _ => return Ok(None),
    };
    Ok(Some(crate::scope::Settled {
        channels: vec![],
        analog: d.lines.into_iter().map(|l| l.0).collect(),
        rate_hz: RATE,
        samples: 60 * RATE,
    }))
}

pub struct Meters;

impl Driver for Meters {
    fn kind(&self) -> &'static str {
        "meter"
    }
    fn about(&self) -> &'static str {
        "a multimeter, bench supply or electronic load that gives a reading now and then, by a serial port (meter:NAME@PORT; NAME: a definition's, xy-fz25, owon-xdm, metex-14, rd6006, ut61e, fs9721, dtm0660 or a file of your own)"
    }
    fn list(&self) -> Result<Vec<Found>> {
        // (a serial port does not say what is at its other end, and none is opened to see)
        Ok(vec![])
    }
    fn open(&self, address: &str, _how: &Open) -> Result<Box<dyn Device>> {
        let (name, def, port) = at(address)?;
        let link = match port.strip_prefix("tcp:") {
            Some(to) => {
                let no = || bad(format!("{port}: tcp:HOST:PORT"));
                let (host, p) = to.rsplit_once(':').ok_or_else(no)?;
                transport::open_tcp(host, p.parse().map_err(|_| no())?)?
            }
            None => transport::open_serial_lines(&port, def.link.baud, Some((def.link.dtr, def.link.rts)))?,
        };
        Ok(Box::new(Meter::over(link.noted("meter"), name, def, port)?))
    }
}

/// What one line, or one answer, says.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Said {
    /// what follows was measured then, seconds by the sender's own clock
    At(f64),
    /// a line's value (NaN: over range)
    Value(String, f64),
    Note(String),
}

/// What comes from the meter, made into readings.
pub(crate) struct Reader {
    def: Definition,
    patterns: Vec<Pattern>,
    buf: Vec<u8>,
    /// what it measures, as it said last
    mode: String,
    /// what of it was not understood: how many bytes, and the last of them as text
    odd: (u64, String),
}

impl Reader {
    pub(crate) fn new(def: Definition) -> Result<Reader> {
        let patterns = def.patterns().map_err(bad)?;
        Ok(Reader {
            def,
            patterns,
            buf: vec![],
            mode: String::new(),
            odd: (0, String::new()),
        })
    }

    pub(crate) fn take(&mut self, bytes: &[u8]) -> Result<Vec<Said>> {
        let frame = self.def.link.frame;
        self.buf.extend(bytes.iter().filter_map(|b| frame.taken(*b)));
        let mut out = vec![];
        if let Some(m) = &self.def.modbus {
            while let Some(words) = m.answer(&mut self.buf)? {
                out.extend(m.read.iter().map(|r| Said::Value(r.line.clone(), m.value(r, &words))));
            }
            return Ok(out);
        }
        while let Some(p) = match (&self.def.packet, &self.def.lcd) {
            (Some(d), _) => d.next(&mut self.buf),
            (_, Some(d)) => d.next(&mut self.buf),
            _ => None,
        } {
            let got = match (&self.def.packet, &self.def.lcd) {
                (Some(d), _) => d.read(&p),
                (_, Some(d)) => d.read(&p, &self.def.modes),
                _ => Ok(None),
            };
            match got {
                Ok(v) => out.extend(v.map(|(l, v)| Said::Value(l, v))),
                Err(e) => self.odd = (self.odd.0 + p.len() as u64, e),
            }
        }
        if self.def.packet.is_some() || self.def.lcd.is_some() {
            return Ok(out);
        }
        let end = self.def.text.as_ref().map_or(vec![], |t| t.end.clone().into_bytes());
        let end = if self.def.json { b"\n".to_vec() } else { end };
        while let Some(k) = self.buf.windows(end.len()).position(|w| w == end) {
            let line: Vec<u8> = self.buf.drain(..k + end.len()).take(k).collect();
            let line = String::from_utf8_lossy(&line).into_owned();
            let line = line.trim_matches(['\r', '\n', '\0']);
            if line.is_empty() {
                continue;
            }
            let said = if self.def.json {
                crate::readings::line(line, &self.def.lines)
            } else {
                self.line(line)
            };
            match said {
                Some(s) => out.extend(s),
                None => self.odd = (self.odd.0 + line.len() as u64, line.chars().take(60).collect()),
            }
        }
        // (no line is this long: another speed's noise)
        if self.buf.len() > 4096 {
            let tail: String = String::from_utf8_lossy(&self.buf[..60]).into_owned();
            self.odd = (self.odd.0 + self.buf.len() as u64, tail);
            self.buf.clear();
        }
        Ok(out)
    }

    /// A line of text: its readings (None: none of the patterns' lines).
    fn line(&mut self, line: &str) -> Option<Vec<Said>> {
        let notes = self.def.text.as_ref().map(|t| &t.notes);
        if notes.is_some_and(|n| n.iter().any(|x| x == line.trim())) {
            return Some(vec![Said::Note(line.trim().into())]);
        }
        for p in &self.patterns {
            let Some(fields) = p.fit(line) else { continue };
            let get = |k: &str| fields.iter().find(|f| f.0 == k).map(|f| f.1);
            let mut out = vec![];
            let mut fits = true;
            for (name, text) in fields.iter().filter(|f| !["value", "unit", "mode"].contains(&f.0)) {
                match number(text) {
                    Some(v) => out.push(Said::Value(name.to_string(), v)),
                    None => fits = false,
                }
            }
            let value = get("value").map(number);
            if !fits || value == Some(None) {
                continue;
            }
            let (times, of) = match get("unit") {
                None => (1.0, None),
                Some(u) => {
                    let Some((times, u)) = unit(u) else { continue };
                    (times, Some(u))
                }
            };
            if let Some(m) = get("mode") {
                self.mode = m.into();
            }
            if let Some(Some(v)) = value {
                let key = match of {
                    Some(u) => format!("{} {u}", self.mode),
                    None => self.mode.clone(),
                };
                // (measuring what the definition has no line for: no reading, and no wonder)
                if let Some(l) = self.def.modes.get(&key) {
                    out.push(Said::Value(l.clone(), v * times));
                }
            }
            return Some(out);
        }
        None
    }
}

/// One line's values, one every tick of the recording.
#[derive(Debug, Clone, Default)]
struct Track {
    values: Vec<f32>,
    last: Option<(f64, f32)>,
}

impl Track {
    /// Its values up to time `t` (in ticks): the last reading for as long as it `holds`, then none.
    fn until(&mut self, t: f64, holds: f64) {
        let to = t.max(0.0).ceil() as usize;
        let (from, v) = self.last.unwrap_or((f64::NEG_INFINITY, f32::NAN));
        while self.values.len() < to {
            let here = self.values.len() as f64;
            self.values.push(if here - from <= holds { v } else { f32::NAN });
        }
    }
    fn put(&mut self, t: f64, v: f64, holds: f64) {
        self.until(t, holds);
        self.last = Some((t, v as f32));
    }
}

pub(crate) struct Meter {
    pub(crate) link: Transport,
    pub(crate) name: String,
    pub(crate) def: Definition,
    pub(crate) port: String,
    /// what came with the header already (`readings:`)
    pub(crate) early: Vec<u8>,
}

impl Meter {
    fn over(link: Transport, name: String, def: Definition, port: String) -> Result<Meter> {
        let early = vec![];
        Ok(Meter {
            link,
            name,
            def,
            port,
            early,
        })
    }

    fn send(&mut self, text: &[u8]) -> Result<()> {
        let f = self.def.link.frame;
        let out: Vec<u8> = text.iter().map(|b| f.out(*b)).collect();
        Ok(self.link.write(&out)?)
    }

    fn drained(&self) {
        while self.link.rx.recv_timeout(Duration::from_millis(1)).is_ok() {}
    }

    fn take(&mut self, req: &Request, ctl: &Ctl) -> Result<Acquired> {
        let hz = req.analog_rate_hz.unwrap_or(req.rate_hz);
        if !(1..=MOST_HZ).contains(&hz) {
            return Err(bad(format!(
                "{hz} values a second: 1 to {MOST_HZ} (it gives one every {} ms; the last is held)",
                self.def.every_ms
            )));
        }
        let want = match req.mode {
            Mode::OneShot => Some(req.analog_samples.unwrap_or(req.samples)),
            _ => req.duration().map(|d| (d * hz as f64).round().max(1.0) as u64),
        };
        if want.unwrap_or(0).saturating_mul(req.analog.len() as u64) > MOST {
            return Err(bad(format!(
                "{} values of {} lines: {MOST} at most in all (--rate 10: fewer)",
                want.unwrap_or(0),
                req.analog.len()
            )));
        }
        let mut reader = Reader::new(self.def.clone())?;
        if !self.def.json {
            self.drained();
        }
        for s in self.def.start.clone() {
            self.send(s.as_bytes())?;
        }
        ctl.starting();
        let (t0, unix) = (Instant::now(), wireskein_capture::clock::unix());
        let every = self.def.every();
        let holds = (HOLDS * every.as_secs_f64()).max(1.0 / hz as f64) * hz as f64;
        // no word for this long: its cable, its speed, or it is off
        let silent = (every * 5).max(Duration::from_secs(5));
        let mut asks: Vec<Vec<u8>> = self.def.ask.iter().map(|a| a.clone().into_bytes()).collect();
        asks.extend(self.def.modbus.as_ref().map(ModbusDef::request));
        let mut tracks: BTreeMap<String, Track> = BTreeMap::new();
        let mut notes: Vec<Value> = vec![];
        let (mut next, mut asking, mut asked) = (t0, 0usize, t0);
        // the sender's clock on this recording's time, seconds: from its first reading on
        let mut theirs: Option<f64> = None;
        let mut early = std::mem::take(&mut self.early);
        let (mut heard, mut read, mut bytes, mut told) = (t0, 0u64, 0u64, t0);
        let mut lost: Option<String> = None;
        let end = 'taken: loop {
            let now = Instant::now();
            let at = (now - t0).as_secs_f64() * hz as f64;
            if let Some(n) = want.filter(|n| at >= *n as f64) {
                break n;
            }
            if ctl.stopped() || at * req.analog.len() as f64 > MOST as f64 {
                break (at as u64).max(1);
            }
            // (each question after the answer to the one before, or a while without one)
            if !asks.is_empty() && now >= next {
                self.send(&asks[asking])?;
                asked = now;
                asking = (asking + 1) % asks.len();
                let wait = if asking == 0 { every } else { every / 4 };
                next = now + wait;
            }
            let wait = Duration::from_millis(if asks.is_empty() { 50 } else { 10 });
            let came = match early.is_empty() {
                true => self.link.rx.recv_timeout(wait),
                false => Ok(std::mem::take(&mut early)),
            };
            match came {
                Ok(b) => {
                    // (what was asked for was measured between the question and the answer)
                    let came = Instant::now();
                    let when = if asks.is_empty() {
                        came
                    } else {
                        asked + (came - asked) / 2
                    };
                    let mut t = (when - t0).as_secs_f64() * hz as f64;
                    bytes += b.len() as u64;
                    for s in reader.take(&b)? {
                        match s {
                            Said::At(s) => {
                                let by = *theirs.get_or_insert(t / hz as f64 - s);
                                t = ((s + by) * hz as f64).max(0.0);
                                // (a clock that jumped: no room for all the time up to there)
                                if t * req.analog.len() as f64 > MOST as f64 {
                                    let last = tracks.values().filter_map(|t| t.last).fold(0.0, |a, b| b.0.max(a));
                                    lost = Some(format!(
                                        "a reading's time is {} s after the start, more than a recording holds",
                                        (t / hz as f64).round()
                                    ));
                                    break 'taken (last.ceil() as u64).max(1);
                                }
                            }
                            Said::Value(line, v) => {
                                tracks.entry(line).or_default().put(t, v, holds);
                                (heard, read) = (came, read + 1);
                            }
                            Said::Note(n) => {
                                notes.push(json!([t / hz as f64, n]));
                                heard = came;
                            }
                        }
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                // (a program that has said all it had to)
                Err(RecvTimeoutError::Disconnected) if self.def.json && read > 0 => {
                    let last = tracks.values().filter_map(|t| t.last).fold(0.0, |a, b| b.0.max(a));
                    let end = (last.ceil() as u64 + 1).max(at as u64);
                    break want.map_or(end, |n| end.min(n));
                }
                Err(RecvTimeoutError::Disconnected) if read == 0 => {
                    return Err(Error::Connection("meter: the link ended".into()));
                }
                Err(RecvTimeoutError::Disconnected) => {
                    lost = Some("the link to the meter ended".into());
                    break (at as u64).max(1);
                }
            }
            if heard.elapsed() > silent {
                let why = self.quiet(&reader, bytes);
                if read == 0 {
                    return Err(Error::Timeout(why));
                }
                lost = Some(why);
                break (at as u64).max(1);
            }
            if told.elapsed() >= Duration::from_millis(200) {
                told = Instant::now();
                ctl.tell(&Progress {
                    stage: Stage::Taking,
                    elapsed_s: t0.elapsed().as_secs_f64(),
                    bytes,
                    of_bytes: None,
                    backlog: 0,
                    losses: 0,
                });
            }
        };
        for s in self.def.stop.clone() {
            let _ = self.send(s.as_bytes());
        }

        let mut channels = vec![];
        for (name, id, _) in &req.analog {
            let mut t = tracks.remove(id).unwrap_or_default();
            t.until(end as f64, holds);
            t.values.truncate(end as usize);
            channels.push(Chan::Analog(Box::new(AnalogChan {
                name: name.clone(),
                n: t.values.len() as u64,
                data: t.values.iter().flat_map(|v| v.to_le_bytes()).collect(),
                rate: Ratio::new(hz as i128, 1),
                t0: Ratio::new(0, 1),
                width: 32,
                value_bits: None,
                zero: None,
                scale_nv: None,
                unit: self.def.unit_of(id).unwrap_or("V"),
                float: true,
                acquisition: Map::new(),
            })));
        }
        // a quantity it never measured (its knob elsewhere) is no line of the recording, unless it is the only one
        let some = |c: &Chan| matches!(c, Chan::Analog(a) if a.data.as_chunks::<4>().0.iter().any(|v| !f32::from_le_bytes(*v).is_nan()));
        if channels.iter().any(some) {
            channels.retain(some);
        }
        let mut meta = Map::new();
        let mut probe = self.facts();
        probe.insert("readings".into(), json!(read));
        if !notes.is_empty() {
            probe.insert("notes".into(), json!(notes));
        }
        meta.insert("probe".into(), Value::Object(probe));
        // its clock is this computer's; a reading comes some tens of milliseconds after it was measured, or more
        meta.insert(wireskein_capture::when::START.into(), json!(unix.as_nanos() as i64));
        meta.insert(
            wireskein_capture::when::UNCERTAINTY.into(),
            json!(every.as_nanos() as i64 / 2),
        );
        let lost = lost.map(|why| Loss::new(0, why, true)).into_iter().collect();
        Ok(Acquired {
            tick_hz: (hz, 1),
            meta,
            channels,
            parts: None,
            lost,
            layout: "timeline".into(),
            temp_dir: None,
            samples: Some(end),
        })
    }

    /// Why no reading comes.
    fn quiet(&self, r: &Reader, bytes: u64) -> String {
        let title = &self.def.title;
        match (bytes, r.odd.0) {
            (0, _) if self.def.json => format!("readings: {title}: no reading came from {}", self.port),
            (0, _) => format!(
                "meter: {title}: nothing came from {} (is it on and sending, its cable right: its TX to the adapter's RX?)",
                self.port
            ),
            (n, 0) => format!(
                "meter: {title}: {n} bytes came from {}, none of them a line (another speed than {}? ?baud=)",
                self.port, self.def.link.baud
            ),
            _ => format!(
                "meter: {title}: it sent {:?}, which is not what {} says it sends",
                r.odd.1, self.name
            ),
        }
    }
}

impl Device for Meter {
    fn facts(&self) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("driver".into(), json!(if self.def.json { "readings" } else { "meter" }));
        m.insert("model".into(), json!(self.def.title));
        m.insert("definition".into(), json!(self.name));
        m.insert("port".into(), json!(self.port));
        m
    }
    fn hold(&self) -> Hold {
        Hold::Lock {
            what: "its serial port, opened by one program at a time".into(),
        }
    }
    fn caps(&mut self) -> Result<Caps> {
        Ok(Caps {
            lines: (self.def.lines.iter())
                .map(|l| LineCap {
                    id: l.0.clone(),
                    analog: true,
                })
                .collect(),
            stream: Some(StreamCaps {
                limits: vec![RateLimit {
                    lines: self.def.lines.len(),
                    max_hz: MOST_HZ,
                }],
                ..StreamCaps::default()
            }),
            modes: vec![Mode::OneShot, Mode::Stream],
            options: vec![OptionCap::new(
                "analog_rate_hz",
                "Values a second",
                OptionKind::Int {
                    min: 1,
                    max: MOST_HZ as i64,
                },
                json!(RATE),
                "Hz",
                "How finely the recording keeps when each reading came; the reading is held until the next.",
            )],
            ..Caps::default()
        })
    }
    fn capture(&mut self, req: &Request, ctl: &Ctl) -> Result<Acquired> {
        self.caps()?.check(req)?;
        self.take(req, ctl)
    }
    fn close(self: Box<Self>) -> Result<()> {
        Ok(())
    }
}

#[cfg(test)]
#[path = "meter_tests.rs"]
mod tests;
