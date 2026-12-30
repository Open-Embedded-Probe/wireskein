//! A meter's reading in a packet of bytes, as `meter.rs`'s definitions describe it: two kinds, both what the chip of
//! a multimeter sends for its own display.
//!
//! `[packet]`, codes at fixed places: a digit in the low four bits of each of `digits`' bytes, what is measured by
//! the first of the `case`s whose `when` holds, and its scale by a range code:
//!
//! ```toml
//! [packet]
//! length = 14
//! end = "\r\n"
//! digits = [1, 2, 3, 4, 5]
//! minus = "7&04"                 # byte 7 has this bit (hexadecimal)
//! over = "7&01"
//! scale_by = 0                   # the byte whose low four bits choose among a case's scales
//! case = [{ when = ["6=3B", "10&08"], line = "Voltage", scales = [1e-4, 1e-3] }]
//! ```
//!
//! `[lcd]`, the display's own segments: each byte's upper four bits count from 1, its lower four are four segments,
//! named bit 3 first. `1a` to `1g` are the first digit's (a on top, then clockwise, g in the middle), `1.` the point
//! after it, `-` the minus; `n u m k M` a prefix, `V A Ohm F Hz °C °F %` the unit; `AC`, `DC` and any other word (but
//! those in `aside`) the mode. `[modes]` says which line a mode and unit are ("DC V", "Ohm", "diode V").
//!
//! ```toml
//! [lcd]
//! rows = ["AC DC auto rs232", "- 1e 1f 1a", "1d 1c 1g 1b"]
//! aside = ["auto", "rs232"]
//! ```

use serde::Deserialize;
use std::collections::BTreeMap;

