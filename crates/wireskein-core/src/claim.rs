//! A claim in the analysis format (docs/analysis-format.md §3): what an engine says a set of lines carries.

use serde::Serialize;
use serde_json::value::RawValue;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize)]
pub struct Claim {
    pub protocol: String,
    /// role -> line
    pub roles: BTreeMap<String, String>,
    /// "confirmed", "likely" or "ambiguous"
    pub verdict: String,
    pub score: f64,
    pub margin: f64,
    pub params: Map<String, Value>,
    pub evidence: Map<String, Value>,
    /// the layers as JSON, written once for the claim (a capture's characters are millions: no tree of values)
    pub layers: Box<RawValue>,
    /// the score before rounding, as the upper stage raises it
    #[serde(skip)]
    pub total: f64,
    /// another reading on some of its lines was in the best set without it (the verdict's rule over a rival)
    #[serde(skip)]
    pub rival: bool,
    /// one target of a bus of several (its bus read above it as a whole, not alone): the bus's name ("spi:CLK"),
    /// told with the claim (the claims of one bus share its lines)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bus: Option<String>,
}

/// Layers written as JSON text.
pub fn raw(json: String) -> Box<RawValue> {
    RawValue::from_string(json).expect("layers are written as JSON")
}

/// A JSON object's members in their order, each as its text.
struct Members(Vec<(String, Box<RawValue>)>);

impl<'de> serde::Deserialize<'de> for Members {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> serde::de::Visitor<'de> for V {
            type Value = Members;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("an object")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut m: A) -> Result<Members, A::Error> {
                let mut out = vec![];
                while let Some((k, v)) = m.next_entry::<String, Box<RawValue>>()? {
                    out.push((k, v));
                }
                Ok(Members(out))
            }
        }
        d.deserialize_map(V)
    }
}

/// An SPI reading's layers with each word least significant bit first (a hint's `bit_order`, Python's export of a
/// reading whose params say so): its words' values (of `word` bits) and its transfers' bytes on the data lines (each
/// word's, where a word is whole bytes; else as on the wire), bit for bit the other way round; the members in their
/// order, the others as they are.
pub fn lsb_first(layers: &RawValue, data: &[String], word: usize) -> Box<RawValue> {
    let Ok(Members(ms)) = serde_json::from_str::<Members>(layers.get()) else {
        return layers.to_owned();
    };
    let rev_word = |v: u64| {
        if word == 0 || word > 64 {
            v
        } else {
            v.reverse_bits() >> (64 - word)
        }
    };
    let mut parts = vec![];
    for (k, v) in ms {
        // (each row's members in their order too: a word's value, a transfer's bytes on each data line)
        let rows = |f: &dyn Fn(&str, &RawValue) -> Option<String>| -> String {
            let ts: Vec<Members> = serde_json::from_str(v.get()).unwrap_or_default();
            let rows: Vec<String> = ts
                .into_iter()
                .map(|Members(t)| {
                    let fields: Vec<String> = t
                        .into_iter()
                        .map(|(key, x)| {
                            let val = f(&key, &x).unwrap_or_else(|| x.get().to_string());
                            format!("{}:{val}", serde_json::to_string(&key).unwrap_or_default())
                        })
                        .collect();
                    format!("{{{}}}", fields.join(","))
                })
                .collect();
            format!("[{}]", rows.join(","))
        };
        let text = match k.as_str() {
            "words" => rows(&|key, x| {
                let n = (key == "value").then(|| x.get().parse::<u64>().ok()).flatten()?;
                Some(rev_word(n).to_string())
            }),
            "transfers" => rows(&|key, x| {
                if !data.iter().any(|d| d == key) {
                    return None;
                }
                if !word.is_multiple_of(8) {
                    return None;
                }
                let hex = serde_json::from_str::<String>(x.get()).ok()?;
                let bytes: Vec<u8> = (0..hex.len() / 2)
                    .filter_map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok())
                    .collect();
                // (each word's bytes the other way round, each byte's bits too; a part word at the end as it is)
                let mut out = String::new();
                for c in bytes.chunks(word / 8) {
                    if c.len() == word / 8 {
                        c.iter()
                            .rev()
                            .for_each(|b| out.push_str(&format!("{:02x}", b.reverse_bits())));
                    } else {
                        c.iter().for_each(|b| out.push_str(&format!("{b:02x}")));
                    }
                }
                serde_json::to_string(&out).ok()
            }),
            _ => v.get().to_string(),
        };
        parts.push(format!("{}:{text}", serde_json::to_string(&k).unwrap_or_default()));
    }
    raw(format!("{{{}}}", parts.join(",")))
}

