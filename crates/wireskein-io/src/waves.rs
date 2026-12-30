//! What oscilloscopes and an analyzer save in files of their own, a channel each: Tektronix's `.isf`, LeCroy's `.trc`,
//! and Logic 2's binary export (`digital_0.bin`, `analog_0.bin`); or all of their channels: Keysight's, RIGOL's and
//! Siglent's `.bin`. Told apart by their content; each a channel of
//! voltages, or a line's changes, with its times. Those of one time are made one recording (`joined`).
//!
//! - `.isf`: words before the wave (`:WFMPRE:...;XINCR 2.0E-8;...:CURVE #6200000...`), its keys in full or cut short.
//! - `.trc`: a block `WAVEDESC` of fixed places, texts, the segments' trigger times, the samples.
//! - Logic 2's (versions 0 and 1): `<SALEAE>`, a version, a kind; version 1 has several stretches.
//! - Keysight's (Agilent's) and RIGOL's `.bin`: `AG` or `RG`, a version, then for each channel (and segment) a header
//!   that says its own size, and its samples in volts, or its digital channels as one number a sample, a bit a
//!   line. The size of the file is of 4 or of 8 bytes.
//! - Siglent's `.bin` of format 4: a header of fixed places, then each channel's counts.

use crate::table::{quanta, round_rate};
use crate::{Analog, Capture, Kind, Line, Part};
use serde_json::{Map, json};
use std::collections::BTreeMap;

/// Bytes looked at to tell one.
pub const HEAD: usize = 512;
const SALEAE: &[u8] = b"<SALEAE>";
const WAVEDESC: &[u8] = b"WAVEDESC";
/// The fewest bytes of a LeCroy's description.
const DESCRIBED: usize = 346;

/// A channel over one stretch of time.
#[derive(Debug, Clone, PartialEq)]
pub struct Wave {
    pub name: String,
    /// the first sample's time, in seconds from the trigger (or as the file counts them)
    pub start: f64,
    pub of: Of,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Of {
    Volts {
        rate_hz: (i64, i64),
        unit: String,
        values: Vec<f64>,
    },
    /// a line's changes: their times, when it ends, how many times a second it was looked at (None: not said)
    Logic {
        initial: u8,
        times: Vec<f64>,
        end: f64,
        rate: Option<f64>,
    },
}

impl Wave {
    /// Whether it is not of another's time: an oscilloscope's as long and begun with it, to a sample; `any`: no moment
    /// of both.
    pub fn apart(&self, o: &Wave, any: bool) -> bool {
        let (a, b) = (self.seconds(), o.seconds());
        if any {
            return self.start > o.start + b || o.start > self.start + a;
        }
        let one = match &o.of {
            Of::Volts { rate_hz, .. } => rate_hz.1 as f64 / rate_hz.0 as f64,
            Of::Logic { .. } => 0.0,
        };
        (self.start - o.start).abs() > one || (a - b).abs() > one / 2.0
    }

    fn seconds(&self) -> f64 {
        match &self.of {
            Of::Volts { rate_hz, values, .. } => values.len() as f64 * rate_hz.1 as f64 / rate_hz.0 as f64,
            Of::Logic { end, .. } => end - self.start,
        }
    }
}

/// What these bytes are, by how they begin.
pub fn kind_of(b: &[u8]) -> Option<Kind> {
    let head = &b[..b.len().min(HEAD)];
    if head.starts_with(SALEAE) {
        return Some(Kind::Saleae);
    }
    if described(head).is_some() {
        return Some(Kind::Trc);
    }
    if boxed(head).is_some() || is_siglent(head) {
        return Some(Kind::Bin);
    }
    let text = head.trim_ascii_start();
    let text = text.strip_prefix(b":").unwrap_or(text);
    let begins = |w: &[u8]| text.len() > w.len() && text[..w.len()].eq_ignore_ascii_case(w);
    (begins(b"WFMP") || begins(b"WFMO") || begins(b"BYT_N")).then_some(Kind::Isf)
}

/// Where a LeCroy's description begins (after the few bytes that say how long the file is).
fn described(b: &[u8]) -> Option<usize> {
    b[..b.len().min(64)].windows(WAVEDESC.len()).position(|w| w == WAVEDESC)
}

/// Where the first channel's header begins in a Keysight's or a RIGOL's file (after a file's size of 4 bytes, or 8).
fn boxed(b: &[u8]) -> Option<usize> {
    let told = b.get(..4).filter(|b| b.starts_with(b"AG") || b.starts_with(b"RG"));
    told.filter(|b| b[2..].iter().all(|c| c.is_ascii_digit() || matches!(c, 0 | b' ')))?;
    let word = |at: usize| Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?) as usize);
    [12, 16]
        .into_iter()
        .find(|&at| word(at).is_some_and(|n| HEADER.contains(&n)))
}

/// Whether it is a Siglent's file of format 4: its version, where its samples begin, four channels on or off, and the
/// decimal prefix of each one's volts a division.
fn is_siglent(b: &[u8]) -> bool {
    let word = |at: usize| (b.get(at..at + 4)).map(|w| w.iter().rev().fold(0, |a, x| a << 8 | *x as u32));
    word(0) == Some(4)
        && word(4).is_some_and(|n| (0x400..=0x10_0000).contains(&n))
        && (0..4).all(|k| word(8 + 4 * k).is_some_and(|on| on <= 1))
        && (0..4).all(|k| word(0x20 + 0x28 * k).is_some_and(|m| m <= 16))
}

/// How long such a channel's header may be.
const HEADER: std::ops::RangeInclusive<usize> = 128..=1024;

/// The numbers of a file, one after another.
#[derive(Clone, Copy)]
struct Bytes<'a> {
    b: &'a [u8],
    at: usize,
    big: bool,
}