type Told<T> = std::result::Result<T, String>;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PacketDef {
    length: usize,
    end: String,
    digits: Vec<usize>,
    minus: Option<String>,
    over: Option<String>,
    scale_by: usize,
    pub(crate) case: Vec<Case>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Case {
    when: Vec<String>,
    pub(crate) line: String,
    /// by the range code, from 0; 0.0: a code it does not have
    scales: Vec<f64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LcdDef {
    rows: Vec<String>,
    #[serde(default)]
    aside: Vec<String>,
}

/// "6=3B": byte 6 is that; "10&08": it has all of those bits.
fn holds(cond: &str, p: &[u8]) -> Told<bool> {
    let no = || format!("{cond:?}: BYTE=VALUE or BYTE&BITS, the value in hexadecimal");
    let at = cond.find(['=', '&']).ok_or_else(no)?;
    let byte: usize = cond[..at].parse().map_err(|_| no())?;
    let v = u8::from_str_radix(&cond[at + 1..], 16).map_err(|_| no())?;
    let b = *p.get(byte).ok_or_else(|| format!("{cond:?}: past the packet's end"))?;
    Ok(if cond.as_bytes()[at] == b'=' {
        b == v
    } else {
        b & v == v
    })
}

impl PacketDef {
    pub(crate) fn check(&self) -> Told<()> {
        let zero = vec![0; self.length];
        let conds = self
            .case
            .iter()
            .flat_map(|c| &c.when)
            .chain(&self.minus)
            .chain(&self.over);
        for c in conds {
            holds(c, &zero)?;
        }
        let within = self.digits.iter().chain([&self.scale_by]).all(|d| *d < self.length);
        if !within || self.end.is_empty() || self.end.len() > self.length || self.length > 256 {
            return Err("length: of the whole packet, its end and every byte named in it".into());
        }
        if self.digits.is_empty() || self.case.is_empty() || self.case.iter().any(|c| c.scales.is_empty()) {
            return Err("digits, case and its scales: one or more".into());
        }
        Ok(())
    }

    /// The next packet in `buf`, taken out of it with what was before it.
    pub(crate) fn next(&self, buf: &mut Vec<u8>) -> Option<Vec<u8>> {
        let end = self.end.as_bytes();
        loop {
            let k = buf.windows(end.len()).position(|w| w == end)? + end.len();
            let p: Vec<u8> = buf.drain(..k).collect();
            if p.len() >= self.length {
                return Some(p[p.len() - self.length..].to_vec());
            }
        }
    }

    /// Its line and value (NaN: over range); `Ok(None)`: it measures what the definition has no line for. Err: it is
    /// no packet.
    pub(crate) fn read(&self, p: &[u8]) -> Told<Option<(String, f64)>> {
        let is = |c: &Option<String>| c.as_ref().map_or(Ok(false), |c| holds(c, p));
        let mut n = 0.0;
        for d in &self.digits {
            let v = p[*d] & 0x0F;
            if v > 9 && !is(&self.over)? {
                return Err(format!("byte {d} is no digit"));
            }
            n = n * 10.0 + f64::from(v);
        }
        for c in &self.case {
            let all: Told<Vec<bool>> = c.when.iter().map(|w| holds(w, p)).collect();
            if !all?.into_iter().all(|x| x) {
                continue;
            }
            let k = if c.scales.len() == 1 {
                0
            } else {
                p[self.scale_by] as usize & 0x0F
            };
            let scale = c.scales.get(k).copied().filter(|s| *s != 0.0);
            let scale = scale.ok_or_else(|| format!("{}: no range {k}", c.line))?;
            let v = if is(&self.over)? {
                f64::NAN
            } else if is(&self.minus)? {
                -n * scale
            } else {
                n * scale
            };
            return Ok(Some((c.line.clone(), v)));
        }
        Ok(None)
    }
}

/// What the segments a to g (bit 0 to 6) show.
fn shown(segments: u8) -> Option<char> {
    Some(match segments {
        0x00 => ' ',
        0x3F => '0',
        0x06 => '1',
        0x5B => '2',
        0x4F => '3',
        0x66 => '4',
        0x6D => '5',
        0x7D => '6',
        0x07 | 0x27 => '7',
        0x7F => '8',
        0x6F => '9',
        0x38 => 'L',
        0x40 => '-',
        _ => return None,
    })
}

const PREFIXES: [&str; 5] = ["n", "u", "m", "k", "M"];
const BASES: [&str; 8] = ["V", "A", "Ohm", "F", "Hz", "°C", "°F", "%"];

/// A name that is a digit's segment or point: which digit, and the bit (7: the point).
fn segment(name: &str) -> Option<(usize, u8)> {
    let (digit, s) = name.split_at_checked(1)?;
    let digit: usize = digit.parse().ok().filter(|d| *d > 0)?;
    let bit = "abcdefg.".find(s).filter(|_| s.len() == 1)?;
    Some((digit, bit as u8))
}

impl LcdDef {
    pub(crate) fn check(&self) -> Told<()> {
        if !(2..=15).contains(&self.rows.len()) {
            return Err("rows: one for each byte, 2 to 15".into());
        }
        if let Some(r) = self.rows.iter().find(|r| r.split_whitespace().count() != 4) {
            return Err(format!("{r:?}: four names, of bits 3 to 0 (_: none)"));
        }
        match self.digits() {
            0 => Err("rows: no digit's segments (1a to 1g)".into()),
            _ => Ok(()),
        }
    }

    fn names(&self) -> impl Iterator<Item = &str> {
        self.rows.iter().flat_map(|r| r.split_whitespace())
    }

    fn digits(&self) -> usize {
        self.names().filter_map(segment).map(|s| s.0).max().unwrap_or(0)
    }

    /// The next whole packet in `buf`: bytes counted from 1 one after the other.
    pub(crate) fn next(&self, buf: &mut Vec<u8>) -> Option<Vec<u8>> {
        let n = self.rows.len();
        while buf.len() >= n {
            let wrong = (0..n).find(|k| usize::from(buf[*k] >> 4) != k + 1);
            match wrong {
                None => return Some(buf.drain(..n).collect()),
                Some(k) => drop(buf.drain(..k.max(1))),
            }
        }
        None
    }

    /// What it shows: its number as a text, its unit with a prefix, its mode's words. Err: segments that are no
    /// character.
    fn shows(&self, p: &[u8]) -> Told<(String, String, Vec<&str>)> {
        let mut digits = vec![0u8; self.digits()];
        let (mut minus, mut prefix, mut base, mut words) = (false, "", "", vec![]);
        for (k, name) in self.names().enumerate() {
            if p[k / 4] >> (3 - k % 4) & 1 == 0 || name == "_" {
                continue;
            }
            if let Some((d, bit)) = segment(name) {
                digits[d - 1] |= 1 << bit;
            } else if name == "-" {
                minus = true;
            } else if PREFIXES.contains(&name) {
                prefix = name;
            } else if BASES.contains(&name) {
                base = name;
            } else if !self.aside.iter().any(|a| a == name) {
                words.push(name);
            }
        }
        let mut text = String::from(if minus { "-" } else { "" });
        for (k, d) in digits.iter().enumerate() {
            text.push(shown(d & 0x7F).ok_or_else(|| format!("digit {} shows no character ({:02x})", k + 1, d & 0x7F))?);
            if d & 0x80 != 0 {
                text.push('.');
            }
        }
        Ok((text, format!("{prefix}{base}"), words))
    }

    /// As `PacketDef::read`.
    pub(crate) fn read(&self, p: &[u8], modes: &BTreeMap<String, String>) -> Told<Option<(String, f64)>> {
        let (text, unit, words) = self.shows(p)?;
        let value = crate::meter::number(&text).ok_or_else(|| format!("it shows {text:?}"))?;
        let Some((times, base)) = crate::meter::unit(&unit) else {
            return Ok(None);
        };
        // ("diode V", "beep Ohm": the word the definition has, or the unit alone)
        let line = words.iter().find_map(|w| modes.get(&format!("{w} {base}")));
        Ok(line.or_else(|| modes.get(base)).map(|l| (l.clone(), value * times)))
    }
}

#[cfg(test)]
mod tests {
    use crate::meter::{Reader, Said, definition};

    fn read(name: &str, bytes: &[u8]) -> Vec<Said> {
        Reader::new(definition(name).unwrap()).unwrap().take(bytes).unwrap()
    }

    fn one(name: &str, bytes: &[u8]) -> (String, f64) {
        match read(name, bytes).as_slice() {
            [Said::Value(l, v)] => (l.clone(), *v),
            other => panic!("{other:?}"),
        }
    }

    #[track_caller]
    fn is(got: (String, f64), line: &str, v: f64) {
        assert_eq!(got.0, line);
        assert!(
            (got.1 - v).abs() <= v.abs() * 1e-9 || got.1.is_nan() && v.is_nan(),
            "{got:?}"
        );
    }

    #[test]
    fn the_segments_of_a_display() {
        // (the example its description gives: DC 0.000 V)
        let zero = [
            0x17, 0x27, 0x3D, 0x4F, 0x5D, 0x67, 0x7D, 0x87, 0x9D, 0xA0, 0xB0, 0xC0, 0xD4, 0xE0,
        ];
        is(one("fs9721", &zero), "Voltage", 0.0);
        // -12.34 mV, begun part way through another packet
        let mut b = vec![0x9D, 0xA0, 0xB0, 0xC0, 0xD4, 0xE0];
        b.extend([
            0x15, 0x28, 0x35, 0x45, 0x5B, 0x69, 0x7F, 0x82, 0x97, 0xA0, 0xB8, 0xC0, 0xD4, 0xE0,
        ]);
        is(one("fs9721", &b), "Voltage", -0.01234);
        // over range: the display's L
        let over = [
            0x13, 0x20, 0x30, 0x47, 0x5D, 0x66, 0x78, 0x80, 0x90, 0xA0, 0xB2, 0xC4, 0xD0, 0xE0,
        ];
        is(one("fs9721", &over), "Resistance", f64::NAN);
        // the other chip's order of the same: AC 230.1 V
        let ac = [
            0x15, 0x2A, 0x3D, 0x48, 0x5F, 0x6E, 0x7B, 0x81, 0x9A, 0xA0, 0xB0, 0xC0, 0xD2, 0xE0, 0xF0,
        ];
        is(one("dtm0660", &ac), "Voltage_AC", 230.1);
    }

    #[test]
    fn codes_at_their_places() {
        // 12.345 V DC: range 1 (22.000 V), its function 3B, then status and options; seven bits, odd parity
        let of = |f: &[u8]| -> Vec<u8> {
            let odd = |b: &u8| b | ((b.count_ones() as u8 & 1) ^ 1) << 7;
            f.iter().map(odd).collect()
        };
        let mut p = b"112345\x3b00\x30\x3a\x30\r\n".to_vec();
        is(one("ut61e", &of(&p)), "Voltage", 12.345);
        p[7] = 0x34;
        is(one("ut61e", &of(&p)), "Voltage", -12.345);
        p[7] = 0x31;
        is(one("ut61e", &of(&p)), "Voltage", f64::NAN);
        p[7] = 0x30;
        p[10] = 0x36;
        is(one("ut61e", &of(&p)), "Voltage_AC", 12.345);
        // 1.2345 MOhm; a function it has no line for
        p[0] = b'4';
        p[6] = 0x33;
        is(one("ut61e", &of(&p)), "Resistance", 1.2345e6);
        p[6] = 0x3E;
        assert_eq!(read("ut61e", &of(&p)), vec![]);
        // one that lost a byte: not read, the next one is
        p[6] = 0x33;
        let mut two = of(&p)[1..].to_vec();
        two.extend(of(&p));
        is(one("ut61e", &two), "Resistance", 1.2345e6);
    }
}
