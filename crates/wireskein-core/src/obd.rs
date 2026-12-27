//! A car's diagnostics on CAN (OBD-II, ISO 15765-4, and UDS's services; Python's `_engine/obd.py`): what the frames of
//! the identifiers kept for it ask and answer, a message of several frames put together (ISO 15765-2).

use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

/// Service 01's data: number, name, bytes, value = raw * a / b + c, unit.
type Datum = (u8, &'static str, usize, f64, f64, f64, &'static str);
#[rustfmt::skip]
const DATA: [Datum; 26] = [
    (0x04, "engine load", 1, 100.0, 255.0, 0.0, "%"),
    (0x05, "coolant", 1, 1.0, 1.0, -40.0, "\u{b0}C"),
    (0x06, "short fuel trim 1", 1, 100.0, 128.0, -100.0, "%"),
    (0x07, "long fuel trim 1", 1, 100.0, 128.0, -100.0, "%"),
    (0x08, "short fuel trim 2", 1, 100.0, 128.0, -100.0, "%"),
    (0x09, "long fuel trim 2", 1, 100.0, 128.0, -100.0, "%"),
    (0x0A, "fuel pressure", 1, 3.0, 1.0, 0.0, "kPa"),
    (0x0B, "intake pressure", 1, 1.0, 1.0, 0.0, "kPa"),
    (0x0C, "engine speed", 2, 1.0, 4.0, 0.0, "rpm"),
    (0x0D, "speed", 1, 1.0, 1.0, 0.0, "km/h"),
    (0x0E, "timing advance", 1, 1.0, 2.0, -64.0, "\u{b0}"),
    (0x0F, "intake air", 1, 1.0, 1.0, -40.0, "\u{b0}C"),
    (0x10, "air flow", 2, 1.0, 100.0, 0.0, "g/s"),
    (0x11, "throttle", 1, 100.0, 255.0, 0.0, "%"),
    (0x1F, "run time", 2, 1.0, 1.0, 0.0, "s"),
    (0x21, "distance with the lamp on", 2, 1.0, 1.0, 0.0, "km"),
    (0x2F, "fuel level", 1, 100.0, 255.0, 0.0, "%"),
    (0x31, "distance since cleared", 2, 1.0, 1.0, 0.0, "km"),
    (0x33, "barometer", 1, 1.0, 1.0, 0.0, "kPa"),
    (0x42, "module voltage", 2, 1.0, 1000.0, 0.0, "V"),
    (0x45, "relative throttle", 1, 100.0, 255.0, 0.0, "%"),
    (0x46, "outside air", 1, 1.0, 1.0, -40.0, "\u{b0}C"),
    (0x49, "pedal", 1, 100.0, 255.0, 0.0, "%"),
    (0x4C, "commanded throttle", 1, 100.0, 255.0, 0.0, "%"),
    (0x5C, "engine oil", 1, 1.0, 1.0, -40.0, "\u{b0}C"),
    (0x5E, "fuel rate", 2, 1.0, 20.0, 0.0, "L/h"),
];
#[rustfmt::skip]
const SERVICES: [(u8, &str); 23] = [
    (0x01, "current data"), (0x02, "freeze frame"), (0x03, "stored codes"), (0x04, "clear codes"),
    (0x07, "pending codes"), (0x09, "vehicle"), (0x0A, "permanent codes"), (0x10, "session"), (0x11, "ECU reset"),
    (0x14, "clear codes"), (0x19, "read codes"), (0x22, "read data"), (0x27, "security access"),
    (0x28, "communication control"), (0x2E, "write data"), (0x2F, "input output control"), (0x31, "routine"),
    (0x34, "download"), (0x35, "upload"), (0x36, "transfer"), (0x37, "transfer end"), (0x3E, "tester present"),
    (0x85, "code setting"),
];
#[rustfmt::skip]
const VEHICLE: [(u8, &str); 4] = [
    (0x02, "VIN"), (0x04, "calibration ID"), (0x06, "calibration check"), (0x0A, "ECU name"),
];
#[rustfmt::skip]
const REFUSED: [(u8, &str); 15] = [
    (0x10, "general reject"), (0x11, "service not supported"), (0x12, "not supported"), (0x13, "wrong length"),
    (0x21, "busy"), (0x22, "conditions not correct"), (0x24, "wrong sequence"), (0x31, "out of range"),
    (0x33, "access denied"), (0x35, "invalid key"), (0x36, "too many attempts"), (0x37, "too early"),
    (0x78, "wait, answer pending"), (0x7E, "not in this session"), (0x7F, "not in this session"),
];
const GO_ON: [&str; 3] = ["go on", "wait", "too long"];