impl<'a> Bytes<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self.at.checked_add(n).filter(|&e| e <= self.b.len());
        let end = end.ok_or("cut short: fewer samples than it says")?;
        let got = &self.b[self.at..end];
        self.at = end;
        Ok(got)
    }

    fn uint(&mut self, n: usize) -> Result<u64, String> {
        let big = self.big;
        let b = self.take(n)?;
        let add = |a: u64, x: &u8| a << 8 | *x as u64;
        Ok(if big {
            b.iter().fold(0, add)
        } else {
            b.iter().rev().fold(0, add)
        })
    }

    /// How many there are of something, as large as a file can be.
    fn count(&mut self, n: usize) -> Result<usize, String> {
        usize::try_from(self.uint(n)?).map_err(|_| "more samples than a file holds".into())
    }

    fn double(&mut self) -> Result<f64, String> {
        self.uint(8).map(f64::from_bits)
    }

    fn float(&mut self) -> Result<f64, String> {
        self.uint(4).map(|x| f32::from_bits(x as u32) as f64)
    }

    /// `n` samples of `size` bytes each, as numbers.
    fn samples(&mut self, n: usize, size: usize, form: Form) -> Result<Vec<f64>, String> {
        let all = self.take(n.checked_mul(size).ok_or("more samples than a file holds")?)?;
        let mut of = Bytes {
            b: all,
            at: 0,
            big: self.big,
        };
        (0..n)
            .map(|_| {
                let x = of.uint(size)?;
                Ok(match form {
                    Form::Float if size == 8 => f64::from_bits(x),
                    Form::Float => f32::from_bits(x as u32) as f64,
                    Form::Whole => x as f64,
                    Form::Signed => ((x << (64 - 8 * size)) as i64 >> (64 - 8 * size)) as f64,
                })
            })
            .collect()
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Form {
    Signed,
    Whole,
    Float,
}

fn text(b: &[u8]) -> String {
    let b = b.split(|c| *c == 0).next().unwrap_or_default();
    String::from_utf8_lossy(b).trim().to_string()
}

/// A Tektronix `.isf`: the words before the wave, then its samples.
fn isf(b: &[u8]) -> Result<Vec<Vec<Wave>>, String> {
    let curve = (b.windows(5).position(|w| w.eq_ignore_ascii_case(b":CURV"))).ok_or("no :CURVE in it: no samples")?;
    let words = String::from_utf8_lossy(&b[..curve]).into_owned();
    let mut said: Vec<(String, String)> = vec![];
    let mut quoted = false;
    for field in words.split(|c: char| {
        quoted ^= c == '"';
        c == ';' && !quoted
    }) {
        let (key, value) = field.trim().split_once(' ').unwrap_or((field.trim(), ""));
        let key = key.rsplit(':').next().unwrap_or(key).to_ascii_uppercase();
        said.push((key, value.trim().trim_matches('"').to_string()));
    }
    // (a key in full, or its first letters)
    let get = |key: &str, least: usize| {
        let is = |k: &str| k.len() >= least && key.starts_with(k);
        said.iter().find(|(k, _)| is(k)).map(|(_, v)| v.as_str())
    };
    let number = |key: &str, least: usize, else_: Option<f64>| -> Result<f64, String> {
        let v = get(key, least)
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|v| v.is_finite());
        v.or(else_).ok_or_else(|| format!("its {key} is not told"))
    };
    let across = get("XUNIT", 3).unwrap_or("s");
    if !across.is_empty() && !across.eq_ignore_ascii_case("s") {
        return Err(format!("a wave over {across}, not over time"));
    }
    let every = number("XINCR", 3, None)?;
    if every <= 0.0 {
        return Err("its XINCR is no time".into());
    }
    let written = get("XINCR", 3).unwrap_or_default();
    let off = 1e-9 + quanta(&[written])[0] / every;
    let start = number("XZERO", 3, Some(0.0))? - number("PT_OFF", 4, Some(0.0))? * every;
    let (mult, zero, at) = (
        number("YMULT", 3, Some(1.0))?,
        number("YZERO", 3, Some(0.0))?,
        number("YOFF", 3, Some(0.0))?,
    );
    let rest = &b[curve + 5..];
    let begin = rest
        .iter()
        .position(|c| !c.is_ascii_alphabetic() && !c.is_ascii_whitespace());
    let rest = &rest[begin.ok_or("no samples after :CURVE")?..];
    let raw = if let Some(rest) = rest.strip_prefix(b"#") {
        let digits = rest
            .first()
            .filter(|c| c.is_ascii_digit())
            .map_or(0, |c| (c - b'0') as usize);
        let long = rest
            .get(1..1 + digits)
            .and_then(|d| std::str::from_utf8(d).ok()?.parse::<usize>().ok());
        let size = number("BYT_NR", 5, Some(1.0))? as usize;
        if ![1, 2, 4, 8].contains(&size) {
            return Err(format!("samples of {size} bytes"));
        }
        let form = match get("BN_FMT", 4).unwrap_or("RI").to_ascii_uppercase().as_str() {
            "FP" => Form::Float,
            "RP" => Form::Whole,
            _ => Form::Signed,
        };
        let mut from = Bytes {
            b: rest,
            at: 1 + digits,
            big: !get("BYT_OR", 5).is_some_and(|v| v.eq_ignore_ascii_case("LSB")),
        };
        let long = long.unwrap_or(rest.len().saturating_sub(1 + digits));
        from.samples(long / size, size, form)?
    } else {
        let all = String::from_utf8_lossy(rest).into_owned();
        (all.trim().split(','))
            .map(|x| {
                x.trim()
                    .parse::<f64>()
                    .map_err(|_| format!("{:?} is no sample", x.trim()))
            })
            .collect::<Result<_, _>>()?
    };
    let id = get("WFID", 3)
        .unwrap_or_default()
        .split(',')
        .next()
        .unwrap_or_default()
        .trim();
    let of = |v: &str| v.len() > 2 && v[..2].eq_ignore_ascii_case("ch") && v[2..].bytes().all(|c| c.is_ascii_digit());
    let name = match id {
        "" => "CH1".to_string(),
        id if id.is_ascii() && of(id) => id.to_uppercase(),
        id => id.to_string(),
    };
    Ok(vec![vec![Wave {
        name,
        start,
        of: Of::Volts {
            rate_hz: round_rate(1.0 / every, off),
            unit: get("YUNIT", 3).filter(|u| !u.is_empty()).unwrap_or("V").to_string(),
            values: raw.into_iter().map(|v| zero + mult * (v - at)).collect(),
        },
    }]])
}

