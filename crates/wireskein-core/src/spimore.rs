//! Converters, a clock and a sound decoder on SPI, each told in words of its own (as `spichips`): the thermocouple's
//! MAX31856, the converters ADS1220 and ADS1256, the clocks DS3234 and DS1306, the VS1053.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::json;

use crate::devices::{spaced, time};
use crate::modules::val;
use crate::spiframes::{Told, answer};

/// Different answers at least, of a converter with nothing else to know it by.
const DIFFERENT: usize = 3;

/// A number of 24 bits, signed.
pub(crate) fn s24(b: &[u8]) -> Option<i32> {
    let b = b.get(..3)?;
    Some(i32::from_be_bytes([b[0], b[1], b[2], 0]) >> 8)
}

/// A thermocouple's converter with registers (MAX31856): the temperature in 19 bits, its cold end's in 14.
pub(crate) fn thermocouple(_: &toml::Table, f: &[Vec<u8>], r: &[Vec<u8>]) -> Option<Told> {
    const NAMES: [&str; 16] = [
        "CR0", "CR1", "MASK", "CJHF", "CJLF", "LTHFTH", "LTHFTL", "LTLFTH", "LTLFTL", "CJTO", "CJTH", "CJTL", "LTCBH",
        "LTCBM", "LTCBL", "SR",
    ];
    const TYPES: [&str; 8] = ["B", "E", "J", "K", "N", "R", "S", "T"];
    const HOT: usize = 12;
    const COLD: usize = 10;
    let mut hot = BTreeSet::new();
    let told = Told::each(f, |i, b| {
        let at = usize::from(b[0] & 0x7F);
        if b.len() < 2 || at >= NAMES.len() || at + b.len() - 1 > NAMES.len() {
            return None;
        }
        if b[0] & 0x80 != 0 {
            // (what it measured is not written)
            if at >= COLD {
                return None;
            }
            let kind = (at == 1).then(|| TYPES.get(usize::from(b[1] & 15))).flatten();
            let kind = kind.map_or(String::new(), |k| format!(" (type {k})"));
            return Some((format!("write {}: {}{kind}", NAMES[at], spaced(&b[1..])), vec![]));
        }
        let a = answer(r, i);
        let of = |reg: usize| (reg >= at).then(|| a.get(1 + reg - at..)).flatten();
        let (mut text, mut values) = (vec![], vec![]);
        if let Some(v) = of(HOT).and_then(s24) {
            if v & 0x1F != 0 {
                return None;
            }
            hot.insert(v);
            let t = f64::from(v) / 4096.0;
            text.push(format!("temperature {t:.2} \u{b0}C"));
            values.push(val("temperature", (t * 100.0).round() / 100.0, "\u{b0}C"));
        }
        if let Some(&[hi, lo, ..]) = of(COLD) {
            if lo & 3 != 0 {
                return None;
            }
            let t = f64::from(i16::from_be_bytes([hi, lo])) / 256.0;
            text.push(format!("cold end {t:.2} \u{b0}C"));
            values.push(val("cold end", (t * 100.0).round() / 100.0, "\u{b0}C"));
        }
        if text.is_empty() {
            text.push(format!("read {}: {}", NAMES[at], spaced(a.get(1..)?)));
        }
        if let Some(&[v, ..]) = of(15)
            && v != 0
        {
            text.push(if v & 1 != 0 {
                "the thermocouple open".into()
            } else {
                format!("fault {v:02x}")
            });
        }
        Some((text.join(", "), values))
    })?;
    (hot.len() >= DIFFERENT).then_some(told)
}

/// A result in parts of its range.
fn part(v: i32) -> (String, Vec<serde_json::Value>) {
    let x = f64::from(v) / f64::from(1 << 23) * 100.0;
    let text = format!("result {v} ({x:.3} % of the range)");
    (text, vec![val("result", (x * 1e4).round() / 1e4, "%")])
}

