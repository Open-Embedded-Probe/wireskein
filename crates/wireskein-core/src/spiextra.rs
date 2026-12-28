//! Still more parts on SPI told in words of their own (as `spiframes`, whose readers these are): adjustable resistors
//! with registers (MCP4131), a sine's generator (AD9850), a driver of LEDs (TLC59711), characters over a video picture
//! (MAX7456), an ultra-wideband radio (DW1000), a CAN FD controller (MCP2518FD), converters with a check in each answer
//! (ADS131M04) and for the body's signals (ADS1299), and a battery's monitor (LTC6811).

use std::collections::{BTreeMap, BTreeSet};

use serde_json::json;

use crate::devices::spaced;
use crate::modules::val;
use crate::spichips::{silent, some, word};
use crate::spiframes::{Told, answer};
use crate::spimore::s24;

fn round(v: f64, digits: i32) -> f64 {
    let k = 10f64.powi(digits);
    (v * k).round() / k
}

/// Adjustable resistors with registers (MCP4131, MCP4151, MCP4231, MCP4251 and those that keep their setting): four bits
/// of a register, two of a command, ten of a value; a byte alone moves it by one. The part answers with ones, but the
/// seventh bit of the first byte is a zero where the command is no command.
pub(crate) fn adjustable_registers(_: &toml::Table, f: &[Vec<u8>], r: &[Vec<u8>]) -> Option<Told> {
    const NAMES: [&str; 6] = [
        "resistor 0",
        "resistor 1",
        "kept resistor 0",
        "kept resistor 1",
        "switches",
        "status",
    ];
    const DIFFERENT: usize = 8;
    /// The first byte's bits before the value's highest, all answered as ones.
    const ANSWERED: u8 = 0xFE;
    let quiet = silent(r);
    let mut values = BTreeSet::new();
    let (mut answered, mut moved, mut all) = (0, false, 0);
    let mut last = [None::<u16>; 2];
    let told = Told::each(f, |i, b| {
        let (at, command) = (usize::from(b[0] >> 4), b[0] >> 2 & 3);
        let name = *NAMES.get(at)?;
        let a = answer(r, i);
        all += 1;
        answered += usize::from(a.first().is_some_and(|x| x & ANSWERED == ANSWERED));
        let text = match (command, b) {
            (1, _) if at < 2 && b.iter().all(|x| *x == b[0]) => format!("{name}: up by {}", b.len()),
            (2, _) if at < 2 && b.iter().all(|x| *x == b[0]) => format!("{name}: down by {}", b.len()),
            (0 | 3, &[hi, lo]) => {
                let v = u16::from(hi & 1) << 8 | u16::from(lo);
                if hi & 2 != 0 || v > 256 && at < 4 {
                    return None;
                }
                if command == 3 {
                    let got = (!quiet).then(|| word(a)).flatten().map(|w| w & 0x1FF);
                    let got = got.map_or(String::new(), |v| format!(": {v}"));
                    return Some((format!("read {name}{got}"), vec![]));
                }
                if at == 5 {
                    return None;
                }
                if at >= 4 {
                    return Some((format!("{name}: {:09b}", v), vec![]));
                }
                values.insert(v);
                last[at & 1] = Some(v);
                return Some((format!("{name}: {v}"), vec![val(name, v, "")]));
            }
            _ => return None,
        };
        moved = true;
        Some((text, vec![]))
    })?;
    if !quiet {
        return (all >= 2 && answered == all).then(|| told.identified("answers", json!(answered)));
    }
    // (one resistor set and set again is any two bytes, the first a zero)
    (values.len() >= DIFFERENT && (moved || last.iter().all(Option::is_some))).then_some(told)
}

