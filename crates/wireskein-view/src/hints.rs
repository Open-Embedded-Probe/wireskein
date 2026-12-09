//! The automatic reading steered: what the user says of a claim ("not this", "it is this protocol on these lines",
//! "these lines are one bus") kept as [`Hint`]s, turned into the hints analyze takes (docs/analysis-format.md §4.1,
//! the CLI's `--hint`), and the definitions directories whose device packs the analysis reads.
//!
//! Hints only narrow what is tried: a reading refused is not tried, a reading across a group's edge is not tried,
//! a line named for a protocol and role is read only so, under the settings given with it (a UART's baud, data bits,
//! parity, stop bits and idle level; an SPI's mode and bit order; I2C's SCL rate; CAN's bitrate: the bus's
//! `params`); nothing is claimed on a hint alone. They are kept with the
//! session and in the recording (`view/hints.json`, wireskein-format §5.6) as the analyze hints object they make,
//! so `wireskein analyze --hint @hints.json` reads the same.

use crate::analysis::Claim;
use crate::protocols::ManualBus;
use crate::text::Lang;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// What the user said of the reading.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Hint {
    /// not this: a reading of `protocol` on exactly these lines is refused (the engine's `reject`)
    Not { protocol: String, lines: Vec<String> },
    /// it is this protocol on these lines (role → line), with these settings (the engine's `pins`, with the baud,
    /// and `buses`, with every setting in its `params`: each narrows the readings of the bus)
    Is(ManualBus),
    /// these lines are one bus: a reading takes all its lines from them or none (the engine's `groups`)
    Group { lines: Vec<String> },
}

fn sorted(mut v: Vec<String>) -> Vec<String> {
    v.sort();
    v.dedup();
    v
}

impl Hint {
    /// "Not this" of a claim: its protocol on its lines.
    pub fn not_claim(c: &Claim) -> Hint {
        Hint::Not {
            protocol: c.protocol.clone(),
            lines: sorted(c.roles.iter().map(|(_, l)| l.clone()).collect()),
        }
    }
    /// "These lines are one bus" of a claim's lines.
    pub fn group_of_claim(c: &Claim) -> Hint {
        Hint::Group {
            lines: sorted(c.roles.iter().map(|(_, l)| l.clone()).collect()),
        }
    }
    /// "It is this", as the claim reads it (its protocol and roles; no settings): a start for a form.
    pub fn is_claim(c: &Claim) -> ManualBus {
        ManualBus {
            protocol: c.protocol.clone(),
            pins: c.roles.clone(),
            params: Map::new(),
        }
    }
    /// The lines it names.
    pub fn lines(&self) -> Vec<&str> {
        match self {
            Hint::Not { lines, .. } | Hint::Group { lines } => lines.iter().map(|s| s.as_str()).collect(),
            Hint::Is(b) => b.pins.iter().map(|(_, l)| l.as_str()).collect(),
        }
    }
    /// What is wrong with it for a recording of these lines (None: it can be used).
    pub fn check(&self, lines: &[String]) -> Option<String> {
        if let Some(l) = self.lines().into_iter().find(|l| !lines.iter().any(|x| x == l)) {
            return Some(format!("no line {l}"));
        }
        match self {
            Hint::Not { protocol, lines } if protocol.is_empty() || lines.is_empty() => {
                Some("a reading to refuse names its protocol and lines".into())
            }
            Hint::Group { lines } if lines.len() < 2 => Some("a bus of one line is no group".into()),
            Hint::Is(b) => crate::protocols::check(b, lines),
            _ => None,
        }
    }
    /// Its text for a chip: "≠ uart (A)", "= spi (clk=C mosi=D) baud=9600", "⊂ A B C".
    pub fn label(&self, lang: Lang) -> String {
        let t = |k| crate::text::tr(k, lang);
        match self {
            Hint::Not { protocol, lines } => format!("{} {protocol} ({})", t("hint.not"), lines.join(" ")),
            Hint::Is(b) => {
                let pins: Vec<String> = b.pins.iter().map(|(r, l)| format!("{r}={l}")).collect();
                let mut s = format!("{} {} ({})", t("hint.is"), b.protocol, pins.join(" "));
                for (k, v) in &b.params {
                    s += &format!(" {k}={v}");
                }
                s
            }
            Hint::Group { lines } => format!("{} {}", t("hint.group"), lines.join(" ")),
        }
    }
}

