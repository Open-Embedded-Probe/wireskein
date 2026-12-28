//! More parts on SPI told in words of their own (as `spiframes`, whose readers these are): a clock on three wires
//! (DS1302), a memory whose addresses are not a flash's (25LC256, 23LC1024), converters (ADS1118, MCP4921, AD9833),
//! a magnet's angle (AS5047) and an adjustable resistor (MCP41010).

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use crate::devices::{clock_range, time};
use crate::modules::val;
use crate::spiframes::{Told, answer};

/// Bytes in a sentence, those past the first eight counted.
pub(crate) fn some(b: &[u8]) -> String {
    let more = if b.len() > 8 {
        format!(" ... ({} bytes)", b.len())
    } else {
        String::new()
    };
    crate::devices::spaced(&b[..b.len().min(8)]) + &more
}

/// Whether nothing answers: the other line stays where it is.
pub(crate) fn silent(r: &[Vec<u8>]) -> bool {
    let mut all = r.iter().flatten();
    let first = all.next();
    first.is_none_or(|x| matches!(x, 0 | 0xFF)) && all.all(|x| Some(x) == first)
}

pub(crate) fn word(b: &[u8]) -> Option<u16> {
    match *b {
        [hi, lo] => Some(u16::from_be_bytes([hi, lo])),
        _ => None,
    }
}

/// A clock with memory on three wires (DS1302): what is asked and what is told on one line, the lowest bit first.
pub(crate) fn clock_3wire(_: &toml::Table, f: &[Vec<u8>], _: &[Vec<u8>]) -> Option<Told> {
    const ORDER: [&str; 7] = ["second", "minute", "hour", "day", "month", "weekday", "year"];
    /// Registers of the time seen at least, where they are not told together.
    const REGISTERS: usize = 3;
    /// The time's registers read one after another: the whole time is told where they are this near.
    const NEAR: usize = 8;
    let (mut seen, mut whole) = (BTreeSet::new(), 0);
    let mut last: BTreeMap<usize, (usize, u8)> = BTreeMap::new();
    let told = Told::each(f, |i, b| {
        let b: Vec<u8> = b.iter().map(|x| x.reverse_bits()).collect();
        let (c, d) = b.split_first()?;
        let (ram, at) = (c & 0x40 != 0, usize::from(c >> 1 & 31));
        if c & 0x80 == 0 || d.is_empty() {
            return None;
        }
        let way = ["write", "read"][usize::from(c & 1)];
        if at == 31 {
            if ram {
                return (d.len() <= 31).then(|| (format!("{way} memory: {}", some(d)), vec![]));
            }
            let t = time(d.get(..7)?, &ORDER).filter(|_| d.len() <= 8)?;
            whole += 1;
            return Some((format!("{way} time: {t}"), vec![]));
        }
        let &[v] = d else { return None };
        if ram {
            return Some((format!("{way} memory {at}: {v:02x}"), vec![]));
        }
        let text = match at {
            0..7 => {
                let (bits, least, most) = clock_range(ORDER[at])?;
                let half = at == 2 && v & 0x80 != 0; // (of twelve hours: bit 5 is the afternoon's)
                let x = v & if half { 0x1F } else { bits };
                let n = (x >> 4) * 10 + (x & 15);
                if x & 15 > 9 || !(least..=most).contains(&n) {
                    return None;
                }
                seen.insert(at);
                let mut t = format!("{way} {}: {n}", ORDER[at]);
                if half {
                    t += [" am", " pm"][usize::from(v & 0x20 != 0)];
                }
                if at == 0 && v & 0x80 != 0 {
                    t += " (the clock stopped)";
                }
                last.insert(at, (i, v));
                let near: Vec<u8> = (0..7)
                    .filter_map(|k| last.get(&k).filter(|x| x.0 + NEAR > i).map(|x| x.1))
                    .collect();
                if near.len() == 7
                    && let Some(all) = time(&near, &ORDER)
                {
                    whole += 1;
                    last.clear();
                    t += &format!(" ({all})");
                }
                t
            }
            7 if v & 0x7F == 0 => format!("{way} protection: {}", ["off", "on"][usize::from(v >> 7)]),
            8 => format!("{way} trickle charger: {v:02x}"),
            _ => return None,
        };
        Some((text, vec![]))
    })?;
    (whole > 0 || seen.len() >= REGISTERS).then_some(told)
}

