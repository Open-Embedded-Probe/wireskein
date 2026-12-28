//! The protocols a decode can be asked for by hand (the manual way: lines, a protocol and its settings chosen), as
//! a form needs them: each protocol's roles and the settings it takes.
//!
//! The names and roles come from WireSkein's one ledger of protocol names (`src/wireskein/registry.toml`, docs/
//! extending.md §2): its buses (`kind = "bus"`), their roles ("name+" one or more, "name?" may be absent, a list of
//! lists for alternative sets). The settings are those a decode spec's `params` passes on (docs/analysis-format.md
//! §2: `baud`, `data_bits`, `parity`, `stop_bits` and `idle` for UART, `mode`, `cs_active` and `bit_order` for SPI,
//! `freq_hz` for I2C, `bitrate` for CAN; as a hint, analysis-format §4.1), and every bus's `idle_s`.
//! A frontend builds its form from [`protocols`] and sends the bus as `Command::AddManualBus`; [`check`] tells what
//! is missing before it is sent.

use serde_json::{Map, Value};
use std::sync::OnceLock;

/// The ledger, read at build time.
const REGISTRY: &str = include_str!("../../../src/wireskein/registry.toml");

/// A role of a protocol's lines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Role {
    pub name: String,
    /// one or more lines (name0, name1, ...)
    pub many: bool,
    /// may be absent
    pub optional: bool,
}

/// What a setting takes.
#[derive(Clone, Debug, PartialEq)]
pub enum SettingKind {
    /// a whole number in [min, max]
    Int { min: i64, max: i64 },
    /// a number in [min, max]
    Float { min: f64, max: f64 },
    /// one of these values (as the spec writes them)
    Choice(Vec<Value>),
}

/// A setting of a protocol (a key of its `params`, or the bus's `idle_s`).
#[derive(Clone, Debug, PartialEq)]
pub struct Setting {
    pub key: &'static str,
    pub kind: SettingKind,
    /// what it is, English and Japanese
    pub en: &'static str,
    pub ja: &'static str,
}

impl Setting {
    pub fn label(&self, lang: crate::Lang) -> &'static str {
        lang.pick(&format!("setting.{}", self.key), self.en, self.ja)
    }
}

/// A protocol a bus can be decoded as.
#[derive(Clone, Debug, PartialEq)]
pub struct Protocol {
    pub name: String,
    /// its sets of roles (most have one; JTAG has its four lines or cJTAG's two)
    pub role_sets: Vec<Vec<Role>>,
    pub settings: Vec<Setting>,
}

fn role(s: &str) -> Role {
    let (name, many, optional) = if let Some(n) = s.strip_suffix('+') {
        (n, true, false)
    } else if let Some(n) = s.strip_suffix('?') {
        (n, false, true)
    } else {
        (s, false, false)
    };
    Role {
        name: name.into(),
        many,
        optional,
    }
}

