//! An ADS1115 or an ADS1015 (a converter of four voltages) on I2C, read from its transactions (Python's
//! `_engine/ads1115.py`): what it is told to measure, and the volts of it, which its range before them gives.

use serde_json::{Value, json};

use crate::devices::{Match, Tx, spaced};

const RANGES: [f64; 8] = [6.144, 4.096, 2.048, 1.024, 0.512, 0.256, 0.256, 0.256]; // volts, full scale
const INPUTS: [&str; 8] = [
    "AIN0 - AIN1",
    "AIN0 - AIN3",
    "AIN1 - AIN3",
    "AIN2 - AIN3",
    "AIN0",
    "AIN1",
    "AIN2",
    "AIN3",
];
const REGISTERS: [&str; 4] = ["conversion", "config", "low threshold", "high threshold"];
const NO_ALERT: u16 = 3; // the configuration's lowest bits, as nearly every program leaves them; other chips' are not

/// The input and the full scale that a configuration chooses.
pub(crate) fn chosen(conf: u16) -> (&'static str, f64) {
    (INPUTS[conf as usize >> 12 & 7], RANGES[conf as usize >> 9 & 7])
}

/// One address's transactions, where they work such a converter.
pub(crate) fn read(device: &str, addr: i64, txs: &[Tx]) -> Option<Match> {
    let mut out: Vec<Value> = vec![];
    let (mut at, mut conf) = (None::<usize>, None::<u16>);
    let (mut set_up, mut results) = (0, 0);
    for t in txs.iter().filter(|t| t.addr == addr && t.ack && !t.bytes.is_empty()) {
        let hex = |b: &[u8]| crate::pulse::hex(b);
        if t.read == Some(false) {
            let (&reg, b) = t.bytes.split_first()?;
            let name = REGISTERS.get(reg as usize)?;
            at = Some(reg as usize);
            // (four registers of two bytes, and the result is not written)
            let &[a, z] = b else {
                if b.is_empty() {
                    continue;
                }
                return None;
            };
            let v = u16::from_be_bytes([a, z]);
            let text = match reg {
                0 => return None,
                1 => {
                    if v & NO_ALERT != NO_ALERT {
                        return None;
                    }
                    (conf, set_up) = (Some(v), set_up + 1);
                    let again = if v & 0x100 != 0 { "" } else { ", again and again" };
                    let (of, range) = chosen(v);
                    format!("measure {of}, \u{b1}{range:.3} V{again}")
                }
                _ => format!("write {name}: {}", spaced(b)),
            };
            out.push(json!({"s": t.s, "e": t.e, "write": name, "value": hex(b), "text": text}));
            continue;
        }
        let Some(at) = at.filter(|_| t.read == Some(true)) else {
            continue;
        };
        let &[a, z] = &t.bytes[..] else { return None };
        let v = u16::from_be_bytes([a, z]);
        let mut m = json!({"s": t.s, "e": t.e, "read": REGISTERS[at], "value": hex(&t.bytes),
                           "text": format!("read {}: {}", REGISTERS[at], spaced(&t.bytes))});
        if at == 1 {
            conf = Some(v);
            m["text"] = (if v & 0x8000 != 0 { "ready" } else { "measuring" }).into();
        } else if at == 0 {
            results += 1;
            if let Some((of, range)) = conf.map(chosen) {
                let shown = format!("{:.5}", v as i16 as f64 * range / 32768.0);
                m["values"] = json!([{"name": of, "value": shown.parse::<f64>().ok(), "unit": "V"}]);
                m["text"] = format!("{of} {shown} V").into();
            }
        }
        out.push(m);
    }
    (set_up > 0 && results > 0).then(|| Match {
        device: device.into(),
        level: "consistent",
        evidence: crate::pulse::obj(vec![
            ("set_up", json!(set_up)),
            ("results", json!(results)),
            ("address", json!(addr)),
        ]),
        messages: out,
    })
}