/// A LeCroy `.trc`: its segments, one after another.
fn trc(b: &[u8]) -> Result<Vec<Vec<Wave>>, String> {
    let b = &b[described(b).ok_or("no WAVEDESC in it")?..];
    if b.len() < DESCRIBED {
        return Err("cut short: its description is not whole".into());
    }
    let mut f = Bytes {
        b,
        at: 0,
        big: b[34..36] != [1, 0],
    };
    let mut long = |at: usize, n: usize| {
        f.at = at;
        f.uint(n)
    };
    let size = if long(32, 2)? == 0 { 1 } else { 2 };
    let blocks: Vec<usize> = (0..6)
        .map(|k| long(36 + 4 * k, 4).map(|x| x as usize))
        .collect::<Result<_, _>>()?;
    let (points, parts) = (long(116, 4)? as usize, (long(144, 4)? as usize).max(1));
    let source = long(344, 2)?;
    f.at = 156;
    let (gain, offset) = (f.float()?, f.float()?);
    f.at = 176;
    let (every, first) = (f.float()?, f.double()?);
    let (unit, across) = (text(&b[196..244]), text(&b[244..292]));
    if !across.is_empty() && !across.eq_ignore_ascii_case("s") {
        return Err(format!("a wave over {across}, not over time"));
    }
    if every.is_nan() || every <= 0.0 || !first.is_finite() {
        return Err("the time between its samples is not told".into());
    }
    // (kept in 24 bits: the roundest rate as near)
    let rate_hz = round_rate(1.0 / every, 2e-7);
    let times: usize = blocks[..3].iter().sum();
    let mut starts = vec![first];
    if parts > 1 && blocks[3] >= 16 * parts {
        f.at = times;
        starts = (0..parts)
            .map(|_| Ok(f.double()? + f.double()?))
            .collect::<Result<_, String>>()?;
    }
    f.at = blocks.iter().sum();
    let each = points / parts;
    if each == 0 {
        return Err(format!("no samples in it: {points} for {parts} segments"));
    }
    let name = if source < 8 {
        format!("CH{}", source + 1)
    } else {
        "CH1".into()
    };
    let mut out = vec![];
    for k in 0..parts {
        let raw = f.samples(each, size, Form::Signed)?;
        out.push(vec![Wave {
            name: name.clone(),
            start: starts.get(k).copied().unwrap_or(first),
            of: Of::Volts {
                rate_hz,
                unit: if unit.is_empty() { "V".into() } else { unit.clone() },
                values: raw.into_iter().map(|v| gain * v - offset).collect(),
            },
        }]);
    }
    Ok(out)
}

/// When the one stretch of a channel of Logic 2's binary export begins and ends, by the file's first `SPAN` bytes.
/// `None`: another file, or one of several stretches.
pub fn span_of(head: &[u8]) -> Option<(f64, f64)> {
    let mut f = Bytes {
        b: head.strip_prefix(SALEAE)?,
        at: 0,
        big: false,
    };
    let (version, analog) = (f.uint(4).ok()?, f.uint(4).ok()?);
    if version > 1 || version == 1 && f.uint(8).ok()? != 1 {
        return None;
    }
    let (start, end) = if analog == 1 {
        let start = f.double().ok()?;
        let rate = if version == 1 {
            f.double().ok()?;
            f.double().ok()?
        } else {
            f.uint(8).ok()? as f64
        };
        let (one_of, n) = (f.uint(8).ok()?.max(1) as f64, f.uint(8).ok()?);
        if rate.is_nan() || rate <= 0.0 {
            return None;
        }
        let hz = round_rate(rate / one_of, 1e-9);
        (start, start + n as f64 * hz.1 as f64 / hz.0 as f64)
    } else {
        f.uint(4).ok()?;
        if version == 1 {
            f.double().ok()?;
        }
        (f.double().ok()?, f.double().ok()?)
    };
    (start.is_finite() && end.is_finite() && end >= start).then_some((start, end))
}
/// The bytes `span_of` needs.
pub const SPAN: u64 = 64;

/// A channel of Logic 2's binary export: its stretches.
fn saleae(b: &[u8]) -> Result<Vec<Vec<Wave>>, String> {
    let mut f = Bytes {
        b,
        at: SALEAE.len(),
        big: false,
    };
    let (version, analog) = (f.uint(4)?, f.uint(4)?);
    if version > 1 || analog > 1 {
        return Err(format!(
            "Logic 2's export of version {version}, kind {analog}: 0 and 1 are read"
        ));
    }
    let n = if version == 1 { f.uint(8)? } else { 1 };
    let mut out = vec![];
    for _ in 0..n {
        out.push(vec![if analog == 1 {
            let start = f.double()?;
            let rate = if version == 1 {
                f.double()?; // (the trigger's time)
                f.double()?
            } else {
                f.uint(8)? as f64
            };
            let (one_of, n) = (f.uint(8)?.max(1) as f64, f.count(8)?);
            if rate.is_nan() || rate <= 0.0 {
                return Err("the time between its samples is not told".into());
            }
            Wave {
                name: "A0".into(),
                start,
                of: Of::Volts {
                    rate_hz: round_rate(rate / one_of, 1e-9),
                    unit: "V".into(),
                    values: f.samples(n, 4, Form::Float)?,
                },
            }
        } else {
            let initial = (f.uint(4)? != 0) as u8;
            let rate = if version == 1 { Some(f.double()?) } else { None };
            let (start, end, n) = (f.double()?, f.double()?, f.count(8)?);
            Wave {
                name: "D0".into(),
                start,
                of: Of::Logic {
                    initial,
                    times: f.samples(n, 8, Form::Float)?,
                    end,
                    rate: rate.filter(|r| *r > 0.0),
                },
            }
        }]);
    }
    Ok(out)
}