/// A converter told by commands of a byte (ADS1220, ADS1248's kind of four registers): its registers written and read
/// some at a time, its results of three bytes with nothing asked.
pub(crate) fn adc_registers(_: &toml::Table, f: &[Vec<u8>], r: &[Vec<u8>]) -> Option<Told> {
    let (mut set, mut results): (BTreeMap<u8, u8>, BTreeSet<i32>) = Default::default();
    let mut registers = 0;
    let told = Told::each(f, |i, b| {
        let a = answer(r, i);
        let (at, n) = (b[0] >> 2 & 3, usize::from(b[0] & 3) + 1);
        Some(match (b[0], b.len()) {
            (0x00 | 0xFF, 3) => {
                let v = s24(a)?;
                results.insert(v);
                part(v)
            }
            (0x10, 4) => {
                let v = s24(&a[1..])?;
                results.insert(v);
                part(v)
            }
            (0x06 | 0x07, 1) => ("reset".into(), vec![]),
            (0x08 | 0x09, 1) => ("start".into(), vec![]),
            (0x02 | 0x03, 1) => ("power down".into(), vec![]),
            (0x40..=0x4F, _) if b.len() == n + 1 && usize::from(at) + n <= 4 => {
                registers += n;
                set.extend((0..n).map(|k| (at + k as u8, b[1 + k])));
                (format!("write registers from {at}: {}", spaced(&b[1..])), vec![])
            }
            (0x20..=0x2F, _) if b.len() == n + 1 && usize::from(at) + n <= 4 => {
                let got = a.get(1..)?;
                // (what was written is read back)
                if (0..n).any(|k| set.get(&(at + k as u8)).is_some_and(|x| *x != got[k])) {
                    return None;
                }
                registers += n;
                (format!("read registers from {at}: {}", spaced(got)), vec![])
            }
            _ => return None,
        })
    })?;
    (results.len() >= DIFFERENT && registers >= 4).then_some(told)
}

/// A converter of eight inputs (ADS1255, ADS1256): commands one after another, in one transfer or several.
pub(crate) fn adc_inputs(_: &toml::Table, f: &[Vec<u8>], r: &[Vec<u8>]) -> Option<Told> {
    const NAMES: [&str; 11] = [
        "STATUS", "MUX", "ADCON", "DRATE", "IO", "OFC0", "OFC1", "OFC2", "FSC0", "FSC1", "FSC2",
    ];
    const MUX: usize = 1;
    let input = |v: u8| if v < 8 { format!("AIN{v}") } else { "AINCOM".into() };
    let (mut results, mut chosen): (BTreeSet<i32>, usize) = Default::default();
    let told = Told::each(f, |i, b| {
        let a = answer(r, i);
        let (mut k, mut text, mut values) = (0, vec![], vec![]);
        while k < b.len() {
            let c = b[k];
            let at = usize::from(c & 15);
            k += 1;
            match c {
                0x00 | 0xFF => text.push("wake up".to_string()),
                0xFC => text.push("synchronize".into()),
                0xFD => text.push("stand by".into()),
                0xFE => text.push("reset".into()),
                0xF0..=0xF4 => text.push("calibrate".into()),
                0x03 | 0x0F => text.push(["read on and on", "stop reading"][usize::from(c == 0x0F)].into()),
                0x01 => {
                    let v = s24(a.get(k..)?)?;
                    k += 3;
                    results.insert(v);
                    let (t, x) = part(v);
                    text.push(t);
                    values.extend(x);
                }
                0x10..=0x1A | 0x50..=0x5A => {
                    let n = usize::from(*b.get(k)?) + 1;
                    let d = if c < 0x50 { a } else { b }.get(k + 1..k + 1 + n)?;
                    if at + n > NAMES.len() {
                        return None;
                    }
                    k += 1 + n;
                    if c >= 0x50 && at == MUX && n == 1 {
                        chosen += 1;
                        text.push(format!("measure {} - {}", input(d[0] >> 4), input(d[0] & 15)));
                    } else {
                        let way = if c < 0x50 { "read" } else { "write" };
                        text.push(format!("{way} {}: {}", NAMES[at], spaced(d)));
                    }
                }
                _ => return None,
            }
        }
        Some((text.join(", "), values))
    })?;
    (results.len() >= DIFFERENT && chosen > 0).then_some(told)
}