/// How a memory's transfers read with addresses of `of` bytes: the bytes read as they were written, those not, and
/// the transfers that would hold nothing.
#[derive(Default)]
struct Fit {
    again: usize,
    other: usize,
    empty: usize,
}

/// An EEPROM or an FRAM of addresses shorter than a flash's (25LC256, 25LC040), a RAM (23LC1024). They share their
/// commands with a flash: told by the bytes read back, and by a byte written at a time.
pub(crate) fn spi_memory(_: &toml::Table, f: &[Vec<u8>], r: &[Vec<u8>]) -> Option<Told> {
    /// Transfers of nothing with a flash's addresses, at least, where nothing was read back.
    const EMPTY: usize = 2;
    let all: Vec<&[u8]> = f.iter().filter(|b| !b.is_empty()).map(Vec::as_slice).collect();
    // (the shortest take the address's ninth bit in the command)
    let of_one = |c: u8| matches!(c, 0x0A | 0x0B);
    if !(all.iter()).all(|b| (1..=6).contains(&b[0]) || of_one(b[0])) {
        return None;
    }
    let ninth = all.iter().any(|b| of_one(b[0]));
    let moved = |b: &[u8], of: usize| -> Option<(bool, usize)> {
        let write = matches!(b[0], 2 | 0x0A);
        if !write && !matches!(b[0], 3 | 0x0B) || b.len() <= of {
            return None;
        }
        let at = b[1..=of]
            .iter()
            .fold(usize::from(of_one(b[0])), |x, y| x << 8 | usize::from(*y));
        Some((write, at))
    };
    let fit = |of: usize| -> Option<Fit> {
        let mut held: BTreeMap<usize, u8> = BTreeMap::new();
        let mut fit = Fit::default();
        for (i, b) in f.iter().enumerate().filter(|(_, b)| !b.is_empty()) {
            let Some((write, at)) = moved(b, of) else {
                if matches!(b[0], 2 | 3 | 0x0A | 0x0B) {
                    return None;
                }
                continue;
            };
            fit.empty += usize::from(b.len() == of + 1);
            for (k, x) in b.iter().enumerate().skip(of + 1) {
                let at = at + k - of - 1;
                if write {
                    held.insert(at, *x);
                } else if let (Some(was), Some(is)) = (held.get(&at), answer(r, i).get(k)) {
                    fit.again += usize::from(was == is);
                    fit.other += usize::from(was != is);
                }
            }
        }
        Some(fit)
    };
    let fits: Vec<(usize, Fit)> = [3, 2, 1].into_iter().filter_map(|n| Some((n, fit(n)?))).collect();
    let of = |n: usize| fits.iter().find(|x| x.0 == n).map(|x| &x.1);
    // (the most read back as written, a flash's own first where it is as good)
    let best = (fits.iter())
        .filter(|(n, x)| x.again > 8 * x.other && x.empty == 0 && (!ninth || *n == 1))
        .reduce(|a, b| if b.1.other < a.1.other { b } else { a });
    let bytes = match best {
        Some((n, _)) => *n,
        None if ninth => return None,
        None => {
            let (long, short) = (of(3), of(2)?);
            let nothing = long.is_none_or(|x| x.empty >= EMPTY);
            // (one of them is written only after it is asked for)
            let asked = all.iter().any(|b| **b == [6]);
            (nothing && asked && short.empty == 0 && short.again >= short.other).then_some(2)?
        }
    };
    // (a RAM is written without being asked whether it may be; three bytes otherwise are a flash's)
    let writes = all.iter().filter(|b| b[0] == 2).count();
    let ram = writes > 0 && !ninth && all.iter().all(|b| b[0] != 6 && b[0] != 4);
    if bytes == 3 && !(ram && best.is_some()) || all.iter().all(|b| moved(b, bytes).is_none()) {
        return None;
    }
    let mut told = Told::each(f, |i, b| {
        let a = answer(r, i);
        let text = match (b[0], b.len()) {
            (2 | 3 | 0x0A | 0x0B, _) => {
                let (write, at) = moved(b, bytes)?;
                let (way, d) = if write {
                    ("write", &b[bytes + 1..])
                } else {
                    ("read", a.get(bytes + 1..)?)
                };
                format!("{way} 0x{at:0w$x}: {}", some(d), w = 2 * bytes)
            }
            (6, 1) => "enable writing".into(),
            (4, 1) => "disable writing".into(),
            (1, 2) => format!("write {}: {:02x}", if ram { "mode" } else { "status" }, b[1]),
            (5, 2..) if ram => format!("mode: {:02x}", a.get(1)?),
            (5, 2..) => {
                let v = *a.last()?;
                let mut t = vec![];
                t.extend((v & 1 != 0).then_some("busy"));
                t.extend((v & 2 != 0).then_some("writing enabled"));
                t.extend((v & 0x0C != 0).then_some("a part locked"));
                let t = if t.is_empty() {
                    String::new()
                } else {
                    format!(" ({})", t.join(", "))
                };
                format!("status: 0x{v:02x}{t}")
            }
            _ => return None,
        };
        Some((text, vec![]))
    })?;
    told.device = Some(match (ram, bytes) {
        (true, _) => "Serial RAM (23LC1024 and alike)",
        (_, 1) => "EEPROM (25LC040 and alike)",
        _ => "EEPROM / FRAM (25LC256 and alike)",
    });
    told.evidence.insert("address_bytes".into(), json!(bytes));
    if let Some((_, x)) = best {
        told.evidence.insert("read_back".into(), json!(x.again));
    }
    Some(told)
}