/// A Keysight's or a RIGOL's `.bin`: its channels, by segment.
fn boxes(b: &[u8]) -> Result<Vec<Vec<Wave>>, String> {
    let at = boxed(b).ok_or("no channel in it")?;
    let rigol = b.starts_with(b"RG");
    let mut f = Bytes {
        b,
        at: at - 4,
        big: false,
    };
    let n = f.uint(4)?;
    let mut parts: BTreeMap<u64, Vec<Wave>> = BTreeMap::new();
    for k in 0..n {
        let mut h = f;
        let size = h.count(4)?;
        if !HEADER.contains(&size) {
            return Err(format!("a channel's header of {size} bytes"));
        }
        // (an MSO5000's firmware: the converter's counts, their scale nowhere, fewer than it says)
        if rigol && size == 144 {
            return Err("its samples are no voltages (some MSO5000 save them so): save it as a CSV".into());
        }
        let head = f.take(size)?;
        let mut h = Bytes {
            b: head,
            at: 8,
            big: false,
        };
        let (buffers, points) = (h.uint(4)?, h.count(4)?);
        h.at = 32;
        let (every, first) = (h.double()?, h.double()?);
        let (across, unit) = (h.uint(4)?, h.uint(4)?);
        let label = text(&head[112..128]);
        let (tag, segment) = if size >= 140 {
            h.at = 128;
            (h.double()?, h.uint(4)?)
        } else {
            (0.0, 0)
        };
        let (mut values, mut digital) = (vec![], false);
        for _ in 0..buffers {
            let mut d = f;
            let size = d.count(4)?;
            let (kind, each) = (d.uint(2)?, d.uint(2)?);
            let long = d.count(if size >= 16 { 8 } else { 4 })?;
            f.take(size.max(d.at - f.at))?;
            // (1 the samples, 2 and 3 the highest and the lowest of each stretch, 5 and 6 digital channels' bits: a
            // byte a sample, or their number as a float)
            if matches!((kind, each), (1..=3 | 5, 4) | (5 | 6, 1)) && values.is_empty() {
                let form = if each == 4 { Form::Float } else { Form::Whole };
                values = f.samples(long / each as usize, each as usize, form)?;
                f.take(long % each as usize)?;
                digital = kind >= 5;
                if points > 0 {
                    values.truncate(points);
                }
            } else {
                f.take(long)?;
            }
        }
        // (over time; not a spectrum)
        if values.is_empty() || !matches!(across, 0 | 2) {
            continue;
        }
        if every.is_nan() || every <= 0.0 {
            return Err("the time between its samples is not told".into());
        }
        // (a RIGOL's is how long before the trigger it begins)
        let start = tag + if rigol { -first } else { first };
        let rate_hz = round_rate(1.0 / every, 2e-7);
        let part = parts.entry(segment).or_default();
        if digital {
            part.extend(bits(&label, &values, start, rate_hz));
            continue;
        }
        part.push(Wave {
            name: match label.as_str() {
                "" => format!("CH{}", k + 1),
                l if l.bytes().all(|c| c.is_ascii_digit()) => format!("CH{l}"),
                l => l.to_string(),
            },
            start,
            of: Of::Volts {
                rate_hz,
                unit: match unit {
                    4 => "A",
                    5 => "dB",
                    _ => "V",
                }
                .into(),
                values,
            },
        });
    }
    Ok(parts.into_values().filter(|p| !p.is_empty()).collect())
}

/// A Siglent's `.bin` of format 4: its channels' voltages (its maths and its digital channels are left out).
fn siglent(b: &[u8]) -> Result<Vec<Vec<Wave>>, String> {
    let big = b.get(0x265) == Some(&1);
    let f = Bytes { b, at: 0, big: false };
    let at0 = |at: usize| Bytes { at, ..f };
    let word = |at: usize| at0(at).count(4);
    // (a number, its decimal prefix: 8 none, 7 thousandths; then its unit)
    let number = |at: usize| -> Result<f64, String> {
        let prefix = word(at + 8)?.min(16) as i32;
        Ok(at0(at).double()? * 10f64.powi(3 * (prefix - 8)))
    };
    let (begin, points, across) = (word(4)?, word(0x1ec)?, word(0x26c)?);
    let (rate, each) = (number(0x1f0)?, if b.get(0x264) == Some(&0) { 1 } else { 2 });
    if rate.is_nan() || rate <= 0.0 {
        return Err("the time between its samples is not told".into());
    }
    let start = -number(0x19c)? * across as f64 / 2.0;
    let mut f = Bytes { at: begin, big, ..f };
    let mut out = vec![];
    for k in 0..4 {
        if word(8 + 4 * k)? != 1 {
            continue;
        }
        let (scale, zero) = (number(0x18 + 0x28 * k)?, number(0xb8 + 0x28 * k)?);
        let (probe, codes) = (at0(0x244 + 8 * k).double()?, word(0x270 + 4 * k)?);
        if codes == 0 {
            return Err("its counts to a division are not told".into());
        }
        let middle = if each == 2 { 32768.0 } else { 128.0 };
        let raw = f.samples(points, each, Form::Whole)?;
        out.push(Wave {
            name: format!("CH{}", k + 1),
            start,
            of: Of::Volts {
                rate_hz: round_rate(rate, 1e-9),
                // (the power of amperes in its unit)
                unit: if word(0x18 + 0x28 * k + 24)? != 0 { "A" } else { "V" }.into(),
                values: raw
                    .into_iter()
                    .map(|v| ((v - middle) * scale / codes as f64 - zero) * probe)
                    .collect(),
            },
        });
    }
    match out.is_empty() {
        true => Err("no channel's voltages in it (its maths and digital channels are not read)".into()),
        false => Ok(vec![out]),
    }
}