fn settings_of(protocol: &str) -> Vec<Setting> {
    let mut out = match protocol {
        "uart" => vec![
            Setting {
                key: "baud",
                kind: SettingKind::Int {
                    min: 1,
                    max: 1_000_000_000,
                },
                en: "Baud rate (empty: read from the line)",
                ja: "ボーレート（空欄: 信号から推定）",
            },
            Setting {
                key: "data_bits",
                kind: SettingKind::Choice((5..=9).map(Value::from).collect()),
                en: "Data bits (empty: read from the line)",
                ja: "データビット数（空欄: 信号から推定）",
            },
            Setting {
                key: "parity",
                kind: SettingKind::Choice(["none", "even", "odd"].into_iter().map(Value::from).collect()),
                en: "Parity (empty: read from the line)",
                ja: "パリティ（空欄: 信号から推定）",
            },
            Setting {
                key: "stop_bits",
                kind: SettingKind::Choice(vec![Value::from(1), Value::from(1.5), Value::from(2)]),
                en: "Stop bits",
                ja: "ストップビット",
            },
            Setting {
                key: "idle",
                kind: SettingKind::Choice(vec![Value::from(1), Value::from(0)]),
                en: "Idle level (0: inverted; empty: read from the line)",
                ja: "アイドルレベル（0: 反転。空欄: 信号から推定）",
            },
        ],
        "can" => vec![Setting {
            key: "bitrate",
            kind: SettingKind::Float { min: 1.0, max: 1e8 },
            en: "Bit rate, bit/s (empty: read from the line)",
            ja: "ビットレート bit/s（空欄: 信号から推定）",
        }],
        "spi" => vec![
            Setting {
                key: "mode",
                kind: SettingKind::Choice((0..4).map(Value::from).collect()),
                en: "Mode (empty: read from the lines)",
                ja: "モード（空欄: 信号から推定）",
            },
            Setting {
                key: "cs_active",
                kind: SettingKind::Choice(vec![Value::from(0), Value::from(1)]),
                en: "CS active level",
                ja: "CS のアクティブレベル",
            },
            Setting {
                key: "bit_order",
                kind: SettingKind::Choice(vec![Value::from("msb"), Value::from("lsb")]),
                en: "Bit order",
                ja: "ビット順",
            },
            Setting {
                key: "word_bits",
                kind: SettingKind::Int { min: 2, max: 64 },
                en: "Bits a word (empty: 8)",
                ja: "ワードのビット数（空欄: 8）",
            },
            Setting {
                key: "freq_hz",
                kind: SettingKind::Float { min: 1.0, max: 1e10 },
                en: "Clock rate, Hz (empty: measured; too fast for the rate: said undersampled)",
                ja: "クロック周波数 Hz（空欄: 測定。レートに対して速すぎれば undersampled として言う）",
            },
        ],
        "parallel" => vec![
            Setting {
                key: "sample_edge",
                kind: SettingKind::Choice(vec![Value::from("rise"), Value::from("fall")]),
                en: "Edge the words are taken on (empty: rise)",
                ja: "値を取り込むエッジ（空欄: rise）",
            },
            Setting {
                key: "en_active",
                kind: SettingKind::Choice(vec![Value::from(1), Value::from(0)]),
                en: "Level of en while the words are good (empty: 1)",
                ja: "値が有効な間の en のレベル（空欄: 1）",
            },
        ],
        "i2c" => vec![
            Setting {
                key: "freq_hz",
                kind: SettingKind::Float { min: 1.0, max: 1e8 },
                en: "SCL rate, Hz (empty: measured)",
                ja: "SCL 周波数 Hz（空欄: 測定）",
            },
            Setting {
                key: "addr_bits",
                kind: SettingKind::Choice(vec![Value::from(7), Value::from(10)]),
                en: "Address bits (10: 10-bit addresses read)",
                ja: "アドレスのビット数（10: 10 ビットアドレスとして読む）",
            },
        ],
        _ => vec![],
    };
    out.push(Setting {
        key: "idle_s",
        kind: SettingKind::Float { min: 0.0, max: 1e6 },
        en: "Idle that splits bursts, s (empty: 16 bit times)",
        ja: "バーストを区切るアイドル時間、秒（空欄: 16 ビット分）",
    });
    out
}

/// A clocked bus's roles as a decode spec names them where they differ from a claim's (the decode reads SPI's
/// data lines by `mosi` / `miso` to choose the sampling edge; a claim names them so where their direction is told,
/// else numbers them data0, data1, ...).
fn decode_roles(protocol: &str) -> Option<Vec<Vec<Role>>> {
    let r = |s: &[&str]| s.iter().map(|x| role(x)).collect::<Vec<_>>();
    match protocol {
        "spi" | "sync_unknown" => Some(vec![
            r(&["clk", "mosi", "miso?", "cs?", "dc?"]),
            r(&["clk", "miso", "cs?"]),
        ]),
        // (several chips on one clock, up to a scale's four corners)
        "hx711" => Some(vec![
            r(&["clk", "data"]),
            r(&["clk", "data0", "data1", "data2?", "data3?"]),
        ]),
        _ => None,
    }
}

fn parse() -> Vec<Protocol> {
    let doc: toml::Table = toml::from_str(REGISTRY).unwrap_or_default();
    let Some(ps) = doc.get("protocols").and_then(|p| p.as_table()) else {
        return vec![];
    };
    let mut out = vec![];
    for (name, p) in ps {
        if p.get("kind").and_then(|k| k.as_str()) != Some("bus") {
            continue;
        }
        let Some(roles) = p.get("roles").and_then(|r| r.as_array()) else {
            continue;
        };
        let strs = |a: &[toml::Value]| a.iter().filter_map(|x| x.as_str()).map(role).collect::<Vec<_>>();
        let role_sets = if let Some(sets) = decode_roles(name) {
            sets
        } else if roles.iter().all(|r| r.is_array()) {
            roles.iter().filter_map(|r| r.as_array()).map(|a| strs(a)).collect()
        } else {
            vec![strs(roles)]
        };
        out.push(Protocol {
            name: name.clone(),
            role_sets,
            settings: settings_of(name),
        });
    }
    // the common ones first, then by name
    let rank = |n: &str| ["i2c", "spi", "uart"].iter().position(|x| *x == n).unwrap_or(9);
    out.sort_by(|a, b| rank(&a.name).cmp(&rank(&b.name)).then(a.name.cmp(&b.name)));
    out
}

/// The ledger's entry of a protocol, a bus or an upper one.
fn ledger(name: &str) -> Option<toml::Value> {
    let doc: toml::Table = toml::from_str(REGISTRY).ok()?;
    doc.get("protocols")?.get(name).cloned()
}