/// A converter whose range is set with each result (ADS1118): each transfer sets the next measurement and answers the
/// last one, then what it was told.
pub(crate) fn adc_ranges(_: &toml::Table, f: &[Vec<u8>], r: &[Vec<u8>]) -> Option<Told> {
    const RESULTS: usize = 4;
    const DIFFERENT: usize = 3;
    let mut set: Option<u16> = None;
    let (mut results, mut again) = (BTreeSet::new(), 0);
    let mut measured = 0;
    let told = Told::each(f, |i, b| {
        let a = answer(r, i);
        if !matches!(b.len(), 2 | 4) || a.len() != b.len() {
            return None;
        }
        let v = i16::from_be_bytes([a[0], a[1]]);
        let conf = u16::from_be_bytes([b[0], b[1]]);
        // (what is written counts where bits 2 and 1 say so: as every program sends them, or nothing at all)
        let told = match conf {
            0 | 0xFFFF => None,
            c if c & 6 == 2 => Some(c),
            _ => return None,
        };
        let is = told.or(set);
        if let ([_, _, x, y], Some(c)) = (a, is) {
            // (the start of a measurement and the lowest bit are its own)
            if (u16::from_be_bytes([*x, *y]) ^ c) & 0x7FFE != 0 {
                return None;
            }
            again += 1;
        }
        let (mut text, mut values) = (vec![], vec![]);
        if let Some(c) = set {
            measured += 1;
            results.insert(v);
            if c & 0x10 != 0 {
                let t = f64::from(v >> 2) * 0.03125;
                text.push(format!("temperature {t:.2} \u{b0}C"));
                values.push(val("temperature", t, "\u{b0}C"));
            } else {
                let (input, range) = crate::ads1115::chosen(c);
                let x = f64::from(v) * range / 32768.0;
                text.push(format!("{input}: {x:.4} V"));
                values.push(val(input, (x * 1e5).round() / 1e5, "V"));
            }
        }
        if let Some(c) = told.filter(|c| set.is_none_or(|s| (s ^ c) & 0x7FFE != 0)) {
            let (input, range) = crate::ads1115::chosen(c);
            text.push(if c & 0x10 != 0 {
                "next: temperature".into()
            } else {
                format!("next: {input}, \u{b1}{range:.3} V")
            });
        }
        set = is;
        Some((text.join("; "), values))
    })?;
    if results.len() < DIFFERENT || measured < RESULTS {
        return None;
    }
    Some(if again >= RESULTS {
        told.identified("settings_read_back", json!(again))
    } else {
        told
    })
}