/// Digital channels kept as one number a sample: a line for each bit that is ever high (one line alone, of 0 and 1: by
/// its own name).
fn bits(label: &str, values: &[f64], start: f64, rate_hz: (i64, i64)) -> Vec<Wave> {
    let every = rate_hz.1 as f64 / rate_hz.0 as f64;
    let ever = values.iter().fold(0, |a, &v| a | v as u16);
    let one = |name: String, bit: u32| {
        let level = |v: &f64| (*v as u16 >> bit & 1) as u8;
        let turns = values
            .windows(2)
            .enumerate()
            .filter(|(_, w)| level(&w[0]) != level(&w[1]));
        Wave {
            name,
            start,
            of: Of::Logic {
                initial: level(&values[0]),
                times: turns.map(|(i, _)| start + (i + 1) as f64 * every).collect(),
                end: start + values.len() as f64 * every,
                rate: Some(1.0 / every),
            },
        }
    };
    if ever <= 1 && !matches!(label, "" | "LA") {
        return vec![one(label.to_string(), 0)];
    }
    (0..16)
        .filter(|k| ever >> k & 1 != 0)
        .map(|k| match label {
            "" | "LA" => one(format!("D{k}"), k),
            l => one(format!("{l} D{k}"), k),
        })
        .collect()
}

/// The channels of a file: of each stretch of time it has.
pub fn waves(b: &[u8]) -> Result<Vec<Vec<Wave>>, String> {
    let out = match kind_of(b) {
        Some(Kind::Isf) => isf(b),
        Some(Kind::Trc) => trc(b),
        Some(Kind::Saleae) => saleae(b),
        Some(Kind::Bin) if is_siglent(b) => siglent(b),
        Some(Kind::Bin) => boxes(b),
        _ => Err("no wave of an oscilloscope".into()),
    }?;
    let whole = |w: &Wave| match &w.of {
        Of::Volts { values, .. } => !values.is_empty() && values.iter().all(|v| v.is_finite()),
        Of::Logic { times, end, .. } => {
            times.is_sorted() && times.iter().chain([end]).all(|t| t.is_finite() && *t >= w.start)
        }
    };
    if out.is_empty() || !out.iter().flatten().all(|w| w.start.is_finite() && whole(w)) {
        return Err("no samples in it, or some that are no numbers".into());
    }
    Ok(out)
}

/// The ticks a second that hold the lines' changes: as often as they were looked at; not said, the largest step their
/// times are whole numbers of nanoseconds of; of voltages alone, their samples'.
fn tick_of(all: &[Vec<Wave>]) -> (i64, i64) {
    let mut best: Option<(i64, i64)> = None;
    let (mut ns, mut unsaid) = (0i128, false);
    for (w, first) in all.iter().flat_map(|p| p.iter().map(|w| (w, first_of(p)))) {
        let rate = match &w.of {
            Of::Volts { rate_hz, .. } => Some(*rate_hz),
            Of::Logic { rate: Some(r), .. } => Some(round_rate(*r, 1e-9)),
            Of::Logic { times, end, .. } => {
                unsaid = true;
                let at = |t: &f64| ((t - first) * 1e9).round() as i128;
                ns = times.iter().chain([end, &w.start]).map(at).fold(ns, crate::csv::gcd);
                None
            }
        };
        if let Some(r) = rate {
            let faster = |a: (i64, i64), b: (i64, i64)| a.0 as i128 * b.1 as i128 > b.0 as i128 * a.1 as i128;
            best = Some(best.filter(|b| !faster(r, *b)).unwrap_or(r));
        }
    }
    match best {
        Some(b) if !unsaid => b,
        _ => crate::csv::reduced(1_000_000_000, ns.max(1)),
    }
}

fn first_of(part: &[Wave]) -> f64 {
    part.iter().map(|w| w.start).fold(f64::INFINITY, f64::min)
}

/// The channels as a capture: a part for each stretch.
pub fn capture(all: Vec<Vec<Wave>>, kind: Kind) -> Result<Capture, String> {
    let tick_hz = tick_of(&all);
    let hz = tick_hz.0 as f64 / tick_hz.1 as f64;
    let zero = all.first().map_or(0.0, |p| first_of(p));
    let mut meta = Map::new();
    meta.insert("start_s".into(), json!(zero));
    let n_parts = all.len();
    let parts = (all.into_iter().enumerate())
        .map(|(k, mut waves)| {
            crate::distinct(waves.iter_mut().map(|w| &mut w.name));
            let first = first_of(&waves);
            let at = |t: f64| ((t - first) * hz).round() as i64;
            let ticks = waves
                .iter()
                .map(|w| at(w.start + w.seconds()))
                .max()
                .unwrap_or(0)
                .max(1);
            let (mut lines, mut analog, mut skipped) = (vec![], vec![], vec![]);
            for w in waves {
                match w.of {
                    Of::Volts { rate_hz, unit, values } => {
                        skipped.push(json!({"name": w.name, "encoding": "analog-f32", "analog": true}));
                        analog.push(Analog {
                            name: w.name,
                            encoding: "analog-f32".into(),
                            rate_hz,
                            // (within a sample's place of the first: a thousandth of a tick is near enough)
                            t0_ticks: crate::fraction(((w.start - first) * hz * 1000.0).round() as i64, 1000),
                            width: 32,
                            value_bits: None,
                            zero: None,
                            scale_nv: None,
                            unit,
                            values,
                            acquisition: Map::new(),
                        });
                    }
                    Of::Logic { initial, times, .. } => {
                        // (two changes on one tick: none)
                        let mut edges: Vec<i64> = vec![];
                        for t in times.iter().map(|&t| at(t)) {
                            if edges.last() == Some(&t) {
                                edges.pop();
                            } else {
                                edges.push(t);
                            }
                        }
                        // (a change on the first tick: the level it begins with)
                        let turned = edges.first() == Some(&0);
                        lines.push(Line {
                            name: w.name,
                            initial: initial ^ turned as u8,
                            edges: edges.split_off(turned as usize),
                            step: 1,
                            phase: 0,
                            reduction: None,
                            acquisition: Map::new(),
                        });
                    }
                }
            }
            let ticks = lines
                .iter()
                .filter_map(|l| l.edges.last())
                .fold(ticks, |n, &e| n.max(e.saturating_add(1)));
            Part {
                part: k,
                parts: None,
                ticks,
                tick0: Some(((first - zero) * hz).round() as i64),
                meta: Map::new(),
                lines,
                events: vec![],
                analog,
                skipped,
            }
        })
        .collect();
    crate::sound::sound(Capture {
        kind,
        tick_hz,
        id: None,
        complete: true,
        lost: vec![],
        layout: if n_parts > 1 && matches!(kind, Kind::Trc | Kind::Bin) {
            "segments"
        } else {
            "timeline"
        }
        .into(),
        n_parts,
        meta,
        parts,
    })
}