/// A clock whose time is in its first seven registers (DS3234, DS1305, DS1306): the highest bit set in a writing.
pub(crate) fn clock_spi(_: &toml::Table, f: &[Vec<u8>], r: &[Vec<u8>]) -> Option<Told> {
    const ORDER: [&str; 7] = ["second", "minute", "hour", "weekday", "day", "month", "year"];
    const TIMES: usize = 3;
    let mut n = 0;
    let told = Told::each(f, |i, b| {
        let write = b[0] & 0x80 != 0;
        let at = b[0] & 0x7F;
        let d = if write { b } else { answer(r, i) }.get(1..)?;
        let way = ["read", "write"][usize::from(write)];
        if at == 0 && d.len() >= ORDER.len() {
            let t = time(&d[..ORDER.len()], &ORDER)?;
            n += 1;
            return Some((format!("{way} time: {t}"), vec![]));
        }
        (at < 0x40 && !d.is_empty()).then(|| (format!("{way} register 0x{at:02x}: {}", spaced(d)), vec![]))
    })?;
    // (all zeros are no time: the day of the month is one at least)
    (n >= TIMES).then_some(told)
}

/// A decoder of sound (VS1053, VS1003): its registers of sixteen bits.
pub(crate) fn sound_decoder(_: &toml::Table, f: &[Vec<u8>], r: &[Vec<u8>]) -> Option<Told> {
    const NAMES: [&str; 16] = [
        "MODE",
        "STATUS",
        "BASS",
        "CLOCKF",
        "DECODE_TIME",
        "AUDATA",
        "WRAM",
        "WRAMADDR",
        "HDAT0",
        "HDAT1",
        "AIADDR",
        "VOL",
        "AICTRL0",
        "AICTRL1",
        "AICTRL2",
        "AICTRL3",
    ];
    const MODE: u8 = 0;
    const VOL: u8 = 11;
    /// The mode's bit that every program for it sets: its own way of telling sound from settings.
    const NEW_MODE: u8 = 0x08;
    const TRANSFERS: usize = 4;
    let (mut new_mode, mut seen) = (false, BTreeSet::new());
    let told = Told::each(f, |i, b| {
        let &[c @ (2 | 3), at @ 0..=15, hi, lo] = b else {
            return None;
        };
        seen.insert(at);
        let name = NAMES[usize::from(at)];
        if c == 3 {
            let got = answer(r, i).get(2..4);
            return Some((
                format!(
                    "read {name}{}",
                    got.map_or(String::new(), |g| format!(": {}", spaced(g)))
                ),
                vec![],
            ));
        }
        new_mode |= at == MODE && hi & NEW_MODE != 0;
        let text = match at {
            VOL if hi == lo => format!("volume -{:.1} dB", f64::from(hi) / 2.0),
            VOL => format!("volume -{:.1} dB, -{:.1} dB", f64::from(hi) / 2.0, f64::from(lo) / 2.0),
            MODE if lo & 4 != 0 => format!("reset (MODE: {})", spaced(&[hi, lo])),
            _ => format!("write {name}: {}", spaced(&[hi, lo])),
        };
        Some((text, vec![]))
    })?;
    (new_mode && seen.len() > 1 && f.len() >= TRANSFERS)
        .then_some(told)
        .map(|mut t| {
            t.evidence.insert("registers".into(), json!(seen.len()));
            t
        })
}

/// A synthesizer of radio frequencies (ADF4351, ADF4350, MAX2870): words of 32 bits, the lowest three the register's
/// number; it is set from the fifth down to the first, whose writing makes it change.
pub(crate) fn synthesizer(_: &toml::Table, f: &[Vec<u8>], _: &[Vec<u8>]) -> Option<Told> {
    /// The clock on the common boards.
    const CLOCK_HZ: f64 = 25e6;
    let mut regs = [None::<u32>; 6];
    let mut whole = false;
    let mut before = 0;
    let told = Told::each(f, |_, b| {
        let w = u32::from_be_bytes(b.try_into().ok()?);
        let k = (w & 7) as usize;
        *regs.get_mut(k)? = Some(w);
        whole |= k == 0 && before == 1 && regs.iter().all(Option::is_some);
        before = k;
        let bits = |w: u32, low: u32, n: u32| f64::from(w >> low & ((1 << n) - 1));
        let (0, [_, Some(r1), Some(r2), _, Some(r4), _]) = (k, regs) else {
            return Some((format!("register {k}: 0x{w:08x}"), vec![]));
        };
        let step = CLOCK_HZ * (1.0 + bits(r2, 25, 1)) / (bits(r2, 14, 10).max(1.0) * (1.0 + bits(r2, 24, 1)));
        let n = bits(w, 15, 16) + bits(w, 3, 12) / bits(r1, 3, 12).max(1.0);
        let over = f64::from(1 << (r4 >> 20 & 7).min(6));
        // (what is fed back is divided or not)
        let mhz = n * step / if r4 >> 23 & 1 != 0 { over } else { 1.0 } / 1e6;
        let off = if r4 >> 5 & 1 != 0 { "" } else { ", its output off" };
        let text = format!("{mhz:.4} MHz at a clock of 25 MHz{off}");
        Some((text, vec![val("frequency", (mhz * 1e6).round() / 1e6, "MHz")]))
    })?;
    whole.then_some(told)
}