/// A converter to a voltage (MCP4921, MCP4922, MCP4821, MCP4822): which output, its gain, and twelve bits.
pub(crate) fn dac(_: &toml::Table, f: &[Vec<u8>], r: &[Vec<u8>]) -> Option<Told> {
    const TOLD: usize = 8;
    const DIFFERENT: usize = 6;
    if !silent(r) || f.iter().all(|b| b.is_empty() || POT.contains(&b[0])) {
        return None;
    }
    let mut set = [None::<u16>; 2];
    let (mut n, mut values) = (0, BTreeSet::new());
    let told = Told::each(f, |_, b| {
        let w = word(b)?;
        let (out, how, v) = (usize::from(w >> 15), w >> 12 & 7, w & 0xFFF);
        let name = ["A", "B"][out];
        if how & 1 == 0 {
            return (v == 0).then(|| (format!("output {name} off"), vec![]));
        }
        // (its gain and its input's buffer are a program's once and for all)
        if set[out].is_some_and(|s| s != how) {
            return None;
        }
        set[out] = Some(how);
        n += 1;
        values.insert(v);
        let part = f64::from(v) / 40.96;
        let gain = if how & 2 == 0 { ", gain 2" } else { "" };
        let text = format!("output {name}: {v} of 4096, {part:.1} %{gain}");
        Some((
            text,
            vec![val(&format!("output {name}"), (part * 10.0).round() / 10.0, "%")],
        ))
    })?;
    (n >= TOLD && values.len() >= DIFFERENT).then_some(told)
}

/// What an adjustable resistor is told: one set, or both; one switched off, or both.
const POT: [u8; 6] = [0x11, 0x12, 0x13, 0x21, 0x22, 0x23];

/// An adjustable resistor (MCP41010, MCP42010).
pub(crate) fn adjustable(_: &toml::Table, f: &[Vec<u8>], r: &[Vec<u8>]) -> Option<Told> {
    const DIFFERENT: usize = 4;
    let mut values = BTreeSet::new();
    let told = Told::each(f, |_, b| {
        let &[c, v] = b else { return None };
        if !POT.contains(&c) {
            return None;
        }
        let which = ["", "0", "1", "both"][usize::from(c & 3)];
        if c & 0x20 != 0 {
            return Some((format!("resistor {which} off"), vec![]));
        }
        values.insert(v);
        let part = f64::from(v) / 2.56;
        let name = format!("resistor {which}");
        Some((
            format!("{name}: {v} of 256, {part:.1} %"),
            vec![val(&name, (part * 10.0).round() / 10.0, "%")],
        ))
    })?;
    (silent(r) && values.len() >= DIFFERENT).then_some(told)
}