/// Such a file read.
pub fn read(b: &[u8]) -> Result<Capture, String> {
    capture(waves(b)?, kind_of(b).unwrap_or(Kind::Isf))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn volts(c: &Capture, part: usize) -> Vec<f64> {
        let v = c.parts[part].analog[0].volts().unwrap();
        v.iter().map(|x| (x * 1e6).round() / 1e6).collect()
    }

    #[test]
    fn a_tektronix_s_wave() {
        // keys in full, two bytes a sample, the higher first
        let mut b = b":WFMPRE:NR_PT 3;:WFMPRE:BYT_NR 2;BIT_NR 16;ENCDG BINARY;BN_FMT RI;BYT_OR MSB;\
            WFID \"Ch2, DC coupling; 2.000V/div\";NR_PT 3;PT_FMT Y;XUNIT \"s\";XINCR 20.0000E-9;XZERO -400.0000E-6;\
            PT_OFF 0;YUNIT \"V\";YMULT 5.0E-3;YOFF -100.0E+0;YZERO 0.5E+0;:CURVE #16"
            .to_vec();
        b.extend([0xFF, 0x9C, 0, 0, 0x01, 0x00, b'\n']);
        let c = crate::read_bytes(&b).unwrap();
        assert_eq!((c.kind, c.tick_hz), (Kind::Isf, (50_000_000, 1)));
        let a = &c.parts[0].analog[0];
        assert_eq!(
            (a.name.as_str(), a.rate_hz, a.unit.as_str()),
            ("CH2", (50_000_000, 1), "V")
        );
        assert_eq!(volts(&c, 0), [0.5, 1.0, 2.28]);
        assert_eq!(c.meta["start_s"], json!(-400e-6));
        // keys cut short, one byte with no sign; a rate written to a few digits
        let mut b = b"BYT_N 1;BIT_N 8;ENC BIN;BN_F RP;BYT_O MSB;NR_P 2;PT_F Y;XIN 3.3333E-9;PT_O 1;XZE 0.0;\
            XUN \"s\";YMU 0.01;YZE 0.0;YOF 128;YUN \"V\";WFI \"CH1\";:CURV #12"
            .to_vec();
        b.extend([128, 255]);
        let c = read(&b).unwrap();
        assert_eq!(
            (c.parts[0].analog[0].rate_hz, volts(&c, 0)),
            ((300_000_000, 1), vec![0.0, 1.27])
        );
        // in numbers; a spectrum is no wave over time; one cut short
        let c = read(b":WFMP:XINCR 1.0E-3;YMULT 2;:CURVE 1,-2,3\n").unwrap();
        assert_eq!(volts(&c, 0), [2.0, -4.0, 6.0]);
        let why = read(b":WFMPRE:XUNIT \"Hz\";XINCR 3.0E+6;:CURVE #11a").unwrap_err();
        assert_eq!(why, "a wave over Hz, not over time");
        assert!(
            read(b":WFMPRE:XINCR 1.0E-3;:CURVE #19abc")
                .unwrap_err()
                .starts_with("cut short")
        );
    }

    /// A LeCroy's file: its samples of two bytes, the lower first; a segment for each start.
    fn lecroy(values: &[i16], starts: &[f64], source: u16) -> Vec<u8> {
        let mut d = vec![0u8; DESCRIBED];
        let mut put = |at: usize, b: &[u8]| d[at..at + b.len()].copy_from_slice(b);
        put(0, b"WAVEDESC");
        put(16, b"LECROY_2_3");
        put(32, &1u16.to_le_bytes());
        put(34, &1u16.to_le_bytes());
        put(36, &(DESCRIBED as u32).to_le_bytes());
        put(40, &4u32.to_le_bytes()); // (its texts)
        let times = if starts.len() > 1 { 16 * starts.len() as u32 } else { 0 };
        put(48, &times.to_le_bytes());
        put(60, &(2 * values.len() as u32).to_le_bytes());
        put(116, &(values.len() as u32).to_le_bytes());
        put(144, &(starts.len() as u32).to_le_bytes());
        put(156, &0.001f32.to_le_bytes());
        put(160, &(-1.0f32).to_le_bytes());
        put(176, &1e-8f32.to_le_bytes());
        put(180, &starts[0].to_le_bytes());
        put(196, b"V");
        put(244, b"S");
        put(344, &source.to_le_bytes());
        let mut b = b"#9000000999".to_vec();
        b.extend(d);
        b.extend(b"text");
        for t in starts.iter().filter(|_| starts.len() > 1) {
            b.extend(t.to_le_bytes());
            b.extend(0f64.to_le_bytes());
        }
        b.extend(values.iter().flat_map(|v| v.to_le_bytes()));
        b
    }

    #[test]
    fn a_lecroy_s_wave_and_its_segments() {
        let c = crate::read_bytes(&lecroy(&[0, 500, -500], &[-2e-6], 2)).unwrap();
        let a = &c.parts[0].analog[0];
        assert_eq!(
            (c.kind, a.name.as_str(), a.rate_hz),
            (Kind::Trc, "CH3", (100_000_000, 1))
        );
        assert_eq!(volts(&c, 0), [1.0, 1.5, 0.5]);
        let c = read(&lecroy(&[0, 1, 2, 3], &[0.0, 5e-3], 0)).unwrap();
        assert_eq!(
            (c.layout.as_str(), c.n_parts, c.parts[1].tick0),
            ("segments", 2, Some(500_000))
        );
        assert_eq!(volts(&c, 1), [1.002, 1.003]);
        assert!(
            read(&lecroy(&[0, 1], &[0.0], 0)[..200])
                .unwrap_err()
                .starts_with("cut short")
        );
    }

    /// A Keysight's file (`AG`), or a RIGOL's of longer sizes: a channel for each (label, its segment, samples).
    fn boxed_up(cookie: &[u8; 4], long: bool, of: &[(&str, u32, &[f32])]) -> Vec<u8> {
        let size = |n: usize| match long {
            true => (n as u64).to_le_bytes().to_vec(),
            false => (n as u32).to_le_bytes().to_vec(),
        };
        let mut b = [&cookie[..], &size(0), &(of.len() as u32).to_le_bytes()].concat();
        for (label, segment, values) in of {
            let mut h = vec![0u8; 140];
            let mut put = |at: usize, b: &[u8]| h[at..at + b.len()].copy_from_slice(b);
            for (at, x) in [
                (0, 140),
                (4, 1),
                (8, 1),
                (12, values.len() as u32),
                (48, 2),
                (52, 1),
                (136, *segment),
            ] {
                put(at, &x.to_le_bytes());
            }
            put(32, &1e-6f64.to_le_bytes());
            put(40, &(-2e-6f64).to_le_bytes());
            put(112, label.as_bytes());
            put(128, &(1e-3 * segment.saturating_sub(1) as f64).to_le_bytes());
            b.extend(h);
            b.extend(if long { 16u32 } else { 12 }.to_le_bytes());
            b.extend([1u16, 4].iter().flat_map(|x| x.to_le_bytes()));
            b.extend(size(4 * values.len()));
            b.extend(values.iter().flat_map(|v| v.to_le_bytes()));
        }
        b
    }

    #[test]
    fn a_keysight_s_and_a_rigol_s_channels() {
        let two: [(&str, u32, &[f32]); 2] = [("1", 0, &[0.0, 3.25]), ("CH2", 0, &[1.5, 1.0])];
        for (cookie, long) in [(b"AG10", false), (b"RG01", true)] {
            let c = crate::read_bytes(&boxed_up(cookie, long, &two)).unwrap();
            assert_eq!((c.kind, c.tick_hz, c.n_parts), (Kind::Bin, (1_000_000, 1), 1));
            let names: Vec<_> = c.parts[0].analog.iter().map(|a| a.name.as_str()).collect();
            assert_eq!(names, ["CH1", "CH2"]);
            assert_eq!(
                (volts(&c, 0), c.meta["start_s"].clone()),
                (vec![0.0, 3.25], json!(if long { 2e-6 } else { -2e-6 }))
            );
        }
        // its segments, a channel after the other
        let of: [(&str, u32, &[f32]); 4] = [("1", 1, &[0.0]), ("1", 2, &[1.0]), ("2", 1, &[2.0]), ("2", 2, &[3.0])];
        let b = boxed_up(b"AG10", false, &of);
        let c = read(&b).unwrap();
        assert_eq!(
            (c.layout.as_str(), c.n_parts, c.parts[1].tick0),
            ("segments", 2, Some(1000))
        );
        assert_eq!((volts(&c, 1), c.parts[1].analog.len()), (vec![1.0], 2));
        assert!(read(&b[..b.len() - 1]).unwrap_err().starts_with("cut short"));
        // digital channels: a number a sample, a bit a line; one alone by its name
        let digital = |label: &str, values: &[f32], kind: u8| {
            let mut b = boxed_up(b"AG10", false, &[(label, 0, values)]);
            b[12 + 140 + 4] = kind;
            let lines = read(&b).unwrap().parts.remove(0).lines;
            lines
                .into_iter()
                .map(|l| (l.name, l.initial, l.edges))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            digital("LA", &[4.0, 6.0, 0.0, 2.0], 5),
            [("D1".into(), 0, vec![1, 2, 3]), ("D2".into(), 1, vec![2])]
        );
        assert_eq!(digital("EXT", &[0.0, 1.0, 1.0], 5), [("EXT".to_string(), 0, vec![1])]);
    }

    #[test]
    fn a_siglent_s_channels() {
        let mut b = vec![0u8; 0x1000];
        let mut put = |at: usize, x: &[u8]| b[at..at + x.len()].copy_from_slice(x);
        for (at, x) in [
            (0, 4u32),
            (4, 0x1000),
            (8, 1),
            (0x10, 1),
            (0x1ec, 2),
            (0x264, 1),
            (0x26c, 10),
        ] {
            put(at, &x.to_le_bytes());
        }
        // (100 mV and 2 A a division; the first 200 mV up, through a probe of 10)
        for (k, scale, zero, probe, amperes) in [(0, 100.0f64, -200.0f64, 10.0f64, 0u32), (2, 2000.0, 0.0, 1.0, 1)] {
            for (at, x) in [(0x18, scale), (0xb8, zero)] {
                put(at + 0x28 * k, &x.to_le_bytes());
                put(at + 0x28 * k + 8, &7u32.to_le_bytes());
            }
            put(0x18 + 0x28 * k + 24, &amperes.to_le_bytes());
            put(0x244 + 8 * k, &probe.to_le_bytes());
            put(0x270 + 4 * k, &7680u32.to_le_bytes());
        }
        for (at, x, prefix) in [(0x19c, 1.0f64, 7u32), (0x1f0, 2.0, 10)] {
            put(at, &x.to_le_bytes());
            put(at + 8, &prefix.to_le_bytes());
        }
        b.extend(
            [32768u16, 32768 + 7680, 32768, 32768 - 3840]
                .iter()
                .flat_map(|x| x.to_le_bytes()),
        );
        let c = crate::read_bytes(&b).unwrap();
        assert_eq!(
            (c.kind, c.tick_hz, c.meta["start_s"].clone()),
            (Kind::Bin, (2_000_000, 1), json!(-0.005))
        );
        let of: Vec<_> = c.parts[0]
            .analog
            .iter()
            .map(|a| (a.name.as_str(), a.unit.as_str()))
            .collect();
        assert_eq!(of, [("CH1", "V"), ("CH3", "A")]);
        assert_eq!(volts(&c, 0), [2.0, 3.0]);
        assert_eq!(c.parts[0].analog[1].volts().unwrap(), [0.0, -1.0]);
        assert!(read(&b[..b.len() - 1]).unwrap_err().starts_with("cut short"));
    }

    fn logic(version: u32, initial: u32, begin: f64, end: f64, times: &[f64]) -> Vec<u8> {
        let mut b = [SALEAE, &version.to_le_bytes(), &0u32.to_le_bytes()].concat();
        if version == 1 {
            b.extend(1u64.to_le_bytes());
        }
        b.extend(initial.to_le_bytes());
        if version == 1 {
            b.extend(1e6f64.to_le_bytes());
        }
        b.extend([begin, end].iter().flat_map(|t| t.to_le_bytes()));
        b.extend((times.len() as u64).to_le_bytes());
        b.extend(times.iter().flat_map(|t| t.to_le_bytes()));
        b
    }

    #[test]
    fn what_logic_2_exports() {
        // (no rate is told: the largest step that the times are whole numbers of)
        let c = crate::read_bytes(&logic(0, 1, 0.0, 10e-6, &[2e-6, 4e-6, 7e-6])).unwrap();
        let l = &c.parts[0].lines[0];
        assert_eq!((c.kind, c.tick_hz, l.initial), (Kind::Saleae, (1_000_000, 1), 1));
        assert_eq!((&l.edges[..], c.parts[0].ticks), (&[2, 4, 7][..], 10));
        let c = read(&logic(1, 0, 1.0, 1.0 + 8e-6, &[1.0 + 4e-6])).unwrap();
        assert_eq!((c.tick_hz, &c.parts[0].lines[0].edges[..]), ((1_000_000, 1), &[4][..]));
        let mut b = [SALEAE, &0u32.to_le_bytes(), &1u32.to_le_bytes(), &0f64.to_le_bytes()].concat();
        b.extend([50_000_000u64, 5, 2].iter().flat_map(|x| x.to_le_bytes()));
        b.extend([0.25f32, 3.25].iter().flat_map(|x| x.to_le_bytes()));
        let c = read(&b).unwrap();
        assert_eq!(
            (c.parts[0].analog[0].rate_hz, volts(&c, 0)),
            ((10_000_000, 1), vec![0.25, 3.25])
        );
        assert!(read(&b[..b.len() - 1]).unwrap_err().starts_with("cut short"));
        // when they begin and end, by their first bytes alone
        let head = |b: &[u8]| span_of(&b[..b.len().min(SPAN as usize)]);
        assert_eq!(head(&b), Some((0.0, 2e-7)));
        let long = logic(1, 0, 1.0, 1.5, &[1.25; 9]);
        assert_eq!(head(&long), Some((1.0, 1.5)));
        assert_eq!(head(&logic(0, 1, -0.5, 1.5, &[])), Some((-0.5, 1.5)));
        assert_eq!(head(&logic(0, 1, 2.0, 1.0, &[])), None);
        assert_eq!((head(&long[..30]), head(b"<SALEAE>"), head(b"x")), (None, None, None));
    }

    #[test]
    fn a_file_a_channel_is_one_recording() {
        use crate::joined::{join, together};
        let (clk, dat) = (
            logic(0, 1, 0.0, 9e-6, &[1e-6, 2e-6, 3e-6]),
            logic(0, 0, 0.0, 9e-6, &[1.5e-6]),
        );
        let files: [(&str, &[u8]); 3] = [
            ("x/digital_0.bin", &clk),
            ("x/digital_11.bin", &dat),
            ("y/digital_1.bin", &dat),
        ];
        let got = together(&files);
        assert_eq!((got.len(), &got[0].0, &got[1].1), (2, &vec![0, 1], &None));
        let c = crate::read_bytes(got[0].1.as_ref().unwrap().1.as_bytes()).unwrap();
        let lines: Vec<_> = c.parts[0]
            .lines
            .iter()
            .map(|l| (l.name.as_str(), l.edges.clone()))
            .collect();
        assert_eq!(c.tick_hz, (2_000_000, 1));
        assert_eq!(lines, [("D0", vec![2, 4, 6]), ("D11", vec![3])]);
        // an oscilloscope's: of one time; of another, apart
        let (a, b, late) = (
            lecroy(&[0, 500], &[0.0], 0),
            lecroy(&[7, 8], &[0.0], 1),
            lecroy(&[7, 8], &[1.0], 1),
        );
        let (_, text) = join(&[("C1--Trace--00000.trc", &a), ("C2--Trace--00000.trc", &b)], false).unwrap();
        assert!(text.starts_with("time_s,tick,CH1 (V),CH2 (V)\n"), "{text}");
        assert!(join(&[("C1--Trace--00000.trc", &a), ("C2--Trace--00000.trc", &late)], false).is_err());
        let got = together(&[("C1--Trace--00000.trc", &a), ("C2--Trace--00001.trc", &b)]);
        assert!(got.iter().all(|g| g.1.is_none()));
    }
}