/// An AVR's flash, EEPROM and fuses as a programmer writes them (ISP: ICSP, an Arduino as ISP): instructions of four
/// bytes, the first one answered by its own second byte. Its RESET selects it, so all of them may be one transfer.
pub(crate) fn avr_programming(_: &toml::Table, f: &[Vec<u8>], r: &[Vec<u8>]) -> Option<Told> {
    const SHOWN: usize = 6;
    let (mut begun, mut other, mut all, mut identity) = (false, 0usize, 0usize, [None::<u8>; 3]);
    let one = |b: &[u8; 4], a: Option<&[u8]>, identity: &mut [Option<u8>; 3]| -> Option<String> {
        let at = usize::from(b[1]) << 8 | usize::from(b[2]);
        let got = a.map(|a| a[3]);
        let is = |v: Option<u8>| v.map_or("?".into(), |v| format!("{v:02x}"));
        Some(match (b[0], b[1]) {
            (0xAC, 0x53) => "start programming".into(),
            (0xAC, 0x80..=0x9F) => "erase the chip".into(),
            (0xAC, 0xA0) => format!("write the low fuse: {:02x}", b[3]),
            (0xAC, 0xA8) => format!("write the high fuse: {:02x}", b[3]),
            (0xAC, 0xA4) => format!("write the extended fuse: {:02x}", b[3]),
            (0xAC, 0xE0..=0xFF) => format!("write the lock bits: {:02x}", b[3]),
            (0x30, _) => {
                if let Some(x) = identity.get_mut(usize::from(b[2] & 3)) {
                    *x = got;
                }
                format!("signature byte {}: {}", b[2] & 3, is(got))
            }
            (0x38, _) => format!("calibration byte {}: {}", b[2], is(got)),
            (0x50, 0) => format!("low fuse: {}", is(got)),
            (0x58, 8) => format!("high fuse: {}", is(got)),
            (0x50, 8) => format!("extended fuse: {}", is(got)),
            (0x58, 0) => format!("lock bits: {}", is(got)),
            (0x20 | 0x28, _) => format!("read flash 0x{:04x}: {}", 2 * at + usize::from(b[0] >> 3 & 1), is(got)),
            (0x40 | 0x48, _) => format!("load 0x{:02x}: {:02x}", 2 * at + usize::from(b[0] >> 3 & 1), b[3]),
            (0x4C, _) => format!("write the page at 0x{:04x}", 2 * at),
            (0x4D, _) => format!("upper address {}", b[2]),
            (0xA0, _) => format!("read EEPROM 0x{at:04x}: {}", is(got)),
            (0xC0, _) => format!("write EEPROM 0x{at:04x}: {:02x}", b[3]),
            (0xC1, _) => format!("load EEPROM 0x{at:04x}: {:02x}", b[3]),
            (0xC2, _) => format!("write the EEPROM's page at 0x{at:04x}"),
            (0xF0, _) => if got.is_some_and(|x| x & 1 != 0) {
                "busy"
            } else {
                "ready?"
            }
            .into(),
            _ => return None,
        })
    };
    let told = Told::each(f, |i, b| {
        let (words, []) = b.as_chunks::<4>() else {
            return None;
        };
        let a = answer(r, i);
        let mut said = vec![];
        for (k, w) in words.iter().enumerate() {
            let a = a.get(4 * k..4 * k + 4);
            begun |= w[..2] == [0xAC, 0x53] && a.is_none_or(|a| a[2] == 0x53);
            all += 1;
            let Some(text) = one(w, a, &mut identity) else {
                other += 1;
                continue;
            };
            said.push(text);
        }
        let more = said.len().saturating_sub(SHOWN);
        said.truncate(SHOWN);
        let more = if more > 0 {
            format!(", and {more} more")
        } else {
            String::new()
        };
        Some((said.join(", ") + &more, vec![]))
    })?;
    if !begun || all < 3 || 20 * other > all {
        return None;
    }
    // (Atmel's own: the first byte of every signature)
    match identity {
        [Some(0x1E), Some(b), Some(c)] => Some(told.identified("identity", json!(format!("0x1e{b:02x}{c:02x}")))),
        _ => Some(told),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Read = fn(&toml::Table, &[Vec<u8>], &[Vec<u8>]) -> Option<Told>;

    fn told(read: Read, t: &[(&[u8], &[u8])]) -> Option<Vec<String>> {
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
        Some(got.said.iter().flatten().map(|x| x.0.clone()).collect())
    }

    #[test]
    fn a_thermocouple() {
        let t: [(&[u8], &[u8]); 6] = [
            (&[0x81, 3], &[]),
            (&[0x0C, 0, 0, 0], &[0, 0x19, 0, 0]),
            (&[0x0C, 0, 0, 0], &[0, 0x19, 0x08, 0]),
            (&[0x0C, 0, 0, 0], &[0, 0xFF, 0xF0, 0]),
            (&[0x0A, 0, 0], &[0, 0x19, 0x40]),
            (&[0x0F, 0], &[0, 1]),
        ];
        assert_eq!(
            told(thermocouple, &t).unwrap(),
            [
                "write CR1: 03 (type K)",
                "temperature 400.00 \u{b0}C",
                "temperature 400.50 \u{b0}C",
                "temperature -1.00 \u{b0}C",
                "cold end 25.25 \u{b0}C",
                "read SR: 01, the thermocouple open"
            ]
        );
        assert!(told(thermocouple, &t[..3]).is_none());
    }

    #[test]
    fn converters_of_24_bits() {
        let t: [(&[u8], &[u8]); 7] = [
            (&[6], &[]),
            (&[0x43, 0x81, 4, 0x10, 0], &[]),
            (&[0x23, 0, 0, 0, 0], &[0, 0x81, 4, 0x10, 0]),
            (&[8], &[]),
            (&[0, 0, 0], &[0x40, 0, 0]),
            (&[0, 0, 0], &[0xC0, 0, 0]),
            (&[0, 0, 0], &[0x20, 0, 0]),
        ];
        let texts = told(adc_registers, &t).unwrap();
        assert_eq!(texts[1], "write registers from 0: 81 04 10 00");
        assert_eq!(
            texts[4..6],
            [
                "result 4194304 (50.000 % of the range)",
                "result -4194304 (-50.000 % of the range)"
            ]
        );
        // one that reads back something else is another
        let mut other = t;
        other[2].1 = &[0, 0x80, 4, 0x10, 0];
        assert!(told(adc_registers, &other).is_none());

        let read = [0x51u8, 0, 0x18, 0xFC, 0, 1, 0, 0, 0];
        let a = |v: u8| [0u8, 0, 0, 0, 0, 0, v, 0, 0];
        let a = [a(0x10), a(0x20), a(0x30)];
        let t: Vec<(&[u8], &[u8])> = a.iter().map(|a| (&read[..], &a[..])).collect();
        assert_eq!(
            told(adc_inputs, &t).unwrap()[1],
            "measure AIN1 - AINCOM, synchronize, wake up, result 2097152 (25.000 % of the range)"
        );
        assert!(told(adc_inputs, &t[..2]).is_none());
    }

    #[test]
    fn a_clock_and_a_sound_decoder() {
        let now = [0, 0x25, 0x14, 0x16, 1, 0x28, 0x12, 0x26];
        let t: [(&[u8], &[u8]); 4] = [(&[0x8E, 0], &[]), (&[0; 8], &now), (&[0; 8], &now), (&[0; 8], &now)];
        let texts = told(clock_spi, &t).unwrap();
        assert_eq!(
            texts[..2],
            ["write register 0x0e: 00", "read time: 2026-12-28 16:14:25"]
        );
        assert!(told(clock_spi, &t[..2]).is_none());

        let t: [(&[u8], &[u8]); 4] = [
            (&[2, 0, 0x08, 0x04], &[]),
            (&[3, 1, 0, 0], &[0, 0, 0, 0x40]),
            (&[2, 3, 0x60, 0], &[]),
            (&[2, 11, 0x20, 0x20], &[]),
        ];
        assert_eq!(
            told(sound_decoder, &t).unwrap(),
            [
                "reset (MODE: 08 04)",
                "read STATUS: 00 40",
                "write CLOCKF: 60 00",
                "volume -16.0 dB"
            ]
        );
        assert!(told(sound_decoder, &t[1..]).is_none());
    }
}
