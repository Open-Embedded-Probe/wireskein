//! Parts on I2C known by a protocol above it, whoever made them: a power supply by PMBus (its commands, the check
//! byte SMBus has where it is on), a monitor by DDC/CI (its settings, a checksum on every message). The Python engine
//! has none of them.

use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

use crate::devices::{Match, Tx, crc8};
use crate::i2cframes::{Told, own};
use crate::modules::{name, val, with};

/// How long what a command carries is, and how it is written.
#[derive(Clone, Copy, PartialEq)]
enum Of {
    /// the command alone
    Alone,
    Byte,
    Word,
    /// a word in the form of the supply's own numbers (LINEAR11), its unit
    Number(&'static str),
    /// a word on the scale of the output voltage (VOUT_MODE)
    Output,
    /// its length first
    Block,
}
use Of::{Alone, Block, Byte, Number, Output, Word};

const COMMANDS: [(u8, &str, Of); 75] = [
    (0x00, "page", Byte),
    (0x01, "operation", Byte),
    (0x02, "on/off configuration", Byte),
    (0x03, "clear faults", Alone),
    (0x10, "write protection", Byte),
    (0x11, "store as default", Alone),
    (0x12, "restore the default", Alone),
    (0x15, "store as the user's", Alone),
    (0x16, "restore the user's", Alone),
    (0x19, "capability", Byte),
    (0x20, "output voltage's scale", Byte),
    (0x21, "output voltage set", Output),
    (0x22, "output voltage trim", Word),
    (0x24, "output voltage at most", Output),
    (0x25, "output voltage margin high", Output),
    (0x26, "output voltage margin low", Output),
    (0x27, "output voltage's slope", Number("mV/us")),
    (0x28, "output voltage droop", Number("mV/A")),
    (0x33, "switching frequency set", Number("kHz")),
    (0x35, "on from an input of", Number("V")),
    (0x36, "off below an input of", Number("V")),
    (0x3A, "fan configuration", Byte),
    (0x3B, "fan 1 set", Word),
    (0x3C, "fan 2 set", Word),
    (0x40, "output overvoltage fault", Output),
    (0x42, "output overvoltage warning", Output),
    (0x43, "output undervoltage warning", Output),
    (0x44, "output undervoltage fault", Output),
    (0x46, "output overcurrent fault", Number("A")),
    (0x4A, "output overcurrent warning", Number("A")),
    (0x4F, "overtemperature fault", Number("°C")),
    (0x51, "overtemperature warning", Number("°C")),
    (0x55, "input overvoltage fault", Number("V")),
    (0x57, "input overvoltage warning", Number("V")),
    (0x58, "input undervoltage warning", Number("V")),
    (0x59, "input undervoltage fault", Number("V")),
    (0x5E, "power good from", Output),
    (0x5F, "power good to", Output),
    (0x60, "delay before it rises", Number("ms")),
    (0x61, "rise time", Number("ms")),
    (0x64, "delay before it falls", Number("ms")),
    (0x65, "fall time", Number("ms")),
    (0x78, "status", Byte),
    (0x79, "status", Word),
    (0x7A, "output voltage status", Byte),
    (0x7B, "output current status", Byte),
    (0x7C, "input status", Byte),
    (0x7D, "temperature status", Byte),
    (0x7E, "communication status", Byte),
    (0x7F, "other status", Byte),
    (0x80, "maker's status", Byte),
    (0x81, "fan status", Byte),
    (0x88, "input voltage", Number("V")),
    (0x89, "input current", Number("A")),
    (0x8A, "capacitor voltage", Number("V")),
    (0x8B, "output voltage", Output),
    (0x8C, "output current", Number("A")),
    (0x8D, "temperature", Number("°C")),
    (0x8E, "temperature 2", Number("°C")),
    (0x8F, "temperature 3", Number("°C")),
    (0x90, "fan 1", Number("rpm")),
    (0x91, "fan 2", Number("rpm")),
    (0x94, "duty cycle", Number("%")),
    (0x95, "switching frequency", Number("kHz")),
    (0x96, "output power", Number("W")),
    (0x97, "input power", Number("W")),
    (0x98, "PMBus revision", Byte),
    (0x99, "maker", Block),
    (0x9A, "model", Block),
    (0x9B, "maker's revision", Block),
    (0x9C, "made at", Block),
    (0x9D, "made on", Block),
    (0x9E, "serial number", Block),
    (0xAD, "device", Block),
    (0xAE, "device revision", Block),
];
const MEASURED: std::ops::RangeInclusive<u8> = 0x88..=0x97;
/// A supply without the check byte: so many different things measured, at least, and as many reads again
const MEASURES: usize = 3;
const READS: usize = 6;

/// STATUS_WORD's bits that say something is wrong, the lowest first.
const WRONG: [&str; 16] = [
    "another fault",
    "communication",
    "temperature",
    "input undervoltage",
    "output overcurrent",
    "output overvoltage",
    "off",
    "busy",
    "unknown",
    "other",
    "fans",
    "power not good",
    "maker's",
    "input",
    "output current",
    "output voltage",
];

/// The supply's numbers (LINEAR11): eleven bits, signed, times two to the five above.
fn linear(w: u16) -> f64 {
    let (exponent, mantissa) = (w as i16 >> 11, (w << 5) as i16 >> 5);
    f64::from(mantissa) * 2f64.powi(i32::from(exponent))
}

/// Whether a supply can measure this (another form of numbers gives what none can).
fn likely(unit: &str, v: f64) -> bool {
    match unit {
        "V" => (-1.0..1000.0).contains(&v),
        "A" => (-500.0..2000.0).contains(&v),
        "°C" => (-60.0..250.0).contains(&v),
        "W" => (-1000.0..50_000.0).contains(&v),
        "%" => (0.0..=100.0).contains(&v),
        _ => (0.0..1e5).contains(&v),
    }
}

fn status(w: u16) -> String {
    let said: Vec<&str> = (0..16).filter(|k| w >> k & 1 != 0).map(|k| WRONG[k]).collect();
    if said.is_empty() {
        "nothing wrong".into()
    } else {
        said.join(", ")
    }
}

/// What a command carries as text, with its values; None where it is not as long as the command asks. `scale`: the
/// output voltage's, where it was read; `odd`: a number no supply has is counted there.
fn carried(code: u8, of: Of, b: &[u8], scale: Option<i32>, odd: &mut usize) -> Option<(String, Vec<Value>)> {
    let word = || match *b {
        [lo, hi] => Some(u16::from_le_bytes([lo, hi])),
        _ => None,
    };
    let of_name = COMMANDS.iter().find(|c| c.0 == code)?.1;
    Some(match of {
        Alone => (b.is_empty().then(String::new)?, vec![]),
        Byte if code == 0x78 => (status(u16::from(*b.first().filter(|_| b.len() == 1)?)), vec![]),
        Byte => (format!("0x{:02x}", b.first().filter(|_| b.len() == 1)?), vec![]),
        Word if code == 0x79 => (status(word()?), vec![]),
        Word => (format!("0x{:04x}", word()?), vec![]),
        Number(unit) => {
            let v = linear(word()?);
            if !likely(unit, v) {
                *odd += 1;
                return Some((format!("0x{:04x} (in a form of its own)", word()?), vec![]));
            }
            // (as fine as the number is)
            let digits = usize::try_from(-(i32::from(word()? as i16 >> 11))).unwrap_or(0).min(3);
            (format!("{v:.digits$} {unit}"), vec![val(of_name, v, unit)])
        }
        Output => match scale {
            Some(n) => {
                let v = f64::from(word()?) * 2f64.powi(n);
                (format!("{v:.3} V"), vec![val(of_name, v, "V")])
            }
            None => (format!("0x{:04x} (its scale was not read)", word()?), vec![]),
        },
        Block => {
            let (n, d) = b.split_first()?;
            if usize::from(*n) != d.len() || d.is_empty() {
                return None;
            }
            if d.iter().all(|c| (32..127).contains(c)) {
                (String::from_utf8_lossy(d).trim().to_string(), vec![])
            } else {
                (with("bytes", d), vec![])
            }
        }
    })
}

/// A power supply on PMBus: its commands, each as long as it is, with the check byte (then `identified`), or without
/// it where several things it measures are read, each a value a supply has.
pub(crate) fn power_supply(device: &str, addr: i64, txs: &[Tx]) -> Option<Match> {
    let mut told = Told::default();
    let to = u8::try_from(addr).ok()? << 1;
    let mut asked: Option<u8> = None;
    let (mut page, mut scales) = (0u8, BTreeMap::<u8, Option<i32>>::new());
    let (mut measured, mut reads, mut odd) = (BTreeSet::new(), 0, 0);
    for t in own(addr, txs) {
        let read = t.read == Some(true);
        let (code, body) = match (read, asked.take()) {
            (true, None) => {
                odd += 1;
                told.say(t, "command", with("read", &t.bytes), vec![]);
                continue;
            }
            (true, Some(code)) => (code, &t.bytes[..]),
            (false, _) => (t.bytes[0], &t.bytes[1..]),
        };
        let known = COMMANDS.iter().find(|c| c.0 == code);
        if !read && body.is_empty() && known.is_none_or(|c| c.2 != Alone) {
            asked = Some(code);
            continue;
        }
        let does = if read { "read" } else { "set" };
        let Some(&(_, what, of)) = known else {
            // (from 0xD0 on they are the maker's to give)
            odd += usize::from(code < 0xD0);
            told.say(t, "command", with(format!("{does} 0x{code:02x}"), body), vec![]);
            continue;
        };
        let head = if read { vec![to, code, to | 1] } else { vec![to, code] };
        let scale = scales.get(&page).copied().flatten();
        // (as long as the command says, or a byte more that is the check of it all)
        let mut pec = None;
        let mut got = carried(code, of, body, scale, &mut odd).map(|g| (body, g));
        if got.is_none()
            && let Some((last, body)) = body.split_last()
        {
            pec = Some(crc8(&[&head[..], body].concat(), 0x07, 0) == *last);
            got = carried(code, of, body, scale, &mut odd).map(|g| (body, g));
        }
        let Some((body, (text, values))) = got else {
            odd += 1;
            told.say(t, "command", with(format!("{does} {what}"), body), vec![]);
            continue;
        };
        match pec {
            Some(false) => {
                told.failed += 1;
                told.say(t, "command", format!("{what}: its check does not hold"), vec![]);
                continue;
            }
            Some(true) => told.passed += 1,
            None => {}
        }
        match (code, body) {
            (0x00, [p]) => page = *p,
            // (linear: two to these five bits, signed; a table of voltages and coefficients are the part's own)
            (0x20, [m]) => {
                let n = (m >> 5 == 0).then_some(i32::from((m << 3) as i8 >> 3));
                scales.insert(page, n);
            }
            _ => {}
        }
        if read {
            reads += 1;
            if MEASURED.contains(&code) {
                measured.insert(code);
            }
        }
        let text = match of {
            Alone => what.to_string(),
            _ if read => format!("{what}: {text}"),
            _ => format!("set {what}: {text}"),
        };
        told.say(t, "command", text, values);
    }
    if told.passed >= 2 && told.passed > odd {
        return told.checked(device, addr);
    }
    if told.passed + told.failed + odd > 0 || measured.len() < MEASURES || reads < READS {
        return None;
    }
    let evidence = json!({"known_commands": told.messages.len(), "unknown_commands": 0});
    let evidence = evidence.as_object().expect("an object").clone();
    Some(told.of(device, "consistent", addr, evidence))
}

/// What a monitor lets be read and set (MCCS), the usual ones.
const SETTINGS: [(u32, &str); 30] = [
    (0x02, "what was changed"),
    (0x04, "back to the factory's settings"),
    (0x05, "back to the factory's brightness and contrast"),
    (0x08, "back to the factory's colours"),
    (0x0B, "colour temperature's step"),
    (0x0C, "colour temperature"),
    (0x10, "brightness"),
    (0x12, "contrast"),
    (0x14, "colour preset"),
    (0x16, "red"),
    (0x18, "green"),
    (0x1A, "blue"),
    (0x52, "the setting changed"),
    (0x60, "input"),
    (0x62, "volume"),
    (0x6C, "black level of red"),
    (0x6E, "black level of green"),
    (0x70, "black level of blue"),
    (0x87, "sharpness"),
    (0x8D, "mute"),
    (0xAA, "turned"),
    (0xAC, "horizontal frequency"),
    (0xAE, "vertical frequency"),
    (0xB6, "kind of panel"),
    (0xC0, "hours in use"),
    (0xC6, "application key"),
    (0xC8, "controller"),
    (0xC9, "firmware"),
    (0xD6, "power"),
    (0xDF, "version of its settings"),
];
/// Those with a number out of a highest one (the others' value is a code).
const OUT_OF: [u8; 11] = [0x10, 0x12, 0x16, 0x18, 0x1A, 0x62, 0x6C, 0x6E, 0x70, 0x87, 0x0C];

/// A monitor's settings on its cable (DDC/CI): each message with its sender, its length and a checksum.
pub(crate) fn monitor(device: &str, addr: i64, txs: &[Tx]) -> Option<Match> {
    let mut told = Told::default();
    for t in own(addr, txs) {
        let read = t.read == Some(true);
        // (the checksum counts whom it is sent to: the monitor's own address, or the host's)
        let (from, to) = if read { (0x6E, 0x50) } else { (0x51, 0x6E) };
        let [sender, n, rest @ ..] = &t.bytes[..] else {
            return None;
        };
        let n = usize::from(n & 0x7F);
        if *sender != from || t.bytes[1] < 0x80 || rest.len() <= n {
            return None;
        }
        // (a host reads as many as the longest answer has)
        let whole = &t.bytes[..n + 2];
        if whole.iter().fold(to, |a, b| a ^ b) != rest[n] {
            told.failed += 1;
            told.say(t, "message", "its check does not hold".into(), vec![]);
            continue;
        }
        told.passed += 1;
        let setting = |c: u8| name(u32::from(c), &SETTINGS, "setting");
        let number = |h: u8, l: u8| u16::from_be_bytes([h, l]);
        let (text, values) = match (read, &rest[..n]) {
            (true, []) => ("nothing to say".into(), vec![]),
            (false, [1, c]) => (format!("ask {}", setting(*c)), vec![]),
            (true, [2, 0, c, _, mh, ml, h, l]) => {
                let (v, most) = (number(*h, *l), number(*mh, *ml));
                if OUT_OF.contains(c) {
                    (format!("{} {v} of {most}", setting(*c)), vec![val(&setting(*c), v, "")])
                } else {
                    (format!("{}: 0x{v:02x}", setting(*c)), vec![])
                }
            }
            (true, [2, _, c, ..]) => (format!("{}: it has none", setting(*c)), vec![]),
            (false, [3, c, h, l]) if OUT_OF.contains(c) => {
                (format!("set {} to {}", setting(*c), number(*h, *l)), vec![])
            }
            (false, [3, c, h, l]) => (format!("set {}: 0x{:02x}", setting(*c), number(*h, *l)), vec![]),
            (false, [7]) => ("ask the timing".into(), vec![]),
            (false, [0x0C]) => ("save the settings".into(), vec![]),
            (false, [0xF3, h, l]) => (format!("ask what it can do, from {}", number(*h, *l)), vec![]),
            (true, [0xE3, h, l, text @ ..]) => {
                let said = String::from_utf8_lossy(text);
                (
                    format!("it can, from {}: {}", number(*h, *l), said.trim_end_matches('\0')),
                    vec![],
                )
            }
            (_, b) => (with("message", b), vec![]),
        };
        told.say(t, "message", text, values);
    }
    told.checked(device, addr)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_supplys_numbers() {
        assert_eq!(linear(0xD3C0), 15.0); // (2^-6 * 960)
        assert_eq!(linear(0x0019), 25.0);
        assert_eq!(linear(0xF7FF), -0.25); // (2^-2 * -1)
        assert_eq!(status(0x0840), "off, power not good");
    }
}
