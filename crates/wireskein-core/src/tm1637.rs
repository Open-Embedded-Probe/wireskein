//! A TM1637 (Titan Micro; the four digit clock displays) read from an I2C reading of its two wires (Python's
//! `_engine/tm1637.py`). It frames as I2C does - a start, bytes each acknowledged by the chip, a stop - but has no
//! address, and sends each byte its lowest bit first: an I2C reader takes its command 0x40 for a write to 0x01, and
//! 0xC0 with the digits for a read of 0x01.

use serde_json::{Map, Value, json};

use crate::devices::{Match, Tx};

const DIGITS: u8 = 6;

/// A digit's segments (bit 0: a, the top one, ... bit 6: g, the middle one) as a character.
fn character(segments: u8) -> char {
    match segments & 0x7F {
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
        0x77 => 'A',
        0x7C => 'b',
        0x39 => 'C',
        0x5E => 'd',
        0x79 => 'E',
        0x71 => 'F',
        0x40 => '-',
        0x08 => '_',
        0x63 => '\u{b0}',
        0x76 => 'H',
        0x38 => 'L',
        0x54 => 'n',
        0x5C => 'o',
        0x73 => 'P',
        0x50 => 'r',
        0x78 => 't',
        0x3E => 'U',
        _ => '?',
    }
}

/// What the digits show; a digit's eighth segment is its point (a clock's: the colon after its second digit).
pub(crate) fn shown(digits: &[u8]) -> String {
    let mut t = String::new();
    for d in digits {
        t.push(character(*d));
        if d & 0x80 != 0 {
            t.push('.');
        }
    }
    t
}

/// What one transaction asks of the chip; None: nothing it knows.
fn message(t: &Tx) -> Option<Map<String, Value>> {
    let first = u8::try_from(t.addr << 1 | i64::from(t.read?)).ok()?.reverse_bits();
    let data: Vec<u8> = t.bytes.iter().map(|b| b.reverse_bits()).collect();
    let hex: String = data.iter().map(|b| format!("{b:02x}")).collect();
    let m = match (first, data.len()) {
        (0x40, 0) => json!({"command": "WRITE", "text": "write digits"}),
        (0x44, 0) => json!({"command": "WRITE", "text": "write one digit"}),
        (0x42 | 0x46, 1) => {
            let text = if data[0] == 0xFF {
                "keys: none".to_string()
            } else {
                format!("keys: 0x{hex}")
            };
            json!({"command": "KEYS", "bytes": hex, "text": text})
        }
        (0xC0..=0xC5, 1..) if data.len() <= usize::from(DIGITS - (first - 0xC0)) => {
            let at = first - 0xC0 + 1;
            json!({"command": "DIGITS", "digit": at, "bytes": hex, "text": match at {
                1 => format!("\"{}\"", shown(&data)),
                _ => format!("\"{}\" from digit {at}", shown(&data)),
            }})
        }
        (0x80..=0x87, 0) => json!({"command": "OFF", "text": "display off"}),
        (0x88..=0x8F, 0) => {
            let b = first - 0x88 + 1;
            json!({"command": "ON", "brightness": b, "text": format!("brightness {b}/8")})
        }
        _ => return None,
    };
    let mut m = m.as_object()?.clone();
    m.insert("s".into(), t.s.clone());
    m.insert("e".into(), t.e.clone());
    Some(m)
}

/// The chip, where every transaction is a command of its and digits are written after the command that says so.
pub(crate) fn read(device: &str, txs: &[Tx]) -> Option<Match> {
    let messages: Vec<Map<String, Value>> = txs.iter().map(message).collect::<Option<_>>()?;
    let is = |m: &Map<String, Value>, c: &str| m["command"] == c;
    if !messages.windows(2).any(|w| is(&w[0], "WRITE") && is(&w[1], "DIGITS")) {
        return None;
    }
    Some(Match {
        device: device.into(),
        level: "identified",
        evidence: json!({"known_commands": messages.len(), "unknown_commands": 0})
            .as_object()?
            .clone(),
        messages: messages.into_iter().map(Value::Object).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A transaction of the chip's bytes, as an I2C reader reads it.
    fn tx(bytes: &[u8]) -> Tx {
        let b: Vec<u8> = bytes.iter().map(|b| b.reverse_bits()).collect();
        Tx {
            s: json!(0),
            e: json!(9),
            addr: i64::from(b[0] >> 1),
            read: Some(b[0] & 1 == 1),
            ack: true,
            bytes: b[1..].to_vec(),
        }
    }

    #[test]
    fn a_clock_s_digits_are_read() {
        let txs = [
            tx(&[0x40]),
            tx(&[0xC0, 0x06, 0xDB, 0x4F, 0x66]),
            tx(&[0x8F]),
            tx(&[0x44]),
            tx(&[0xC3, 0x40]),
            tx(&[0x80]),
            tx(&[0x42, 0xF7]),
        ];
        let m = read("TM1637", &txs).unwrap();
        let texts: Vec<&str> = m.messages.iter().map(|m| m["text"].as_str().unwrap()).collect();
        assert_eq!(
            texts,
            [
                "write digits",
                "\"12.34\"",
                "brightness 8/8",
                "write one digit",
                "\"-\" from digit 4",
                "display off",
                "keys: 0xf7"
            ]
        );
        assert_eq!(m.messages[1]["bytes"], "06db4f66");
    }

    #[test]
    fn an_i2c_bus_is_none() {
        // a sensor's register written, then read; the chip's own commands with another's transaction among them; more
        // digits than there are
        let i2c = |addr: i64, read: bool, bytes: &[u8]| Tx {
            s: json!(0),
            e: json!(9),
            addr,
            read: Some(read),
            ack: true,
            bytes: bytes.to_vec(),
        };
        assert!(read("TM1637", &[i2c(0x48, false, &[0]), i2c(0x48, true, &[0x19, 0x80])]).is_none());
        let mut txs = vec![tx(&[0x40]), tx(&[0xC0, 0x3F])];
        assert!(read("TM1637", &txs).is_some());
        txs.push(i2c(0x48, false, &[0]));
        assert!(read("TM1637", &txs).is_none());
        assert!(read("TM1637", &[tx(&[0x40]), tx(&[0xC4, 1, 2, 3])]).is_none());
        assert!(read("TM1637", &[tx(&[0x8F]), tx(&[0x40])]).is_none());
    }
}