/// A sine's generator (AD9850, AD9851): 32 bits of a frequency and eight of a phase, the lowest bit first. Nothing else
/// tells it than that each frequency is a round one at the clock of its boards.
pub(crate) fn sine_generator(_: &toml::Table, f: &[Vec<u8>], r: &[Vec<u8>]) -> Option<Told> {
    /// The clocks of the common boards: an AD9850's, an AD9851's (30 MHz, six times).
    const CLOCKS: [(f64, &str, &str); 2] = [(125e6, "125 MHz", "AD9850"), (180e6, "180 MHz", "AD9851")];
    const DIFFERENT: usize = 3;
    const ROUND: f64 = 0.9;
    /// The highest that it makes, of its clock.
    const HIGHEST: f64 = 0.45;
    const DOWN: u8 = 4;
    if !silent(r) {
        return None;
    }
    let words: Vec<(u32, u8)> = (f.iter().filter(|b| !b.is_empty()))
        .map(|b| {
            let b: [u8; 5] = b.as_slice().try_into().ok()?;
            let b = b.map(u8::reverse_bits);
            Some((u32::from_le_bytes([b[0], b[1], b[2], b[3]]), b[4]))
        })
        .collect::<Option<_>>()?;
    let hz = |w: u32, clock: f64| f64::from(w) * clock / 4_294_967_296.0;
    // (a step of the part is some hundredths of a hertz: a whole number of hertz is within one of them)
    let whole = |w: u32, clock: f64| {
        let x = hz(w, clock);
        let step = clock / 4_294_967_296.0;
        x >= 1.0 && x < HIGHEST * clock && (x - x.round()).abs() <= step
    };
    let set: BTreeSet<u32> = words.iter().map(|w| w.0).filter(|w| *w != 0).collect();
    if set.len() < DIFFERENT || words.iter().any(|w| w.1 & 3 == 2 || w.1 & 3 == 3) {
        return None;
    }
    let fits = |c: f64| set.iter().filter(|w| whole(**w, c)).count();
    // (1000 Hz at the one is 1440 Hz at the other, whole too: the rounder numbers are meant)
    let zeros = |c: f64| -> u32 {
        let of = |w: &u32| {
            let x = hz(*w, c).round() as u64;
            (1..9).take_while(|k| x.is_multiple_of(10u64.pow(*k))).count() as u32
        };
        set.iter().map(of).sum()
    };
    let (n, _, &(clock, said, device)) = (CLOCKS.iter().rev())
        .map(|c| (fits(c.0), zeros(c.0), c))
        .max_by_key(|x| (x.0, x.1))?;
    if (n as f64) < ROUND * set.len() as f64 {
        return None;
    }
    let mut at = words.iter();
    let mut told = Told::each(f, |_, _| {
        let &(w, how) = at.next()?;
        if how & DOWN != 0 {
            return Some(("power down".into(), vec![]));
        }
        let x = round(hz(w, clock), 1);
        let phase = match how >> 3 {
            0 => String::new(),
            p => format!(", phase {:.2}\u{b0}", f64::from(p) * 11.25),
        };
        Some((
            format!("{x} Hz at a clock of {said}{phase}"),
            vec![val("frequency", x, "Hz")],
        ))
    })?;
    told.device = Some(device);
    told.evidence.insert("frequencies".into(), json!(set.len()));
    Some(told)
}

/// A driver of twelve LEDs of 16 bits (TLC59711), one or a chain: for each six bits that say so, five switches, three
/// brightnesses of seven bits and the LEDs, the last first.
pub(crate) fn led_driver(_: &toml::Table, f: &[Vec<u8>], r: &[Vec<u8>]) -> Option<Told> {
    const CHIP: usize = 28;
    const WRITE: u8 = 0x25;
    /// Chips told at least: six bits that fit are little.
    const TOLD: usize = 3;
    let mut chips = 0;
    let told = Told::each(f, |_, b| {
        let (all, rest) = b.as_chunks::<CHIP>();
        if !rest.is_empty() || all.is_empty() || all.iter().any(|c| c[0] >> 2 != WRITE) {
            return None;
        }
        chips += all.len();
        // (the chip nearest is the one told last)
        let one = |(k, c): (usize, &[u8; CHIP])| {
            let head = u32::from_be_bytes([c[0], c[1], c[2], c[3]]);
            let dark = head >> 21 & 1 != 0;
            let leds: Vec<String> = (c[4..].as_chunks::<2>().0.iter().rev())
                .map(|x| u16::from_be_bytes(*x).to_string())
                .collect();
            let name = if all.len() > 1 {
                format!("chip {}: ", k + 1)
            } else {
                String::new()
            };
            format!("{name}{}{}", if dark { "dark, " } else { "" }, leds.join(" "))
        };
        Some((
            all.iter().rev().enumerate().map(one).collect::<Vec<_>>().join("; "),
            vec![],
        ))
    })?;
    (chips >= TOLD && silent(r)).then_some(told)
}

