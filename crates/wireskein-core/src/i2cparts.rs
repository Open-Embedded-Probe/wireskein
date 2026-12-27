//! Small parts on I2C whose bytes are commands or bits, not registers (Python's `_engine/i2cparts.py`): a switch that
//! puts the bus through to one of its channels (TCA9548A), a driver of LED digits and matrices (HT16K33).

use serde_json::{Value, json};
use std::collections::BTreeSet;

use crate::devices::{Match, Tx, spaced};
use crate::pulse::{hex, obj};

fn found(device: &str, addr: i64, evidence: Vec<(&str, Value)>, messages: Vec<Value>) -> Result<Match, bool> {
    let mut evidence = obj(evidence);
    evidence.insert("address".into(), json!(addr));
    Ok(Match {
        device: device.into(),
        level: "consistent",
        evidence,
        messages,
    })
}

/// A switch: one byte at a time, a bit for each channel, with others spoken to between. One channel ever chosen tells
/// it only where it is read back. Else: whether it may be one.
pub(crate) fn switch(device: &str, addr: i64, txs: &[Tx]) -> Result<Match, bool> {
    let (mut out, mut chosen) = (vec![], BTreeSet::new());
    let (mut back, mut used, mut now) = (0, false, None::<u8>);
    for t in txs.iter().filter(|t| t.ack) {
        if t.addr != addr {
            used |= now.is_some_and(|n| n != 0);
            continue;
        }
        let read = t.read == Some(true);
        let &[b] = &t.bytes[..] else {
            if t.bytes.is_empty() {
                continue;
            }
            return Err(false);
        };
        let on: Vec<String> = (0..8).filter(|k| b >> k & 1 != 0).map(|k| k.to_string()).collect();
        let text = match on.len() {
            0 => "no channel".into(),
            n => format!("channel{} {}", if n > 1 { "s" } else { "" }, on.join(", ")),
        };
        let (does, text) = if read {
            if now.is_some_and(|n| n != b) {
                return Err(false);
            }
            back += (now.is_some() && b != 0) as usize;
            ("read", format!("read back: {text}"))
        } else {
            if on.len() > 1 {
                return Err(false);
            }
            now = Some(b);
            if b != 0 {
                chosen.insert(b);
            }
            ("write", text)
        };
        out.push(json!({"s": t.s, "e": t.e, does: "channels", "value": hex(&[b]), "text": text}));
    }
    if !used || chosen.len() < 2 && back == 0 {
        return Err(!out.is_empty());
    }
    let evidence = vec![("channels", json!(chosen.len())), ("read_back", json!(back))];
    found(device, addr, evidence, out)
}

/// What a clock's four digits show (the common board: digits at 0, 2, 6 and 8, the colon at 4); None: no digits.
fn digits(b: &[u8]) -> Option<String> {
    let d = [0, 2, 6, 8].map(|k| b.get(k).copied());
    let odd = b.iter().skip(1).step_by(2).any(|x| *x != 0);
    if d.iter().all(|x| x.unwrap_or(0) == 0) || odd || b.iter().skip(10).any(|x| *x != 0) || ![0, 2].contains(b.get(4)?)
    {
        return None;
    }
    let mut text = String::new();
    for (k, x) in d.into_iter().enumerate() {
        let shown = crate::tm1637::shown(&[x?]);
        if shown.starts_with('?') {
            return None;
        }
        if k == 2 && b[4] == 2 {
            text.push(':');
        }
        text += &shown;
    }
    Some(text)
}

/// A driver of LEDs: its clock is turned on, its display too, and what it shows is written. Else: whether it
/// may be one.
pub(crate) fn ht16k33(device: &str, addr: i64, txs: &[Tx]) -> Result<Match, bool> {
    const BLINKS: [&str; 4] = [
        "",
        ", blinking twice a second",
        ", blinking once a second",
        ", blinking every two seconds",
    ];
    let mut out: Vec<Value> = vec![];
    let (mut clock, mut lit, mut shown) = (false, false, false);
    for t in txs.iter().filter(|t| t.addr == addr && t.ack) {
        let Some((&c, data)) = t.bytes.split_first() else {
            continue;
        };
        if t.read == Some(true) {
            let text = format!("read: {}", spaced(&t.bytes));
            out.push(json!({"s": t.s, "e": t.e, "read": "keys", "value": hex(&t.bytes), "text": text}));
            continue;
        }
        if c < 0x10 && data.len() <= 16 {
            // (alone: where the reading after it begins)
            if data.is_empty() {
                continue;
            }
            shown = true;
            let text = match digits(data).filter(|_| c == 0) {
                Some(d) => format!("\"{d}\""),
                None if data.len() > 1 && data.iter().all(|x| *x == 0) => "clear".into(),
                None => format!("show: {}", spaced(data)),
            };
            out.push(json!({"s": t.s, "e": t.e, "write": "display", "value": hex(data), "text": text}));
            continue;
        }
        if !data.is_empty() {
            return Err(false);
        }
        let on = c & 1 != 0;
        let text = match c {
            0x20 | 0x21 => {
                clock |= on;
                (if on { "clock on" } else { "standby" }).into()
            }
            0x80..=0x87 => {
                lit |= on;
                if on {
                    format!("display on{}", BLINKS[c as usize >> 1 & 3])
                } else {
                    "display off".into()
                }
            }
            0xE0..=0xEF => format!("brightness {}/16", (c & 15) + 1),
            0xA0..=0xA3 => (if on { "interrupt pin" } else { "row pin" }).into(),
            0x40 => "keys".into(),
            0x60 => "interrupts?".to_string(),
            _ => return Err(false),
        };
        out.push(json!({"s": t.s, "e": t.e, "command": text, "text": text}));
    }
    if !(clock && lit && shown) {
        return Err(!out.is_empty());
    }
    let evidence = vec![("known_commands", json!(out.len())), ("unknown_commands", json!(0))];
    found(device, addr, evidence, out)
}
