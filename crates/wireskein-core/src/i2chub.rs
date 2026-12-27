//! A motion sensor with a computer of its own (BNO085, BNO080) on I2C: messages with their length, a channel and a
//! number that counts up (SHTP), in them what it is asked to report and its reports. The Python engine has none.

use serde_json::{Value, json};

use crate::devices::{Match, Tx};
use crate::i2cframes::{Told, own};
use crate::modules::{val, with};

/// A report: its number, what it is, its bytes, how many numbers of what unit, the bits after their point.
type Report = (u8, &'static str, usize, usize, &'static str, i32);
const REPORTS: [Report; 23] = [
    (0x01, "acceleration", 10, 3, "m/s2", 8),
    (0x02, "turning", 10, 3, "rad/s", 9),
    (0x03, "magnetic field", 10, 3, "uT", 4),
    (0x04, "acceleration without gravity", 10, 3, "m/s2", 8),
    (0x05, "orientation", 14, 4, "", 14),
    (0x06, "gravity", 10, 3, "m/s2", 8),
    (0x07, "turning, not calibrated", 16, 3, "rad/s", 9),
    (0x08, "orientation, for games", 12, 4, "", 14),
    (0x09, "orientation by the magnetic field", 14, 4, "", 14),
    (0x0A, "pressure", 8, 0, "", 0),
    (0x0B, "light", 8, 0, "", 0),
    (0x0C, "humidity", 6, 0, "", 0),
    (0x0D, "proximity", 6, 0, "", 0),
    (0x0E, "temperature", 6, 0, "", 0),
    (0x0F, "magnetic field, not calibrated", 16, 3, "uT", 4),
    (0x10, "tap", 5, 0, "", 0),
    (0x11, "steps", 12, 0, "", 0),
    (0x13, "at rest or not", 6, 0, "", 0),
    (0x18, "a step", 8, 0, "", 0),
    (0x19, "shaken", 6, 0, "", 0),
    (0x1E, "what the wearer does", 16, 0, "", 0),
    (0x28, "orientation, steadied", 14, 4, "", 14),
    (0x29, "orientation, for games, steadied", 12, 4, "", 14),
];
/// The channels of messages.
const CHANNELS: [&str; 6] = [
    "about itself",
    "power",
    "control",
    "reports",
    "reports, wake",
    "turning",
];
/// The longest message it has.
const LONGEST: usize = 1024;

fn report(id: u8) -> String {
    let known = REPORTS.iter().find(|r| r.0 == id);
    known.map_or_else(|| format!("report 0x{id:02x}"), |r| r.1.into())
}

/// What the reports of a message say; None: it holds what is none.
fn reports(mut b: &[u8]) -> Option<(String, Vec<Value>)> {
    let (mut said, mut values) = (vec![], vec![]);
    while let Some(&id) = b.first() {
        // (the time they are from)
        if id == 0xFA || id == 0xFB {
            b = b.get(5..)?;
            continue;
        }
        let r = REPORTS.iter().find(|r| r.0 == id)?;
        let of = b.get(..r.2)?;
        b = &b[r.2..];
        if r.3 == 0 {
            said.push(with(r.1, &of[4..]));
            continue;
        }
        let axes = ["x", "y", "z", "w"];
        let mut text = r.1.to_string();
        for (k, axis) in axes.iter().enumerate().take(r.3) {
            let v = f64::from(i16::from_le_bytes([of[4 + 2 * k], of[5 + 2 * k]])) / 2f64.powi(r.5);
            text += &format!(" {v:.3}");
            values.push(val(&format!("{} {axis}", r.1), v, r.4));
        }
        said.push(format!("{text} {}", r.4).trim_end().to_string());
    }
    (!said.is_empty()).then(|| (said.join("; "), values))
}

fn control(b: &[u8]) -> (String, Vec<Value>) {
    let every = |b: &[u8]| {
        let us = u32::from_le_bytes([b[5], b[6], b[7], b[8]]);
        format!("{} every {} ms", report(b[1]), f64::from(us) / 1000.0)
    };
    let text = match b {
        [0xFD, ..] if b.len() == 17 => format!("report {}", every(b)),
        [0xFC, ..] if b.len() == 17 => format!("reports {}", every(b)),
        [0xFE, id, ..] => format!("ask how {} is reported", report(*id)),
        [0xF9, ..] => "ask what it is".into(),
        [0xF8, _, major, minor, rest @ ..] if rest.len() >= 6 => {
            let part = u32::from_le_bytes([rest[0], rest[1], rest[2], rest[3]]);
            format!("part {part}, version {major}.{minor}")
        }
        _ => with("control", b),
    };
    (text, vec![])
}

/// The motion sensor: every message's length is its own, one sent as long as it says, those read of a channel it has.
pub(crate) fn motion_hub(device: &str, addr: i64, txs: &[Tx]) -> Option<Match> {
    let mut told = Told::default();
    let mut fit = 0;
    for t in own(addr, txs) {
        let read = t.read == Some(true);
        let [lo, hi, channel, _, body @ ..] = &t.bytes[..] else {
            return None;
        };
        let len = usize::from(u16::from_le_bytes([*lo, hi & 0x7F]));
        if len == 0 && read {
            told.say(t, "message", "nothing to say".into(), vec![]);
            continue;
        }
        let on = *CHANNELS.get(usize::from(*channel))?;
        if !(4..=LONGEST).contains(&len) || (!read && len != t.bytes.len()) {
            return None;
        }
        // (its first four bytes alone: how long it is)
        if body.is_empty() {
            told.say(t, "message", format!("{} bytes wait, {on}", len - 4), vec![]);
            continue;
        }
        let whole = body.len() >= len - 4 && hi >> 7 == 0;
        let body = &body[..body.len().min(len - 4)];
        let (text, values) = match (channel, body) {
            _ if !whole => (with(format!("part of a message, {on}"), body), vec![]),
            (1, [1]) if read => ("it has started again".into(), vec![]),
            (1, [1]) => ("start again".into(), vec![]),
            (2, b) => {
                fit += usize::from(b[0] >= 0xF0);
                control(b)
            }
            (3..=5, b) if read => match reports(b) {
                Some(got) => {
                    fit += 1;
                    got
                }
                None => (with(on, b), vec![]),
            },
            _ => (with(on, body), vec![]),
        };
        fit += usize::from(!read);
        told.say(t, "message", text, values);
    }
    // (a length of two bytes that is its own, a report's number and its length: three such are no chance)
    if fit < 3 {
        return None;
    }
    let evidence = json!({"known_commands": told.messages.len(), "unknown_commands": 0});
    let evidence = evidence.as_object().expect("an object").clone();
    Some(told.of(device, "consistent", addr, evidence))
}