/// Characters over a video picture (MAX7456, AT7456E): registers of a byte each; a character is put at a place by its
/// number.
pub(crate) fn video_text(_: &toml::Table, f: &[Vec<u8>], r: &[Vec<u8>]) -> Option<Told> {
    const NAMES: [&str; 12] = [
        "VM0", "VM1", "HOS", "VOS", "DMM", "DMAH", "DMAL", "DMDI", "CMM", "CMAH", "CMAL", "CMDI",
    ];
    const READ: [(u8, &str); 5] = [
        (0xA0, "STAT"),
        (0xB0, "DMDO"),
        (0xC0, "CMDO"),
        (0xEC, "OSDBL"),
        (0xA2, "STAT"),
    ];
    const COLUMNS: usize = 30;
    const PLACES: usize = 480;
    const PUT: usize = 8;
    /// A byte that ends characters put one after another.
    const END: u8 = 0xFF;
    let (mut place, mut run, mut put, mut set) = (0usize, false, 0usize, BTreeSet::new());
    let told = Told::each(f, |i, b| {
        let spot = |p: usize| format!("row {}, column {}", p / COLUMNS + 1, p % COLUMNS + 1);
        // (one after another: a byte alone is a character)
        if let (true, &[c]) = (run, b) {
            if c == END {
                run = false;
                return Some(("end of the characters".into(), vec![]));
            }
            let text = format!("character 0x{c:02x} at {}", spot(place));
            place = (place + 1) % PLACES;
            put += 1;
            return Some((text, vec![]));
        }
        let mut said = vec![];
        let (pairs, []) = b.as_chunks::<2>() else { return None };
        for &[at, v] in pairs {
            let k = usize::from(at);
            said.push(match at {
                0..=11 => {
                    set.insert(at);
                    match at {
                        4 => {
                            run = v & 1 != 0;
                            match v {
                                _ if v & 4 != 0 => "clear the picture".into(),
                                _ if run => "characters one after another".into(),
                                _ => format!("write DMM: {v:02x}"),
                            }
                        }
                        5 => {
                            place = place & 0xFF | usize::from(v & 1) << 8;
                            format!("write DMAH: {v:02x}")
                        }
                        6 => {
                            place = place & 0x100 | usize::from(v);
                            if place >= PLACES {
                                return None;
                            }
                            spot(place)
                        }
                        7 => {
                            put += 1;
                            format!("character 0x{v:02x} at {}", spot(place))
                        }
                        _ => format!("write {}: {v:02x}", NAMES[k]),
                    }
                }
                0x10..=0x1F => format!("brightness of row {}: {v:02x}", at - 0x0F),
                0x6C => format!("write OSDBL: {v:02x}"),
                0x80..=0x8B => {
                    let got = answer(r, i).get(1).map_or(String::new(), |x| format!(": {x:02x}"));
                    format!("read {}{got}", NAMES[k - 0x80])
                }
                _ => {
                    let name = READ.iter().find(|x| x.0 == at)?.1;
                    let got = answer(r, i).get(1).map_or(String::new(), |x| format!(": {x:02x}"));
                    format!("read {name}{got}")
                }
            });
        }
        Some((said.join(", "), vec![]))
    })?;
    // (where a character goes, and which: both, many times)
    (put >= PUT && [5, 6].iter().all(|x| set.contains(x))).then_some(told)
}