fn named(table: &[(u8, &'static str)], v: u8) -> Option<&'static str> {
    table.iter().find(|x| x.0 == v).map(|x| x.1)
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect::<Vec<_>>().join(" ")
}

/// Whether an identifier is a tester's (true) or a control unit's (false); None: not kept for diagnostics.
fn asks(id: i64, extended: bool) -> Option<bool> {
    match (extended, id) {
        (false, 0x7DF..=0x7E7) => Some(true),
        (false, 0x7E8..=0x7EF) => Some(false),
        (true, 0x18DB33F1) => Some(true),
        (true, _) if id & 0xFFFF00FF == 0x18DA00F1 => Some(true),
        (true, _) if id & 0xFFFFFF00 == 0x18DAF100 => Some(false),
        _ => None,
    }
}

fn number(x: f64) -> String {
    let s = format!("{x:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn datum(p: u8) -> Option<&'static Datum> {
    DATA.iter().find(|d| d.0 == p)
}

fn pid(p: u8) -> String {
    match datum(p) {
        Some(d) => d.1.into(),
        None if p.is_multiple_of(0x20) => "supported data".into(),
        None if p == 1 => "status".into(),
        None => format!("data {p:02x}"),
    }
}

/// Trouble codes, two bytes each (zeros fill a frame up).
pub(crate) fn codes(b: &[u8]) -> String {
    let two = b.as_chunks::<2>().0.iter().filter(|c| **c != [0, 0]);
    let said: Vec<String> = two
        .map(|c| {
            let system = ["P", "C", "B", "U"][usize::from(c[0] >> 6)];
            format!("{system}{}{:X}{:02X}", c[0] >> 4 & 3, c[0] & 15, c[1])
        })
        .collect();
    if said.is_empty() {
        "none".into()
    } else {
        said.join(", ")
    }
}

/// Bytes as the characters they are, else in hex.
fn characters(b: &[u8]) -> String {
    let from = b.iter().position(|x| *x != 0).unwrap_or(b.len());
    let to = b.iter().rposition(|x| *x != 0).map_or(from, |k| k + 1);
    let s = &b[from..to];
    if !s.is_empty() && s.iter().all(|x| (32..127).contains(x)) {
        String::from_utf8_lossy(s).into_owned()
    } else {
        hex(b)
    }
}

/// What a message says, and the values it brings.
pub(crate) type Said = (String, Vec<Value>);

/// What was asked with service 01's data answered.
fn values(mut rest: &[u8]) -> Said {
    let (mut said, mut values) = (vec![], vec![]);
    while let Some((&p, after)) = rest.split_first() {
        rest = after;
        match datum(p) {
            Some(d) if rest.len() >= d.2 => {
                let raw = rest[..d.2].iter().fold(0u32, |v, b| v << 8 | u32::from(*b));
                let x = f64::from(raw) * d.3 / d.4 + d.5;
                said.push(format!("{} {} {}", d.1, number(x), d.6));
                values.push(json!({"name": d.1, "value": x, "unit": d.6}));
                rest = &rest[d.2..];
            }
            None if p == 1 && rest.len() >= 4 => {
                let lamp = if rest[0] & 0x80 != 0 { "on" } else { "off" };
                let n = rest[0] & 0x7F;
                said.push(format!("lamp {lamp}, {n} code{}", if n == 1 { "" } else { "s" }));
                rest = &rest[4..];
            }
            None if p.is_multiple_of(0x20) && rest.len() >= 4 => {
                let has = rest[..4].iter().fold(0u32, |v, b| v << 8 | u32::from(*b));
                let has: Vec<String> = (0..32u32)
                    .filter(|k| has >> (31 - k) & 1 == 1)
                    .map(|k| format!("{:02x}", u32::from(p) + k + 1))
                    .collect();
                said.push(format!(
                    "supported: {}",
                    if has.is_empty() { "none".into() } else { has.join(" ") }
                ));
                rest = &rest[4..];
            }
            _ => {
                let more = if rest.is_empty() {
                    String::new()
                } else {
                    format!(": {}", hex(rest))
                };
                said.push(pid(p) + &more);
                break;
            }
        }
    }
    (said.join(", "), values)
}

/// What a whole message says; None: none known.
pub(crate) fn message(b: &[u8], asked: bool) -> Option<Said> {
    let plain = |t: String| Some((t, vec![]));
    let with = |t: &str, rest: &[u8]| match rest.is_empty() {
        true => t.to_string(),
        false => format!("{t} {}", hex(rest)),
    };
    let vehicle = |k: u8| named(&VEHICLE, k).map_or(format!("vehicle {k:02x}"), String::from);
    let (&first, rest) = b.split_first()?;
    if asked {
        let name = named(&SERVICES, first)?;
        return plain(match (first, rest) {
            (1, [_, ..]) => format!("{}?", rest.iter().map(|p| pid(*p)).collect::<Vec<_>>().join(", ")),
            (9, [k, ..]) => vehicle(*k) + "?",
            _ => with(name, rest),
        });
    }
    if first == 0x7F && rest.len() >= 2 {
        let word = |t: &[(u8, &'static str)], v: u8| named(t, v).map_or(format!("{v:02x}"), String::from);
        return plain(format!(
            "refused: {}, {}",
            word(&SERVICES, rest[0]),
            word(&REFUSED, rest[1])
        ));
    }
    let service = first.checked_sub(0x40)?;
    let name = named(&SERVICES, service)?;
    match (service, rest) {
        (1, [_, ..]) => Some(values(rest)),
        (3 | 7 | 10, [_, of @ ..]) => plain(format!("{name}: {}", codes(of))),
        (9, [k, _, what @ ..]) => plain(format!("{}: {}", vehicle(*k), characters(what))),
        (4, _) => plain("codes cleared".into()),
        (0x22, [x, y, what @ ..]) if !what.is_empty() => plain(format!("{x:02x}{y:02x}: {}", characters(what))),
        _ => plain(with(&format!("{name}: OK"), rest)),
    }
}

/// The `text` and `values` of a CAN bus's frames that carry diagnostics; of a message in several, on its last.
pub fn said(frames: &mut [Map<String, Value>]) {
    // of each identifier: a message's length, what came of it, the number its next frame is to have
    let mut parts: BTreeMap<i64, (usize, Vec<u8>, u8)> = BTreeMap::new();
    for f in frames {
        let (Some(id), Some(data)) = (
            f.get("id").and_then(Value::as_i64),
            f.get("data").and_then(Value::as_str),
        ) else {
            continue;
        };
        if f.get("ok") != Some(&json!(true)) || f.get("rtr") == Some(&json!(true)) || !data.is_ascii() {
            continue;
        }
        let extended = matches!(f.get("ide"), Some(v) if v == &json!(1) || v == &json!(true));
        let Some(asked) = asks(id, extended) else { continue };
        let two = data.as_bytes().as_chunks::<2>().0.iter();
        let b: Vec<u8> = two
            .filter_map(|x| u8::from_str_radix(std::str::from_utf8(x).ok()?, 16).ok())
            .collect();
        let Some(&first) = b.first() else { continue };
        let low = first & 15;
        let word = |t: &str| Some((t.to_string(), vec![]));
        let got = match first >> 4 {
            0 if low >= 1 && usize::from(low) < b.len() => message(&b[1..=usize::from(low)], asked),
            1 if b.len() == 8 && (usize::from(low) << 8 | usize::from(b[1])) >= 8 => {
                let n = usize::from(low) << 8 | usize::from(b[1]);
                parts.insert(id, (n, b[2..].to_vec(), 1));
                word(&format!("first part of {n} bytes"))
            }
            2 => match parts.remove(&id) {
                Some((n, mut sofar, turn)) if turn == low => {
                    sofar.extend(&b[1..]);
                    if sofar.len() >= n {
                        message(&sofar[..n], asked).or_else(|| word("last part"))
                    } else {
                        parts.insert(id, (n, sofar, (turn + 1) & 15));
                        word("next part")
                    }
                }
                _ => None,
            },
            3 if b.len() >= 3 => GO_ON.get(usize::from(low)).and_then(|t| word(t)),
            _ => None,
        };
        if let Some((text, values)) = got {
            f.insert("text".into(), json!(text));
            if !values.is_empty() {
                f.insert("values".into(), json!(values));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_in_several_frames() {
        let mut f: Vec<Map<String, Value>> = [
            (0x7E8, "1014490201314731"),
            (0x120, "214a433534343452"),
            (0x7E8, "214a433534343452"),
            (0x7E8, "2237323532333637"),
            (0x7E8, "2237323532333637"),
            (0x7E8, "04410c1af8555555"),
        ]
        .iter()
        .map(|(id, d)| {
            let f = json!({"id": id, "ide": 0, "rtr": false, "data": d, "ok": true});
            f.as_object().unwrap().clone()
        })
        .collect();
        said(&mut f);
        let got: Vec<Option<&str>> = f.iter().map(|f| f.get("text").and_then(Value::as_str)).collect();
        assert_eq!(
            got,
            [
                Some("first part of 20 bytes"),
                None,
                Some("next part"),
                Some("VIN: 1G1JC5444R7252367"),
                None,
                Some("engine speed 1726 rpm"),
            ]
        );
        assert_eq!(
            f[5]["values"],
            json!([{"name": "engine speed", "value": 1726.0, "unit": "rpm"}])
        );
    }
}