/// A protocol's sets of roles as the ledger writes them (a claim's names; `protocols` has a decode's); none for a
/// protocol it does not have.
pub fn ledger_roles(name: &str) -> Vec<Vec<Role>> {
    let p = ledger(name);
    let Some(roles) = p.as_ref().and_then(|p| p.get("roles")).and_then(|r| r.as_array()) else {
        return vec![];
    };
    let strs = |a: &[toml::Value]| a.iter().filter_map(|x| x.as_str()).map(role).collect::<Vec<_>>();
    if roles.iter().all(|r| r.is_array()) {
        roles.iter().filter_map(|r| r.as_array()).map(|a| strs(a)).collect()
    } else {
        vec![strs(roles)]
    }
}

/// The layers a protocol can have: its own, then those of the protocols read from it; None for no protocol of the
/// ledger.
pub fn layers(name: &str) -> Option<Vec<String>> {
    let doc: toml::Table = toml::from_str(REGISTRY).unwrap_or_default();
    let all = doc.get("protocols")?.as_table()?;
    let strs = |p: &toml::Value, k: &str| -> Vec<String> {
        let a = p.get(k).and_then(|x| x.as_array());
        a.into_iter()
            .flatten()
            .filter_map(|x| x.as_str().map(String::from))
            .collect()
    };
    let mut out = strs(all.get(name)?, "layers");
    for p in all.values().filter(|p| strs(p, "over").iter().any(|o| o == name)) {
        for l in strs(p, "layers") {
            if !out.contains(&l) {
                out.push(l);
            }
        }
    }
    Some(out)
}

/// The buses an upper protocol is read from (`modbus_rtu`: uart); none for a bus, or for no protocol of the ledger.
pub fn over(name: &str) -> Vec<String> {
    let doc: toml::Table = toml::from_str(REGISTRY).unwrap_or_default();
    let over = doc
        .get("protocols")
        .and_then(|p| p.get(name))
        .and_then(|p| p.get("over"));
    over.and_then(|o| o.as_array())
        .into_iter()
        .flatten()
        .filter_map(|x| x.as_str().map(String::from))
        .collect()
}

/// Every protocol a bus can be decoded as (the ledger's buses), the common ones first.
pub fn protocols() -> &'static [Protocol] {
    static P: OnceLock<Vec<Protocol>> = OnceLock::new();
    P.get_or_init(parse)
}

/// The settings' keys with their English, once each (a catalogue's `setting.<key>`; a key means the same on every
/// bus that has it).
pub fn setting_texts() -> Vec<(&'static str, &'static str)> {
    let mut out: Vec<(&'static str, &'static str)> = Vec::new();
    for s in protocols().iter().flat_map(|p| &p.settings) {
        if !out.iter().any(|(k, _)| *k == s.key) {
            out.push((s.key, s.en));
        }
    }
    out
}

/// A protocol by its name.
pub fn protocol(name: &str) -> Option<&'static Protocol> {
    protocols().iter().find(|p| p.name == name)
}

/// A bus asked for by hand: its protocol, each role's line (a role of many lines as name0, name1, ...), its
/// settings.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct ManualBus {
    pub protocol: String,
    pub pins: Vec<(String, String)>,
    /// its settings (`idle_s` among them, put on the bus rather than its params)
    pub params: Map<String, Value>,
}