/// An ultra-wideband radio (DW1000): a file's number (six bits), whether it is written, and perhaps where in it. The
/// first file is what the part is.
pub(crate) fn uwb(_: &toml::Table, f: &[Vec<u8>], r: &[Vec<u8>]) -> Option<Told> {
    const IDENTITY: [u8; 4] = [0x30, 0x01, 0xCA, 0xDE];
    const NAMES: [(u8, &str); 36] = [
        (0x00, "DEV_ID"),
        (0x01, "EUI"),
        (0x03, "PANADR"),
        (0x04, "SYS_CFG"),
        (0x06, "SYS_TIME"),
        (0x08, "TX_FCTRL"),
        (0x09, "TX_BUFFER"),
        (0x0A, "DX_TIME"),
        (0x0C, "RX_FWTO"),
        (0x0D, "SYS_CTRL"),
        (0x0E, "SYS_MASK"),
        (0x0F, "SYS_STATUS"),
        (0x10, "RX_FINFO"),
        (0x11, "RX_BUFFER"),
        (0x12, "RX_FQUAL"),
        (0x13, "RX_TTCKI"),
        (0x14, "RX_TTCKO"),
        (0x15, "RX_TIME"),
        (0x17, "TX_TIME"),
        (0x18, "TX_ANTD"),
        (0x19, "SYS_STATE"),
        (0x1A, "ACK_RESP_T"),
        (0x1D, "RX_SNIFF"),
        (0x1E, "TX_POWER"),
        (0x1F, "CHAN_CTRL"),
        (0x21, "USR_SFD"),
        (0x23, "AGC_CTRL"),
        (0x24, "EXT_SYNC"),
        (0x25, "ACC_MEM"),
        (0x26, "GPIO_CTRL"),
        (0x27, "DRX_CONF"),
        (0x28, "RF_CONF"),
        (0x2A, "TX_CAL"),
        (0x2B, "FS_CTRL"),
        (0x2C, "AON"),
        (0x2D, "OTP_IF"),
    ];
    const LATER: [(u8, &str); 3] = [(0x2E, "LDE_CTRL"), (0x2F, "DIG_DIAG"), (0x36, "PMSC")];
    let mut known = 0;
    let told = Told::each(f, |i, b| {
        let (at, sub) = (b[0] & 0x3F, b[0] & 0x40 != 0);
        let name = NAMES.iter().chain(&LATER).find(|x| x.0 == at)?.1;
        let (head, place) = match *b {
            _ if !sub => (1, 0),
            [_, lo, hi, ..] if lo & 0x80 != 0 => (3, usize::from(lo & 0x7F) | usize::from(hi) << 7),
            [_, lo, ..] => (2, usize::from(lo)),
            _ => return None,
        };
        let place = if sub {
            format!(" at 0x{place:02x}")
        } else {
            String::new()
        };
        if b[0] & 0x80 != 0 {
            return Some((format!("write {name}{place}: {}", some(b.get(head..)?)), vec![]));
        }
        let got = answer(r, i).get(head..).unwrap_or(&[]);
        if at == 0 && !sub && got.len() >= 4 {
            if got[..4] != IDENTITY {
                return None;
            }
            known += 1;
        }
        Some((format!("read {name}{place}: {}", some(got)), vec![]))
    })?;
    (known > 0).then(|| told.identified("identity_hits", json!(known)))
}

