//! A claim in the analysis format (docs/analysis-format.md §3): what an engine says a set of lines carries.

use serde::Serialize;
use serde_json::value::RawValue;
use serde_json::{Map, Value};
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
/// reading whose params say so): its words' values and its transfers' bytes on the data lines, bit for bit the other
/// way round; the members in their order, the others as they are.
pub fn lsb_first(layers: &RawValue, data: &[String]) -> Box<RawValue> {
    let Ok(Members(ms)) = serde_json::from_str::<Members>(layers.get()) else {
        return layers.to_owned();
    };
    let rev = |b: u8| b.reverse_bits();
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
                Some(rev((n & 0xFF) as u8).to_string())
            }),
            "transfers" => rows(&|key, x| {
                if !data.iter().any(|d| d == key) {
                    return None;
                }
                let hex = serde_json::from_str::<String>(x.get()).ok()?;
                let bytes: String = (0..hex.len() / 2)
                    .filter_map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok())
                    .map(|b| format!("{:02x}", rev(b)))
                    .collect();
                serde_json::to_string(&bytes).ok()
            }),
            _ => v.get().to_string(),
        };
        parts.push(format!("{}:{text}", serde_json::to_string(&k).unwrap_or_default()));
    }
    raw(format!("{{{}}}", parts.join(",")))
}

/// Claims as the JSON the analysis format has.
pub fn to_json(claims: &[Claim]) -> String {
    serde_json::to_string(claims).expect("claims are plain data")
}