/// The analyze hints of the user's hints and the device pack directories (`device_dirs`, each definitions
/// directory's `devices/`); `{}` when there are none.
pub fn analyze_hints(hints: &[Hint], device_dirs: &[String]) -> Value {
    let mut out = Map::new();
    let (mut reject, mut groups, mut buses) = (vec![], vec![], vec![]);
    let mut pins = Map::new();
    for h in hints {
        match h {
            Hint::Not { protocol, lines } => reject.push(json!({"protocol": protocol, "lines": lines})),
            Hint::Group { lines } => groups.push(json!(lines)),
            Hint::Is(b) => {
                let roles: Map<String, Value> = b.pins.iter().map(|(r, l)| (r.clone(), json!(l))).collect();
                let mut bus = json!({"protocol": b.protocol, "pins": roles});
                if !b.params.is_empty() {
                    bus["params"] = Value::Object(b.params.clone());
                }
                buses.push(bus);
                for (role, line) in &b.pins {
                    let mut p = json!({"protocol": b.protocol, "role": role});
                    if let Some(baud) = b.params.get("baud").filter(|v| v.is_number()) {
                        p["baud"] = baud.clone();
                    }
                    pins.insert(line.clone(), p);
                }
            }
        }
    }
    if !pins.is_empty() {
        out.insert("pins".into(), Value::Object(pins));
        out.insert("buses".into(), Value::Array(buses));
    }
    if !reject.is_empty() {
        out.insert("reject".into(), Value::Array(reject));
    }
    if !groups.is_empty() {
        out.insert("groups".into(), Value::Array(groups));
    }
    if !device_dirs.is_empty() {
        out.insert("device_dirs".into(), json!(device_dirs));
    }
    Value::Object(out)
}

/// The user's hints of an analyze hints object (`view/hints.json`'s, or one written by hand): `reject`, `groups`,
/// `buses`, and each pin hint no bus names as a bus of its one line. Other keys (`protocols`, `exclude_pins`,
/// `devices`) are not hints of a claim and are left out.
pub fn from_analyze(v: &Value) -> Vec<Hint> {
    let strs = |x: &Value| -> Vec<String> {
        x.as_array()
            .map(|a| a.iter().filter_map(|s| s.as_str().map(String::from)).collect())
            .unwrap_or_default()
    };
    let mut out = vec![];
    for r in v["reject"].as_array().into_iter().flatten() {
        let lines = match r["pins"].as_object() {
            Some(m) => m.values().filter_map(|x| x.as_str().map(String::from)).collect(),
            None => strs(&r["lines"]),
        };
        if let Some(p) = r["protocol"].as_str() {
            out.push(Hint::Not {
                protocol: p.into(),
                lines: sorted(lines),
            });
        }
    }
    let mut named: Vec<String> = vec![];
    for b in v["buses"].as_array().into_iter().flatten() {
        let (Some(p), Some(m)) = (b["protocol"].as_str(), b["pins"].as_object()) else {
            continue;
        };
        let pins: Vec<(String, String)> = m
            .iter()
            .filter_map(|(r, l)| Some((r.clone(), l.as_str()?.to_string())))
            .collect();
        named.extend(pins.iter().map(|(_, l)| l.clone()));
        out.push(Hint::Is(ManualBus {
            protocol: p.into(),
            pins,
            params: b["params"].as_object().cloned().unwrap_or_default(),
        }));
    }
    for (line, p) in v["pins"].as_object().into_iter().flatten() {
        let (Some(proto), Some(role)) = (p["protocol"].as_str(), p["role"].as_str()) else {
            continue;
        };
        if named.contains(line) {
            continue;
        }
        let mut params = Map::new();
        if let Some(b) = p.get("baud").filter(|b| b.is_number()) {
            params.insert("baud".into(), b.clone());
        }
        out.push(Hint::Is(ManualBus {
            protocol: proto.into(),
            pins: vec![(role.into(), line.clone())],
            params,
        }));
    }
    for g in v["groups"].as_array().into_iter().flatten() {
        out.push(Hint::Group { lines: sorted(strs(g)) });
    }
    out
}