/// A CAN FD controller (MCP2518FD, MCP2517FD): four bits of a command, twelve of an address; registers of 32 bits, the
/// lowest byte first, and 2 KB of memory.
pub(crate) fn can_fd(_: &toml::Table, f: &[Vec<u8>], r: &[Vec<u8>]) -> Option<Told> {
    const NAMES: [(u16, &str); 27] = [
        (0x000, "C1CON"),
        (0x004, "C1NBTCFG"),
        (0x008, "C1DBTCFG"),
        (0x00C, "C1TDC"),
        (0x010, "C1TBC"),
        (0x014, "C1TSCON"),
        (0x018, "C1VEC"),
        (0x01C, "C1INT"),
        (0x020, "C1RXIF"),
        (0x024, "C1TXIF"),
        (0x028, "C1RXOVIF"),
        (0x02C, "C1TXATIF"),
        (0x030, "C1TXREQ"),
        (0x034, "C1TREC"),
        (0x038, "C1BDIAG0"),
        (0x03C, "C1BDIAG1"),
        (0x040, "C1TEFCON"),
        (0x044, "C1TEFSTA"),
        (0x048, "C1TEFUA"),
        (0x050, "C1TXQCON"),
        (0x054, "C1TXQSTA"),
        (0x058, "C1TXQUA"),
        (0xE00, "OSC"),
        (0xE04, "IOCON"),
        (0xE08, "CRC"),
        (0xE0C, "ECCCON"),
        (0xE10, "ECCSTAT"),
    ];
    const DEVID: u16 = 0xE14;
    const OSC: u16 = 0xE00;
    const TRANSFERS: usize = 6;
    const REGISTERS: usize = 4;
    let name = |a: u16| -> Option<String> {
        let (at, byte) = (a & !3, a & 3);
        let within = if byte == 0 { String::new() } else { format!("+{byte}") };
        let base = match at {
            0x05C..=0x1CF => {
                let k = (at - 0x05C) / 4;
                format!("C1FIFO{}{}", ["CON", "STA", "UA"][usize::from(k % 3)], k / 3 + 1)
            }
            0x1D0..=0x1EF => format!("C1FLTCON{}", at - 0x1D0 + byte),
            0x1F0..=0x2EF => {
                let k = (at - 0x1F0) / 4;
                format!("C1{}{}", if k & 1 == 0 { "FLTOBJ" } else { "MASK" }, k / 2)
            }
            0x400..=0xBFF => return Some(format!("memory 0x{a:03x}")),
            DEVID => "DEVID".into(),
            _ => NAMES.iter().find(|x| x.0 == at)?.1.into(),
        };
        Some(if (0x1D0..=0x1EF).contains(&at) {
            base
        } else {
            base + &within
        })
    };
    let (mut seen, mut clock) = (BTreeSet::new(), false);
    let mut n = 0;
    let told = Told::each(f, |i, b| {
        let head = u16::from_be_bytes([b[0], *b.get(1)?]);
        let (command, at) = (head >> 12, head & 0xFFF);
        if head == 0 {
            return (b.len() == 2).then(|| ("reset".into(), vec![]));
        }
        let (what, from, end) = match command {
            2 => ("write", 2, 0),
            3 => ("read", 2, 0),
            10 => ("write", 3, 2),
            11 => ("read", 3, 2),
            12 => ("write", 2, 2),
            _ => return None,
        };
        let of = if what == "read" { answer(r, i) } else { b };
        let data = of.get(from..of.len().checked_sub(end)?)?;
        // (memory is taken four bytes at once)
        if data.is_empty() || (0x400..0xC00).contains(&at) && (at % 4 != 0 || data.len() % 4 != 0) {
            return None;
        }
        let name = name(at)?;
        n += 1;
        seen.insert(at & !3);
        clock |= at & !3 == OSC;
        let shown = match data {
            &[a, b, c, d] if at % 4 == 0 => format!("0x{:08x}", u32::from_le_bytes([a, b, c, d])),
            _ => some(data),
        };
        Some((format!("{what} {name}: {shown}"), vec![]))
    })?;
    (clock && n >= TRANSFERS && seen.len() >= REGISTERS).then_some(told)
}

/// The check that ends an ADS131M's answer: 16 bits, 0x1021, from ones.
fn ccitt(b: &[u8]) -> u16 {
    b.iter().fold(0xFFFF, |c, x| {
        (0..8).fold(c ^ u16::from(*x) << 8, |c, _| {
            if c & 0x8000 != 0 { c << 1 ^ 0x1021 } else { c << 1 }
        })
    })
}

/// A converter of 24 bits whose every answer has a check (ADS131M02 to ADS131M08): its state, each input, the check; what
/// it is told goes the other way at the same time.
pub(crate) fn adc_frames(_: &toml::Table, f: &[Vec<u8>], r: &[Vec<u8>]) -> Option<Told> {
    const WORD: usize = 3;
    const FRAMES: usize = 2;
    let mut held = 0;
    let told = Told::each(f, |i, b| {
        let a = answer(r, i);
        let inputs = (a.len() / WORD).checked_sub(2)?;
        if !a.len().is_multiple_of(WORD) || !(1..=8).contains(&inputs) {
            return None;
        }
        let end = a.len() - WORD;
        // (the first after it is switched on may be none of these)
        let holds = ccitt(&a[..end]) == u16::from_be_bytes([a[end], a[end + 1]]) && a[end + 2] == 0;
        held += usize::from(holds);
        let command = match u16::from_be_bytes([b[0], *b.get(1)?]) {
            0 => String::new(),
            0x0011 => "reset; ".into(),
            0x0022 => "standby; ".into(),
            0x0033 => "wake up; ".into(),
            c if c >> 13 == 5 => format!("read register 0x{:02x}; ", c >> 7 & 0x3F),
            c if c >> 13 == 3 => format!("write register 0x{:02x}: {}; ", c >> 7 & 0x3F, spaced(b.get(3..5)?)),
            c => format!("command 0x{c:04x}; "),
        };
        if !holds {
            return Some((format!("{command}its check does not hold"), vec![]));
        }
        let mut values = vec![];
        let shown: Vec<String> = (a[WORD..end].as_chunks::<WORD>().0.iter().enumerate())
            .filter_map(|(k, x)| {
                let v = s24(x)?;
                values.push(val(&format!("input {k}"), v, ""));
                Some(v.to_string())
            })
            .collect();
        Some((format!("{command}inputs {}", shown.join(", ")), values))
    })?;
    let all = told.said.iter().flatten().count();
    (held >= FRAMES && 10 * held >= 9 * all).then(|| told.identified("checks", json!(held)))
}