/// A magnet's angle (AS5047, AS5048): words of fourteen bits with a parity, each answered in the transfer after it.
pub(crate) fn angle(_: &toml::Table, f: &[Vec<u8>], r: &[Vec<u8>]) -> Option<Told> {
    const DIFFERENT: usize = 4;
    const ANGLES: usize = 8;
    const ANGLE: u16 = 0x3FFF;
    let (mut asked, mut angles, mut different) = (None::<u16>, 0, BTreeSet::new());
    let told = Told::each(f, |i, b| {
        let (w, a) = (word(b)?, word(answer(r, i))?);
        if !w.count_ones().is_multiple_of(2) || !a.count_ones().is_multiple_of(2) {
            return None;
        }
        let v = a & 0x3FFF;
        let wrong = if a & 0x4000 != 0 { ", an error told" } else { "" };
        let (mut text, mut values) = (String::new(), vec![]);
        match asked {
            Some(ANGLE) => {
                let x = f64::from(v) * 360.0 / 16384.0;
                angles += 1;
                different.insert(v);
                text = format!("angle {x:.2}\u{b0}{wrong}");
                values.push(val("angle", (x * 100.0).round() / 100.0, "\u{b0}"));
            }
            Some(at) if at != 0 => text = format!("register 0x{at:04x}: {v:04x}{wrong}"),
            _ => {}
        }
        let at = w & 0x3FFF;
        let read = w & 0x4000 != 0;
        if text.is_empty() {
            text = match (read, at) {
                (true, ANGLE) => "ask for the angle".into(),
                (true, _) => format!("ask for register 0x{at:04x}"),
                (_, 0) => "nothing asked".into(),
                _ => format!("write 0x{at:04x}"),
            };
        }
        asked = read.then_some(at);
        Some((text, values))
    })?;
    (angles >= ANGLES && different.len() >= DIFFERENT).then(|| told.identified("parity", json!(angles)))
}

/// A wave made to order (AD9833, AD9834): words of sixteen bits, a frequency in two of them.
pub(crate) fn wave_generator(_: &toml::Table, f: &[Vec<u8>], r: &[Vec<u8>]) -> Option<Told> {
    /// The clock on the common boards.
    const CLOCK_HZ: f64 = 25e6;
    const WORDS: usize = 4;
    let (mut both, mut half): (bool, Option<(u16, u16)>) = (false, None);
    let (mut words, mut frequencies, mut held) = (0, 0, false);
    let told = Told::each(f, |_, b| {
        if !b.len().is_multiple_of(2) {
            return None;
        }
        let (mut text, mut values): (Vec<String>, Vec<Value>) = (vec![], vec![]);
        for w in b.as_chunks::<2>().0 {
            let w = u16::from_be_bytes(*w);
            words += 1;
            match w >> 14 {
                0 => {
                    if w & 0x0215 != 0 {
                        return None;
                    }
                    (both, half) = (w & 0x2000 != 0, None);
                    held |= w & 0x100 != 0;
                    let shape = match (w & 0x20 != 0, w & 2 != 0) {
                        (true, _) => "square",
                        (_, true) => "triangle",
                        _ => "sine",
                    };
                    let mut t = format!("{shape}, frequency {}", w >> 11 & 1);
                    t += if w & 0x100 != 0 { ", held in reset" } else { "" };
                    t += if w & 0xC0 != 0 { ", asleep" } else { "" };
                    text.push(t);
                }
                3 => text.push(format!(
                    "phase {}: {:.1}\u{b0}",
                    w >> 13 & 1,
                    f64::from(w & 0xFFF) * 360.0 / 4096.0
                )),
                at => match half.take() {
                    Some((first, low)) if first == at => {
                        let n = f64::from(u32::from(w & 0x3FFF) << 14 | u32::from(low));
                        let hz = n * CLOCK_HZ / f64::from(1 << 28);
                        frequencies += 1;
                        text.push(format!("frequency {}: {hz:.1} Hz at a clock of 25 MHz", at - 1));
                        values.push(val(&format!("frequency {}", at - 1), (hz * 10.0).round() / 10.0, "Hz"));
                    }
                    Some(_) => return None,
                    None if both => {
                        half = Some((at, w & 0x3FFF));
                        if b.len() == 2 {
                            text.push(format!("frequency {}, its low half: {:04x}", at - 1, w & 0x3FFF));
                        }
                    }
                    None => text.push(format!("a half of frequency {}: {:04x}", at - 1, w & 0x3FFF)),
                },
            }
        }
        Some((text.join("; "), values))
    })?;
    (silent(r) && words >= WORDS && frequencies > 0 && (held || frequencies > 1)).then_some(told)
}

#[cfg(test)]
mod tests {
    use super::*;

    type Read = fn(&toml::Table, &[Vec<u8>], &[Vec<u8>]) -> Option<Told>;