/// Words of nine bits as a display on three wires means them (Python's `export.first_bit_dc`): the first of them tells
/// a command (0) from data (`dc`), the others are the byte; a transfer's bytes on its line, and `dc` 00 or ff beside
/// each, as a line of its own gives it. The other layers as they are.
pub fn first_bit_dc(layers: &RawValue) -> Box<RawValue> {
    let Ok(Members(mut ms)) = serde_json::from_str::<Members>(layers.get()) else {
        return layers.to_owned();
    };
    type Rows = Vec<serde_json::Map<String, serde_json::Value>>;
    let rows = |k: &str| -> Rows {
        let of = ms.iter().find(|m| m.0 == k);
        of.and_then(|m| serde_json::from_str(m.1.get()).ok())
            .unwrap_or_default()
    };
    let (mut words, mut transfers) = (rows("words"), rows("transfers"));
    for w in words.iter_mut() {
        let v = w["value"].as_u64().unwrap_or(0);
        w.insert("value".into(), (v & 0xff).into());
        w.insert("dc".into(), (v >> 8).into());
    }
    let mut i = 0;
    for t in transfers.iter_mut() {
        let (mut sent, mut dc) = (String::new(), String::new());
        while let Some(w) = words.get(i).filter(|w| w["s"].as_i64() <= t["e"].as_i64()) {
            sent.push_str(&format!("{:02x}", w["value"].as_u64().unwrap_or(0)));
            dc.push_str(if w["dc"] == 0 { "00" } else { "ff" });
            i += 1;
        }
        for (_, v) in t.iter_mut().filter(|(_, v)| v.is_string()) {
            *v = sent.clone().into();
        }
        t.insert("dc".into(), dc.into());
    }
    for (k, v) in ms.iter_mut() {
        let rows = match k.as_str() {
            "words" => &words,
            "transfers" => &transfers,
            _ => continue,
        };
        *v = raw(serde_json::to_string(rows).unwrap_or_default());
    }
    let parts: Vec<String> = (ms.iter())
        .map(|(k, v)| format!("{}:{}", serde_json::to_string(k).unwrap_or_default(), v.get()))
        .collect();
    raw(format!("{{{}}}", parts.join(",")))
}

pub const I2C_TEN_BIT: u64 = 0b11110; // an address byte's high five bits naming a 10-bit address

/// An I2C reading's layers with 10-bit addresses (a hint's `addr_bits`: 10; Python's `export.ten_bit`): a write whose
/// address byte is 11110xx0 takes its first byte for the address's low eight (`addr` the ten bits, `addr_ack` both
/// acknowledged, `bytes` and `acks` after it); a read whose address byte is 11110xx1 at a repeated START just after
/// such a write of the same high bits reads from that address. Each so read has `addr_bits`: 10 (last); the others
/// (7-bit addresses on the same bus) and the other layers as they are, the members in their order.
pub fn i2c_ten_bit(layers: &RawValue) -> Box<RawValue> {
    let Ok(Members(ms)) = serde_json::from_str::<Members>(layers.get()) else {
        return layers.to_owned();
    };
    let mut parts = vec![];
    for (k, v) in ms {
        let text = if k == "transactions" {
            let txs: Vec<Members> = serde_json::from_str(v.get()).unwrap_or_default();
            let mut rows = vec![];
            let mut last: Option<u64> = None;
            for Members(mut t) in txs {
                let get = |t: &[(String, Box<RawValue>)], key: &str| -> Option<Value> {
                    t.iter()
                        .find(|(x, _)| x == key)
                        .and_then(|(_, v)| serde_json::from_str(v.get()).ok())
                };
                let set = |t: &mut Vec<(String, Box<RawValue>)>, key: &str, val: Value| {
                    let r = raw(val.to_string());
                    match t.iter_mut().find(|(x, _)| x == key) {
                        Some(m) => m.1 = r,
                        None => t.push((key.to_string(), r)),
                    }
                };
                let prev = last.take();
                let addr = get(&t, "addr").and_then(|a| a.as_u64());
                if let Some(a) = addr.filter(|a| a >> 2 == I2C_TEN_BIT) {
                    let hi = a & 3;
                    let rw = get(&t, "rw");
                    let bytes = get(&t, "bytes")
                        .and_then(|b| b.as_str().map(String::from))
                        .unwrap_or_default();
                    if rw == Some(json!("write")) && bytes.len() >= 2 {
                        let lo = u64::from_str_radix(&bytes[..2], 16).unwrap_or(0);
                        let acks: Vec<Value> = get(&t, "acks").and_then(|a| a.as_array().cloned()).unwrap_or_default();
                        let ack = get(&t, "addr_ack") == Some(json!(true)) && acks.first() == Some(&json!(true));
                        let ten = hi << 8 | lo;
                        set(&mut t, "addr", json!(ten));
                        set(&mut t, "addr_ack", json!(ack));
                        set(&mut t, "bytes", json!(bytes[2..]));
                        set(&mut t, "acks", json!(acks.get(1..).unwrap_or_default()));
                        set(&mut t, "addr_bits", json!(10));
                        last = Some(ten);
                    } else if rw == Some(json!("read"))
                        && get(&t, "start_cond") == Some(json!("Sr"))
                        && let Some(p) = prev.filter(|p| p >> 8 == hi)
                    {
                        set(&mut t, "addr", json!(p));
                        set(&mut t, "addr_bits", json!(10));
                    }
                }
                let fields: Vec<String> = t
                    .iter()
                    .map(|(key, x)| format!("{}:{}", serde_json::to_string(key).unwrap_or_default(), x.get()))
                    .collect();
                rows.push(format!("{{{}}}", fields.join(",")));
            }
            format!("[{}]", rows.join(","))
        } else {
            v.get().to_string()
        };
        parts.push(format!("{}:{text}", serde_json::to_string(&k).unwrap_or_default()));
    }
    raw(format!("{{{}}}", parts.join(",")))
}

/// Claims as the JSON the analysis format has.
pub fn to_json(claims: &[Claim]) -> String {
    serde_json::to_string(claims).expect("claims are plain data")
}