/// Converters for the body's signals (ADS1299, ADS1298, ADS1294 and alike): commands of a byte, registers, and the
/// inputs one after another, a one, a one and two zeros before them.
pub(crate) fn adc_body(_: &toml::Table, f: &[Vec<u8>], r: &[Vec<u8>]) -> Option<Told> {
    const PARTS: [(u8, &str); 7] = [
        (0x3C, "ADS1299-4"),
        (0x3D, "ADS1299-6"),
        (0x3E, "ADS1299"),
        (0x90, "ADS1294"),
        (0x91, "ADS1296"),
        (0x92, "ADS1298"),
        (0xD2, "ADS1298R"),
    ];
    const WORD: usize = 3;
    const RESULTS: usize = 4;
    let (mut part, mut results, mut started) = (None, 0, false);
    let mut told = Told::each(f, |i, b| {
        let a = answer(r, i);
        let command = match b[0] {
            0x02 => "wake up",
            0x04 => "standby",
            0x06 => "reset",
            0x08 => "start",
            0x0A => "stop",
            0x10 => "read each result as it comes",
            0x11 => "stop reading each result",
            0x12 => "read a result",
            0x20..=0x5F => {
                let (at, n) = (b[0] & 0x1F, usize::from(*b.get(1)? & 0x1F) + 1);
                if at > 0x19 || b[1] & 0xE0 != 0 || b.len() != 2 + n {
                    return None;
                }
                let read = b[0] < 0x40;
                let data = if read { a.get(2..)? } else { &b[2..] };
                if read && at == 0 {
                    part = PARTS.iter().find(|p| data.first() == Some(&p.0)).or(part);
                }
                let what = if read { "read" } else { "write" };
                return Some((format!("{what} registers from 0x{at:02x}: {}", some(data)), vec![]));
            }
            0 => "",
            _ => return None,
        };
        started |= !command.is_empty();
        let from = usize::from(!command.is_empty());
        if b.len() == from {
            return Some((command.into(), vec![]));
        }
        let (words, []) = a.get(from..)?.as_chunks::<WORD>() else {
            return None;
        };
        if !matches!(words.len(), 5 | 7 | 9) || words[0][0] >> 4 != 0b1100 || b[from..].iter().any(|x| *x != 0) {
            return None;
        }
        results += 1;
        let shown: Vec<i32> = words[1..].iter().filter_map(|w| s24(w)).collect();
        let values = (shown.iter().enumerate())
            .map(|(k, v)| val(&format!("input {}", k + 1), *v, ""))
            .collect();
        let shown: Vec<String> = shown.iter().map(i32::to_string).collect();
        Some((format!("inputs {}", shown.join(", ")), values))
    })?;
    if let Some((id, name)) = part {
        told.device = Some(name);
        return Some(told.identified("identity", json!(format!("0x{id:02x}"))));
    }
    (results >= RESULTS && started).then_some(told)
}

/// The check of everything an LTC68xx is sent and answers: 15 bits, 0x4599, from 16, a zero after them.
fn pec15(b: &[u8]) -> u16 {
    let c = b.iter().fold(16u16, |c, x| {
        (0..8).rev().fold(c, |c, k| {
            let over = c >> 14 & 1 ^ u16::from(x >> k & 1);
            (c << 1 ^ if over != 0 { 0x4599 } else { 0 }) & 0x7FFF
        })
    });
    c << 1
}