    fn told(read: Read, t: &[(&[u8], &[u8])]) -> Option<(Told, Vec<String>)> {
        let f: Vec<Vec<u8>> = t.iter().map(|x| x.0.to_vec()).collect();
        let r: Vec<Vec<u8>> = (t.iter())
            .map(|x| {
                x.1.iter()
                    .copied()
                    .chain(std::iter::repeat(0))
                    .take(x.0.len())
                    .collect()
            })
            .collect();
        let got = read(&toml::Table::new(), &f, &r)?;
        let texts = got.said.iter().flatten().map(|x| x.0.clone()).collect();
        Some((got, texts))
    }

    #[test]
    fn a_clock_on_three_wires() {
        let turned = |b: &[u8]| -> Vec<u8> { b.iter().map(|x| x.reverse_bits()).collect() };
        let sent: Vec<Vec<u8>> = [
            &[0x8Eu8, 0][..],
            &[0x81, 0x08],
            &[0x83, 0x25],
            &[0x85, 0x14],
            &[0x87, 0x28],
            &[0x89, 0x12],
            &[0x8B, 0x01],
            &[0x8D, 0x26],
            &[0xBF, 0x09, 0x25, 0x14, 0x28, 0x12, 0x01, 0x26, 0],
            &[0xC3, 0x5A],
        ]
        .iter()
        .map(|b| turned(b))
        .collect();
        let t: Vec<(&[u8], &[u8])> = sent.iter().map(|b| (&b[..], &[][..])).collect();
        let texts = told(clock_3wire, &t).unwrap().1;
        assert_eq!(texts[0], "write protection: off");
        assert_eq!(texts[1], "read second: 8");
        assert_eq!(texts[7], "read year: 26 (2026-12-28 14:25:08)");
        assert_eq!(texts[8], "read time: 2026-12-28 14:25:09");
        assert_eq!(texts[9], "read memory 1: 5a");
        // (a second of 7A is none; two registers are too few)
        let none = turned(&[0x81, 0x7A]);
        assert!(told(clock_3wire, &[(&none, &[])]).is_none());
        assert!(told(clock_3wire, &t[1..3]).is_none());
    }

    #[test]
    fn a_memory_by_what_is_read_back() {
        let t: [(&[u8], &[u8]); 5] = [
            (&[6], &[]),
            (&[2, 1, 0x20, 0x48, 0x65, 0x6C], &[]),
            (&[5, 0], &[0, 3]),
            (&[5, 0], &[0, 0]),
            (&[3, 1, 0x20, 0, 0, 0], &[0, 0, 0, 0x48, 0x65, 0x6C]),
        ];
        let (m, texts) = told(spi_memory, &t).unwrap();
        assert_eq!(m.device, Some("EEPROM / FRAM (25LC256 and alike)"));
        assert_eq!(
            texts[1..3],
            ["write 0x0120: 48 65 6c", "status: 0x03 (busy, writing enabled)"]
        );
        assert_eq!(texts[4], "read 0x0120: 48 65 6c");
        // a byte at a time, never read back: nothing is left of it with a flash's addresses
        let t: [(&[u8], &[u8]); 3] = [
            (&[6], &[]),
            (&[2, 0, 0x10, 0x41], &[]),
            (&[3, 0, 0x11, 0], &[0, 0, 0, 0xFF]),
        ];
        assert_eq!(told(spi_memory, &t).unwrap().1[1], "write 0x0010: 41");
        // a flash's: three bytes, written once it is allowed; and a RAM's, never asked
        let flash: [(&[u8], &[u8]); 3] = [
            (&[6], &[]),
            (&[2, 1, 2, 3, 0x48, 0x65], &[]),
            (&[3, 1, 2, 3, 0, 0], &[0, 0, 0, 0, 0x48, 0x65]),
        ];
        assert!(told(spi_memory, &flash).is_none());
        let (m, texts) = told(spi_memory, &flash[1..]).unwrap();
        assert_eq!(m.device, Some("Serial RAM (23LC1024 and alike)"));
        assert_eq!(texts, ["write 0x010203: 48 65", "read 0x010203: 48 65"]);
        // the shortest, the ninth bit of the address in its command
        let t: [(&[u8], &[u8]); 3] = [
            (&[6], &[]),
            (&[0x0A, 0x20, 0x48, 0x65], &[]),
            (&[0x0B, 0x20, 0, 0], &[0, 0, 0x48, 0x65]),
        ];
        assert_eq!(told(spi_memory, &t).unwrap().1[2], "read 0x120: 48 65");
    }