/// A definitions directory as the analysis here reads it: its device packs (`devices/`), its protocol tables
/// (`protocols/*.toml`, run by the core's `wireskein_core::declared` after the engine) and its marker dialects
/// (`markers/*.toml`, the marker lines of the UART buses read as segments): `crate::drafts`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Definitions {
    pub dir: String,
    /// its `devices/`, when it has one
    pub devices: Option<String>,
    /// its protocol tables, each its path in the directory (`protocols/acme.toml`) and its text, as read when it was
    /// added (a directory on a disk read again when the analysis is run again: `Command::Analyze`)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tables: Vec<DefinitionFile>,
    /// its marker dialects (`markers/acme.toml`), as its tables are
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dialects: Vec<DefinitionFile>,
    /// why it cannot be used (not a directory, tables at its top); None: it is used
    pub error: Option<String>,
    /// its device packs as read without a disk ([`definitions_from_files`]: the web app), each its path under
    /// `devices/` and its text; empty for a directory on a disk (`devices` is read there)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub packs: Vec<(String, String)>,
    /// read from files without a disk (`Command::SetDefinitionFiles`), not a directory on one
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub from_files: bool,
}

/// A definitions directory (or packs chosen alone) read without a disk: its name and its files.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DefinitionFiles {
    pub name: String,
    pub files: Vec<DefinitionFile>,
}

/// A file of a definitions directory read without a disk (the web app: a directory or files chosen in the browser).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DefinitionFile {
    /// its path inside the directory (`devices/i2c/acme/x.toml`, `protocols/acme.toml`); a file chosen alone: its
    /// name
    pub path: String,
    pub text: String,
}

/// A definitions directory made of files read somewhere without a disk, as [`definitions`] reads one on a disk: its
/// `devices/` packs, `protocols/` tables and `markers/` dialects kept (with their texts), tables at its top refused. A device pack at its top (a pack chosen alone) is read as one under its bus's folder.
pub fn definitions_from_files(name: &str, files: &[DefinitionFile]) -> Definitions {
    let mut d = Definitions {
        dir: name.to_string(),
        devices: None,
        tables: vec![],
        dialects: vec![],
        error: None,
        packs: vec![],
        from_files: true,
    };
    let mut top = vec![];
    for f in files {
        let path = f.path.replace('\\', "/");
        let path = path.trim_start_matches("./").trim_start_matches('/');
        if !path.ends_with(".toml") {
            continue;
        }
        if let Some(rel) = path.strip_prefix("devices/") {
            d.packs.push((rel.to_string(), f.text.clone()));
        } else if !path.contains('/') {
            match wireskein_core::devices::pack_bus(&f.text) {
                Some(bus) => d.packs.push((format!("{bus}/{path}"), f.text.clone())),
                None => top.push(path.to_string()),
            }
        } else if let Some((sub, file)) = path.split_once('/')
            && (sub == "protocols" || sub == "markers")
            && !file.contains('/')
        {
            let file = DefinitionFile {
                path: path.to_string(),
                text: f.text.clone(),
            };
            if sub == "protocols" {
                d.tables.push(file);
            } else {
                d.dialects.push(file);
            }
        }
    }
    if !top.is_empty() {
        top.sort();
        d.error = Some(format!(
            "{name}: protocol tables at its top ({}): a protocol on the wire itself is part of WireSkein's analysis \
             engine, not an extension point (docs/protocols.md §5)",
            top.join(", ")
        ));
        d.packs.clear();
        d.tables.clear();
        d.dialects.clear();
        return d;
    }
    d.packs.sort();
    d.tables.sort_by(|a, b| a.path.cmp(&b.path));
    d.dialects.sort_by(|a, b| a.path.cmp(&b.path));
    if !d.packs.is_empty() {
        d.devices = Some(format!("{name}/devices"));
    }
    d
}