/// A battery's monitors, one or a chain (LTC6811, LTC6804, LTC6812, LTC6813): commands of eleven bits, then six bytes to
/// or from each part, all of them with their checks. A byte alone, or a check that does not hold, wakes them up.
pub(crate) fn battery_cells(_: &toml::Table, f: &[Vec<u8>], r: &[Vec<u8>]) -> Option<Told> {
    const GROUP: usize = 8;
    const HELD: usize = 2;
    /// The commands that read cells, each with the first of its three.
    const CELLS: [(u16, usize); 6] = [(0x04, 1), (0x06, 4), (0x08, 7), (0x0A, 10), (0x09, 13), (0x0B, 16)];
    let names: BTreeMap<u16, &str> = BTreeMap::from([
        (0x001, "write the configuration"),
        (0x002, "read the configuration"),
        (0x00C, "read the inputs, group A"),
        (0x00E, "read the inputs, group B"),
        (0x010, "read the state, group A"),
        (0x012, "read the state, group B"),
        (0x014, "write the switches' control"),
        (0x016, "read the switches' control"),
        (0x018, "clear the switches' control"),
        (0x019, "start the switches' control"),
        (0x020, "write the switches' duty"),
        (0x022, "read the switches' duty"),
        (0x024, "write the configuration, group B"),
        (0x026, "read the configuration, group B"),
        (0x711, "clear the cells"),
        (0x712, "clear the inputs"),
        (0x713, "clear the state"),
        (0x714, "ask whether it is done"),
        (0x715, "test the multiplexer"),
        (0x721, "write to its I2C or SPI"),
        (0x722, "read its I2C or SPI"),
        (0x723, "start its I2C or SPI"),
    ]);
    let (mut held, mut all, mut wrong) = (0, 0, 0);
    let told = Told::each(f, |i, b| {
        all += 1;
        let &[hi, lo, c1, c2, ..] = b else {
            return (b.iter().all(|x| matches!(x, 0 | 0xFF)) && b.len() < 4).then(|| ("wake up".into(), vec![]));
        };
        if pec15(&b[..2]) != u16::from_be_bytes([c1, c2]) {
            return Some(("its check does not hold".into(), vec![]));
        }
        held += 1;
        let c = u16::from_be_bytes([hi, lo]) & 0x7FF;
        let cells = CELLS.iter().find(|x| x.0 == c).map(|x| x.1);
        let text = match (cells, names.get(&c)) {
            (Some(k), _) => format!("read cells {k} to {}", k + 2),
            (_, Some(n)) => (*n).into(),
            _ if c & 0x668 == 0x260 => "measure the cells".into(),
            _ if c & 0x628 == 0x228 => "look for an open wire".into(),
            _ if c & 0x678 == 0x460 => "measure the inputs".into(),
            _ if c & 0x678 == 0x468 => "measure its state".into(),
            _ => format!("command 0x{c:03x}"),
        };
        let written = b[4..].iter().any(|x| !matches!(x, 0 | 0xFF));
        let of = if written { &b[4..] } else { answer(r, i).get(4..)? };
        let (groups, []) = of.as_chunks::<GROUP>() else {
            return Some((text, vec![]));
        };
        let (mut said, mut values) = (vec![], vec![]);
        for (n, g) in groups.iter().enumerate() {
            let (part, of) = match groups.len() {
                1 => Default::default(),
                _ => (format!("part {}: ", n + 1), format!("part {} ", n + 1)),
            };
            if pec15(&g[..6]) != u16::from_be_bytes([g[6], g[7]]) {
                wrong += 1;
                said.push(format!("{part}its check does not hold"));
                continue;
            }
            let Some(first) = cells else {
                said.push(part + &spaced(&g[..6]));
                continue;
            };
            let volts = g[..6]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|x| f64::from(u16::from_le_bytes(*x)) / 1e4);
            said.push(part.clone() + &(volts.clone().map(|v| format!("{v:.4} V")).collect::<Vec<_>>()).join(", "));
            values.extend(
                volts
                    .enumerate()
                    .map(|(k, v)| val(&format!("{of}cell {}", first + k), v, "V")),
            );
        }
        let more = if said.is_empty() {
            String::new()
        } else {
            format!(": {}", said.join("; "))
        };
        Some((text + &more, values))
    })?;
    (held >= HELD && 2 * held >= all).then(|| {
        let mut t = told.identified("checks", json!(held));
        if wrong > 0 {
            t.evidence.insert("wrong_checks".into(), json!(wrong));
        }
        t
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_checks() {
        // (the data sheet's own: a command to read the first cells is 00 04 07 c2; the one of 00 01 is 3d 6e)
        assert_eq!(pec15(&[0, 1]), 0x3D6E);
        assert_eq!(pec15(&[0, 4]), 0x07C2);
        assert_eq!(ccitt(b"123456789"), 0x29B1);
    }
}