    #[test]
    fn converters() {
        let t: Vec<(&[u8], &[u8])> = vec![
            (&[0xC3, 0x8B, 0, 0], &[0, 0, 0xC3, 0x8B]),
            (&[0xD3, 0x8B, 0, 0], &[0x20, 0, 0x53, 0x8B]),
            (&[0xC3, 0x8B, 0, 0], &[0x40, 0, 0x43, 0x8B]),
            (&[0xC3, 0x9B, 0, 0], &[0x21, 0, 0x43, 0x9B]),
            (&[0xC3, 0x8B, 0, 0], &[0x0C, 0x80, 0x43, 0x8B]),
        ];
        let (m, texts) = told(adc_ranges, &t).unwrap();
        assert_eq!(m.level, "identified");
        assert_eq!(
            texts,
            [
                "next: AIN0, \u{b1}4.096 V",
                "AIN0: 1.0240 V; next: AIN1, \u{b1}4.096 V",
                "AIN1: 2.0480 V; next: AIN0, \u{b1}4.096 V",
                "AIN0: 1.0560 V; next: temperature",
                "temperature 25.00 \u{b0}C; next: AIN0, \u{b1}4.096 V"
            ]
        );
        let ramp: Vec<[u8; 2]> = (0..16u16).map(|k| (0x3000 | (k * 256)).to_be_bytes()).collect();
        let t: Vec<(&[u8], &[u8])> = ramp.iter().map(|b| (&b[..], &[][..])).collect();
        assert_eq!(told(dac, &t).unwrap().1[8], "output A: 2048 of 4096, 50.0 %");
        assert!(told(dac, &t[..5]).is_none());
        let t: Vec<(&[u8], &[u8])> = vec![
            (&[0x11, 0], &[]),
            (&[0x11, 64], &[]),
            (&[0x11, 128], &[]),
            (&[0x13, 255], &[]),
        ];
        assert_eq!(
            told(adjustable, &t).unwrap().1[1..3],
            ["resistor 0: 64 of 256, 25.0 %", "resistor 0: 128 of 256, 50.0 %"]
        );
        assert_eq!(told(adjustable, &t).unwrap().1[3], "resistor both: 255 of 256, 99.6 %");
    }

    #[test]
    fn an_angle_and_a_wave() {
        let even = |v: u16| v | ((v.count_ones() as u16 & 1) << 15);
        let answers: Vec<[u8; 2]> = (0..10u16).map(|k| even(4096 + 37 * k).to_be_bytes()).collect();
        let t: Vec<(&[u8], &[u8])> = answers.iter().map(|a| (&[0xFF, 0xFF][..], &a[..])).collect();
        let (m, texts) = told(angle, &t).unwrap();
        assert_eq!((m.level, &texts[2][..]), ("identified", "angle 91.63\u{b0}"));
        let words: [u16; 5] = [0x2100, 0x69F1, 0x4000, 0xC000, 0x2000];
        let words: Vec<[u8; 2]> = words.iter().map(|w| w.to_be_bytes()).collect();
        let t: Vec<(&[u8], &[u8])> = words.iter().map(|b| (&b[..], &[][..])).collect();
        assert_eq!(
            told(wave_generator, &t).unwrap().1,
            [
                "sine, frequency 0, held in reset",
                "frequency 0, its low half: 29f1",
                "frequency 0: 1000.0 Hz at a clock of 25 MHz",
                "phase 0: 0.0\u{b0}",
                "sine, frequency 0"
            ]
        );
        assert!(told(wave_generator, &t[1..]).is_none());
    }
}