/// The device packs given as texts of the definitions in use (each one's a root of its own), as analyze's hints
/// take them (`device_packs`: `[[{"rel", "text"}, ...], ...]`); None when there are none.
pub fn device_packs(defs: &[Definitions]) -> Option<Value> {
    let roots: Vec<Value> = defs
        .iter()
        .filter(|d| d.error.is_none() && !d.packs.is_empty())
        .map(|d| {
            Value::Array(
                d.packs
                    .iter()
                    .map(|(rel, text)| json!({"rel": rel, "text": text}))
                    .collect(),
            )
        })
        .collect();
    (!roots.is_empty()).then_some(Value::Array(roots))
}

/// A definitions directory looked at (feature `native`: on a disk; else it cannot be read here).
pub fn definitions(dir: &str) -> Definitions {
    let mut d = Definitions {
        dir: dir.to_string(),
        devices: None,
        tables: vec![],
        dialects: vec![],
        error: None,
        packs: vec![],
        from_files: false,
    };
    #[cfg(feature = "native")]
    {
        let tomls = |p: &std::path::Path| -> Vec<String> {
            let mut v: Vec<String> = std::fs::read_dir(p)
                .into_iter()
                .flatten()
                .filter_map(|e| e.ok())
                .map(|e| e.path())
                .filter(|p| p.is_file() && p.extension().is_some_and(|x| x == "toml"))
                .filter_map(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
                .collect();
            v.sort();
            v
        };
        let p = std::path::Path::new(dir);
        let Some(p) = p.canonicalize().ok().filter(|p| p.is_dir()) else {
            d.error = Some(format!("{dir}: not a directory"));
            return d;
        };
        let top = tomls(&p);
        if !top.is_empty() {
            d.error = Some(format!(
                "{dir}: protocol tables at its top ({}): a protocol on the wire itself is part of WireSkein's \
                 analysis engine, not an extension point (docs/protocols.md §5)",
                top.join(", ")
            ));
            return d;
        }
        for sub in ["protocols", "markers"] {
            for f in tomls(&p.join(sub)) {
                // a file that cannot be read is said so where it is used (not a table)
                let text = std::fs::read_to_string(p.join(sub).join(&f)).unwrap_or_default();
                let file = DefinitionFile {
                    path: format!("{sub}/{f}"),
                    text,
                };
                if sub == "protocols" {
                    d.tables.push(file);
                } else {
                    d.dialects.push(file);
                }
            }
        }
        let dev = p.join("devices");
        if dev.is_dir() {
            d.devices = Some(dev.to_string_lossy().to_string());
        }
    }
    #[cfg(not(feature = "native"))]
    {
        d.error = Some("definitions directories are read from a disk (the desktop app)".into());
    }
    d
}

/// The protocol tables of the definitions in use (those not refused), in their order, each its path the
/// directory's and its own (`defs/protocols/acme.toml`: told apart from the tables written in the app, whose paths
/// are their places alone).
pub fn protocol_tables(defs: &[Definitions]) -> Vec<DefinitionFile> {
    qualified(defs, |d| &d.tables)
}

/// The marker dialects of the definitions in use, as `protocol_tables` gives their tables.
pub fn marker_dialects(defs: &[Definitions]) -> Vec<DefinitionFile> {
    qualified(defs, |d| &d.dialects)
}

fn qualified(defs: &[Definitions], of: fn(&Definitions) -> &Vec<DefinitionFile>) -> Vec<DefinitionFile> {
    defs.iter()
        .filter(|d| d.error.is_none())
        .flat_map(|d| {
            of(d).iter().map(|t| DefinitionFile {
                path: format!("{}/{}", d.dir.trim_end_matches(['/', '\\']), t.path),
                text: t.text.clone(),
            })
        })
        .collect()
}

/// The device pack directories of the definitions directories in use, each once.
pub fn device_dirs(defs: &[Definitions]) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for d in defs.iter().filter(|d| d.error.is_none() && !d.from_files) {
        if let Some(x) = &d.devices
            && !out.contains(x)
        {
            out.push(x.clone());
        }
    }
    out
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
    fn hints_made_into_analyze_hints_and_read_back() {
        let hs = vec![
            Hint::Not {
                protocol: "uart".into(),
                lines: vec!["A".into()],
            },
            Hint::Is(bus("uart", &[("data", "B")], json!({"baud": 9600}))),
            Hint::Is(bus("spi", &[("clk", "C"), ("mosi", "D")], Value::Null)),
            Hint::Group {
                lines: vec!["C".into(), "D".into(), "E".into()],
            },
        ];
        let v = analyze_hints(&hs, &["/defs/devices".into()]);
        assert_eq!(v["reject"], json!([{"protocol": "uart", "lines": ["A"]}]));
        assert_eq!(
            v["pins"]["B"],
            json!({"protocol": "uart", "role": "data", "baud": 9600})
        );
        assert_eq!(v["pins"]["C"], json!({"protocol": "spi", "role": "clk"}));
        assert_eq!(
            v["buses"][1],
            json!({"protocol": "spi", "pins": {"clk": "C", "mosi": "D"}})
        );
        assert_eq!(v["groups"], json!([["C", "D", "E"]]));
        assert_eq!(v["device_dirs"], json!(["/defs/devices"]));
        let mut back = from_analyze(&v);
        // read back in the object's order: refusals, buses, groups
        back.sort_by_key(|h| format!("{h:?}"));
        let mut want = hs.clone();
        want.sort_by_key(|h| format!("{h:?}"));
        assert_eq!(back, want);
        assert_eq!(analyze_hints(&[], &[]), json!({}));
        // every setting of the form goes with its bus (the analysis narrows the bus's readings by each: a UART's
        // character, an SPI's mode and bit order), the baud with each pin too
        let set = vec![
            Hint::Is(bus(
                "uart",
                &[("data", "B")],
                json!({"baud": 9600, "data_bits": 7, "parity": "even", "stop_bits": 2}),
            )),
            Hint::Is(bus(
                "spi",
                &[("clk", "C"), ("mosi", "D")],
                json!({"mode": 1, "bit_order": "lsb"}),
            )),
        ];
        let v = analyze_hints(&set, &[]);
        assert_eq!(
            v["buses"][0]["params"],
            json!({"baud": 9600, "data_bits": 7, "parity": "even", "stop_bits": 2})
        );
        assert_eq!(v["buses"][1]["params"], json!({"mode": 1, "bit_order": "lsb"}));
        assert_eq!(
            v["pins"]["B"],
            json!({"protocol": "uart", "role": "data", "baud": 9600})
        );
        assert_eq!(from_analyze(&v), set);
        for h in &set {
            assert_eq!(h.check(&["B".into(), "C".into(), "D".into()]), None, "{h:?}");
        }
        // a pin hint written by hand: a bus of its one line
        let h = from_analyze(&json!({"pins": {"TX": {"protocol": "uart", "role": "data", "baud": 115200}}}));
        assert_eq!(
            h,
            vec![Hint::Is(bus("uart", &[("data", "TX")], json!({"baud": 115200})))]
        );
    }

    #[test]
    fn hints_checked_against_the_lines() {
        let lines: Vec<String> = ["A", "B"].iter().map(|s| s.to_string()).collect();
        let g = Hint::Group {
            lines: vec!["A".into(), "B".into()],
        };
        assert_eq!(g.check(&lines), None);
        assert!(
            Hint::Group {
                lines: vec!["A".into()]
            }
            .check(&lines)
            .is_some()
        );
        assert!(
            Hint::Not {
                protocol: "uart".into(),
                lines: vec!["X".into()]
            }
            .check(&lines)
            .unwrap()
            .contains("X")
        );
        assert!(
            Hint::Is(bus("i2c", &[("scl", "A")], Value::Null))
                .check(&lines)
                .is_some()
        );
        assert_eq!(Hint::Is(bus("uart", &[("data", "A")], Value::Null)).check(&lines), None);
        assert_eq!(g.label(Lang::En), "⊂ one bus: A B");
    }
}