/// What is wrong with a bus asked for (None: it can be decoded): an unknown protocol, a role it has not, a required
/// role without a line, a line the recording has not, a setting out of its range.
pub fn check(bus: &ManualBus, lines: &[String]) -> Option<String> {
    let Some(p) = protocol(&bus.protocol) else {
        return Some(format!("no protocol {}", bus.protocol));
    };
    for (_, line) in &bus.pins {
        if !lines.contains(line) {
            return Some(format!("no line {line}"));
        }
    }
    let base = |r: &str| r.trim_end_matches(|c: char| c.is_ascii_digit()).to_string();
    let fits = |set: &Vec<Role>| {
        let given_ok = bus.pins.iter().all(|(r, _)| {
            set.iter()
                .any(|x| x.name == *r || x.many && base(r) == x.name && r.len() > x.name.len())
        });
        let required_ok = set.iter().filter(|x| !x.optional).all(|x| {
            bus.pins
                .iter()
                .any(|(r, _)| *r == x.name || x.many && base(r) == x.name)
        });
        given_ok && required_ok
    };
    if bus.pins.is_empty() || !p.role_sets.iter().any(fits) {
        let sets: Vec<String> = p
            .role_sets
            .iter()
            .map(|s| {
                s.iter()
                    .map(|r| {
                        format!(
                            "{}{}",
                            r.name,
                            if r.many {
                                "+"
                            } else if r.optional {
                                "?"
                            } else {
                                ""
                            }
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .collect();
        return Some(format!("{} takes the roles {}", p.name, sets.join(" / ")));
    }
    for (k, v) in &bus.params {
        let Some(s) = p.settings.iter().find(|s| s.key == k) else {
            return Some(format!("{} has no setting {k}", p.name));
        };
        let ok = match &s.kind {
            SettingKind::Int { min, max } => v.as_i64().is_some_and(|x| (*min..=*max).contains(&x)),
            SettingKind::Float { min, max } => v.as_f64().is_some_and(|x| x >= *min && x <= *max),
            SettingKind::Choice(c) => c.contains(v),
        };
        if !ok {
            return Some(format!("{k}: {v} is not taken"));
        }
    }
    None
}

/// The decode spec of buses asked for by hand (docs/analysis-format.md §2).
pub fn spec(buses: &[ManualBus]) -> Value {
    let bs: Vec<Value> = buses
        .iter()
        .map(|b| {
            let mut params = b.params.clone();
            let idle = params.remove("idle_s");
            let mut o = Map::new();
            o.insert("protocol".into(), Value::from(b.protocol.as_str()));
            o.insert(
                "pins".into(),
                Value::Object(
                    b.pins
                        .iter()
                        .map(|(r, l)| (r.clone(), Value::from(l.as_str())))
                        .collect(),
                ),
            );
            o.insert("params".into(), Value::Object(params));
            if let Some(i) = idle {
                o.insert("idle_s".into(), i);
            }
            Value::Object(o)
        })
        .collect();
    serde_json::json!({ "buses": bs })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bus(p: &str, pins: &[(&str, &str)], params: Value) -> ManualBus {
        ManualBus {
            protocol: p.into(),
            pins: pins.iter().map(|(r, l)| (r.to_string(), l.to_string())).collect(),
            params: params.as_object().cloned().unwrap_or_default(),
        }
    }

    #[test]
    fn the_ledger_s_buses_with_roles_and_settings() {
        let ps = protocols();
        assert_eq!(ps[0].name, "i2c");
        assert!(ps.len() > 20);
        assert!(ps.iter().all(|p| p.name != "nmea"), "upper readings are not buses");
        let spi = protocol("spi").unwrap();
        let r = &spi.role_sets[0];
        assert_eq!(
            r.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(),
            ["clk", "mosi", "miso", "cs", "dc"]
        );
        assert!(r[2].optional && r[3].optional && r[4].optional && !r[1].optional);
        let wiegand = &protocol("wiegand").unwrap().role_sets[0];
        assert_eq!(
            wiegand.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(),
            ["d0", "d1"]
        );
        assert_eq!(protocol("jtag").unwrap().role_sets.len(), 2);
        assert!(spi.settings.iter().any(|s| s.key == "mode"));
        assert!(protocol("can").unwrap().settings.iter().any(|s| s.key == "idle_s"));
    }

    #[test]
    fn a_bus_checked_and_its_spec() {
        let lines: Vec<String> = ["A", "B", "C"].iter().map(|s| s.to_string()).collect();
        assert_eq!(
            check(&bus("i2c", &[("scl", "A"), ("sda", "B")], Value::Null), &lines),
            None
        );
        assert!(check(&bus("i2c", &[("scl", "A")], Value::Null), &lines).is_some());
        assert!(check(&bus("i2c", &[("scl", "A"), ("sda", "X")], Value::Null), &lines).is_some());
        assert!(check(&bus("i2c", &[("scl", "A"), ("mosi", "B")], Value::Null), &lines).is_some());
        let spi = bus(
            "spi",
            &[("clk", "A"), ("mosi", "B"), ("cs", "C")],
            serde_json::json!({"mode": 3}),
        );
        assert_eq!(check(&spi, &lines), None);
        assert_eq!(
            check(&bus("spi", &[("clk", "A"), ("miso", "B")], Value::Null), &lines),
            None
        );
        assert!(check(&bus("spi", &[("clk", "A"), ("cs", "B")], Value::Null), &lines).is_some());
        let bad = bus("spi", &[("clk", "A"), ("mosi", "B")], serde_json::json!({"mode": 7}));
        assert!(check(&bad, &lines).unwrap().contains("mode"));
        let jtag = bus("jtag", &[("tckc", "A"), ("tmsc", "B")], Value::Null);
        assert_eq!(check(&jtag, &lines), None);
        let u = bus(
            "uart",
            &[("data", "A")],
            serde_json::json!({"baud": 115200, "idle_s": 0.01}),
        );
        let s = spec(&[u]);
        assert_eq!(s["buses"][0]["params"], serde_json::json!({"baud": 115200}));
        assert_eq!(s["buses"][0]["idle_s"], serde_json::json!(0.01));
        assert_eq!(s["buses"][0]["pins"]["data"], "A");
    }
}
