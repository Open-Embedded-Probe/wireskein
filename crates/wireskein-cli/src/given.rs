//! What was given to an analysis, looked at before it runs: --hint, --spec and --select (Python's `given`: the same
//! words). A key that is none, a protocol there is not: refused with those there are, as the analysis would pass them
//! by without a word and answer something else than was asked.

use serde_json::{Map, Value};
use wireskein_io::j::J;
use wireskein_io::meant;
use wireskein_view::protocols;

const A_BUS: &str = r#"{"protocol": "i2c", "pins": {"scl": "SCL", "sda": "SDA"}}"#;
const HINTS_LOOK: &str = r#"{"protocols": ["i2c"], "pins": {"TX": {"protocol": "uart", "baud": 9600}}}"#;

/// The keys hints, a spec and a spec's bus take, and the settings of the protocols that have some
/// (docs/analysis-format.md §1, §4.1).
struct Keys(Value);

impl Keys {
    fn read() -> Keys {
        let text = include_str!("../../../src/wireskein/decl/given_keys.json");
        Keys(serde_json::from_str(text).expect("given_keys.json"))
    }

    fn of(&self, what: &str) -> Vec<&str> {
        words(&self.0[what])
    }

    /// A protocol's settings; none for one that has none of its own.
    fn settings(&self, protocol: &str) -> Vec<&str> {
        words(&self.0["settings"][protocol])
    }
}

fn words(v: &Value) -> Vec<&str> {
    v.as_array().into_iter().flatten().filter_map(Value::as_str).collect()
}

/// A protocol name that is none of WireSkein's buses, nor a definitions directory's (one with a dot), is refused: the
/// analysis would look for nothing and say that there is no bus. `given`: the option it came by.
pub fn known_protocols<'a>(names: impl Iterator<Item = &'a str>, given: &str) -> Result<(), String> {
    let mut buses: Vec<String> = wireskein_view::protocols::protocols()
        .iter()
        .map(|p| p.name.clone())
        .collect();
    buses.sort_unstable();
    let names: Vec<&str> = names.collect();
    if names.iter().any(|n| n.contains('.')) {
        let text = |t: &serde_json::Value, k: &str| t[k].as_str().unwrap_or("").to_string();
        let mut own: Vec<String> = crate::defs()
            .tables
            .iter()
            .filter_map(|t| wireskein_core::declared::Declared::parse(&text(t, "text"), &text(t, "path")).ok())
            .map(|t| t.name.clone())
            .collect();
        own.sort_unstable();
        buses.extend(own);
    }
    let there: Vec<&str> = buses.iter().map(String::as_str).collect();
    for n in names {
        if there.contains(&n) {
            continue;
        }
        if n.ends_with(".json") {
            return Err(format!("{given}: a file is written with an @: {given} @{n}"));
        }
        let over = wireskein_view::protocols::over(n);
        if !over.is_empty() {
            return Err(format!(
                "{given}: {n} is read from what a bus carries: name the bus ({})",
                over.join(", ")
            ));
        }
        return Err(format!(
            "{given}: no protocol {n}{} (those there are: {})",
            meant(n, &there),
            there.join(", ")
        ));
    }
    Ok(())
}

fn keys_of(doc: &Map<String, Value>, there: &[&str], given: &str) -> Result<(), String> {
    match doc.keys().find(|k| !there.contains(&k.as_str())) {
        Some(k) => Err(format!(
            "{given}: no key {k}{} (those there are: {})",
            meant(k, there),
            there.join(", ")
        )),
        None => Ok(()),
    }
}

/// A setting a protocol has not: told on stderr (it changes nothing).
fn settings<'a>(all: &Keys, protocol: &Value, params: impl Iterator<Item = &'a String>, given: &str) {
    let name = protocol.as_str().unwrap_or("");
    let there = all.settings(name);
    if there.is_empty() {
        return;
    }
    for k in params.filter(|k| !there.contains(&k.as_str())) {
        eprintln!(
            "note: {given}: {name} has no setting {k}{} (those there are: {})",
            meant(k, &there),
            there.join(", ")
        );
    }
}

fn named(x: &Value) -> Option<&str> {
    x["protocol"].as_str().filter(|n| !n.is_empty())
}

/// Hints as written (analysis-format §4.1).
pub fn hints(doc: &Value, given: &str) -> Result<(), String> {
    let Some(d) = doc.as_object() else {
        return Err(format!("{given}: not an object: {HINTS_LOOK}"));
    };
    let all = Keys::read();
    keys_of(d, &all.of("hints"), given)?;
    for k in ["protocols", "buses", "exclude_pins", "reject", "groups", "devices"] {
        if d.get(k).is_some_and(|v| !v.is_null() && !v.is_array()) {
            return Err(format!("{given}: {k}: not a list"));
        }
    }
    let pins = &doc["pins"];
    if !pins.is_null() && !pins.as_object().is_some_and(|p| p.values().all(Value::is_object)) {
        return Err(format!(
            "{given}: pins: not {{line: {{\"protocol\": ..., \"role\": ...}}}}"
        ));
    }
    let list = |k: &str| doc[k].as_array().into_iter().flatten();
    let of_pins = || pins.as_object().into_iter().flat_map(|p| p.values());
    if !list("buses").chain(list("reject")).all(Value::is_object) {
        return Err(format!("{given}: buses, reject: not a list of objects"));
    }
    known_protocols(
        list("protocols")
            .filter_map(Value::as_str)
            .chain(of_pins().chain(list("buses")).chain(list("reject")).filter_map(named)),
        given,
    )?;
    for x in of_pins().filter_map(Value::as_object) {
        let params = x.keys().filter(|k| !["protocol", "role"].contains(&k.as_str()));
        settings(&all, x.get("protocol").unwrap_or(&Value::Null), params, given);
    }
    for b in list("buses") {
        settings(
            &all,
            &b["protocol"],
            b["params"].as_object().into_iter().flat_map(|p| p.keys()),
            given,
        );
    }
    Ok(())
}

/// Told on stderr: lines the hints name that a WireSkein file does not hold (they pick nothing: a name mistyped, or
/// another recording's hints).
pub fn lines(hints: &Value, path: &std::path::Path, given: &str) {
    let of_pins = hints["pins"]
        .as_object()
        .into_iter()
        .flat_map(|p| p.keys().map(String::as_str));
    let buses = hints["buses"].as_array().into_iter().flatten();
    let of_buses = buses.flat_map(|b| {
        let pins = b["pins"].as_object().into_iter();
        pins.flat_map(|p| p.values()).filter_map(Value::as_str)
    });
    let of: Vec<&str> = of_pins.chain(of_buses).collect();
    if of.is_empty() || wireskein_io::sniff_path(path) != Some(wireskein_io::Kind::WireSkein) {
        return;
    }
    let Ok(head) = wireskein_io::markers::read_header(path) else {
        return;
    };
    let lines = head.get("parts").list().iter().flat_map(|p| p.get("channels").list());
    let names: Vec<String> = lines.map(|c| wireskein_io::j::py_str(c.get("name"))).collect();
    let there: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut miss: Vec<&str> = vec![];
    for x in of {
        if !there.contains(&x) && !miss.contains(&x) {
            miss.push(x);
        }
    }
    if !miss.is_empty() {
        eprintln!("note: {given}: {}", wireskein_io::not_there("lines", &miss, &there));
    }
}

/// The channels a recording has that were not read at all (Python's `given.channels_not_read`), as convert says them: an
/// encoding of a later version, a VCD's real of values not evenly spaced.
fn channels_not_read(doc: &Value) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for part in doc["parts"].as_array().into_iter().flatten() {
        for c in part["skipped_channels"].as_array().into_iter().flatten() {
            if c.get("analog").is_none()
                && c.get("hidden").is_none()
                && let (Some(name), Some(why)) = (c["name"].as_str(), c["encoding"].as_str())
            {
                let said = format!("note: {name} not read ({why})");
                if !out.contains(&said) {
                    out.push(said);
                }
            }
        }
    }
    out
}

/// The channels not read, then the buses the hints name that no part was read as (Python's `given.not_read`): a line named is read as what the
/// hint says or not at all. A bus of roles is one, a line named without a role one by itself.
pub fn not_read(doc: &Value, hints: &Value, given: &str) -> Vec<String> {
    type Of = (String, Option<String>, Option<f64>);
    let mut asked: Vec<((String, String), Vec<Of>)> = vec![];
    let mut pins: Vec<(&String, &Value)> = hints["pins"].as_object().into_iter().flatten().collect();
    pins.sort_by_key(|(l, _)| *l);
    let word = |v: &Value| v.as_str().filter(|x| !x.is_empty()).map(str::to_string);
    for (line, x) in pins {
        let Some(p) = word(&x["protocol"]) else { continue };
        let role = word(&x["role"]);
        let key = (p, role.as_ref().map_or(format!("line {line}"), |_| String::new()));
        let one = (line.clone(), role, x["baud"].as_f64());
        match asked.iter_mut().find(|(k, _)| *k == key) {
            Some((_, of)) => of.push(one),
            None => asked.push((key, vec![one])),
        }
    }
    for (k, b) in hints["buses"].as_array().into_iter().flatten().enumerate() {
        if let (Some(p), Some(pins)) = (word(&b["protocol"]), b["pins"].as_object()) {
            let baud = b["params"]["baud"].as_f64();
            let mut of: Vec<(&String, &str)> = pins.iter().filter_map(|(r, l)| Some((r, l.as_str()?))).collect();
            of.sort();
            let of = of.into_iter().map(|(r, l)| (l.to_string(), Some(r.clone()), baud));
            asked.push(((p, format!("bus {k}")), of.collect()));
        }
    }
    let parts = doc["parts"].as_array().into_iter().flatten();
    let claims: Vec<&Value> = parts.filter_map(|p| p["claims"].as_array()).flatten().collect();
    let read = |p: &str, of: &[Of]| {
        claims.iter().filter(|c| c["protocol"] == p).any(|c| {
            let mut lines = c["roles"].as_object().into_iter().flat_map(|r| r.values());
            lines.any(|l| of.iter().any(|(x, _, _)| l == x))
        })
    };
    let buses = (asked.iter().filter(|((p, _), of)| !read(p, of))).map(|((p, _), of)| {
        let said = of.iter().map(|(line, role, baud)| {
            let baud = baud.map(|b| format!("{} baud", wireskein_io::pyfmt::g(b, 10)));
            let w: Vec<String> = role.clone().into_iter().chain(baud).collect();
            match w.is_empty() {
                true => line.clone(),
                false => format!("{line} ({})", w.join(", ")),
            }
        });
        format!(
            "note: {given}: no {p} read on {}: not as given, or too little on it; without the hint, analyze says \
                 what is there",
            said.collect::<Vec<_>>().join(", ")
        )
    });
    channels_not_read(doc).into_iter().chain(buses).collect()
}

/// Told on stderr: a pattern of device definitions that is none's path (it picks nothing).
pub fn devices(hints: &Value, given: &str) {
    let of = hints["devices"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str);
    for x in of.filter(|x| !x.starts_with('!')) {
        if wireskein_core::devices::PackSet::chosen(&[x.to_string()], crate::device_dirs()).is_empty() {
            eprintln!(
                "note: {given}: no device definition at {x} (their paths: i2c/bosch/bme280.toml, i2c/**, \
                 **/bme280.toml ...)"
            );
        }
    }
}

/// A decode's spec as written (analysis-format §1).
pub fn spec(doc: &Value, given: &str) -> Result<(), String> {
    let look = format!("{{\"buses\": [{A_BUS}]}}");
    let Some(d) = doc.as_object() else {
        return Err(format!("{given}: not an object: {look}"));
    };
    if !d.contains_key("buses") && !d.contains_key("lines") {
        return Err(format!("{given}: names no bus: {look}"));
    }
    let all = Keys::read();
    keys_of(d, &all.of("spec"), given)?;
    let none = vec![];
    let buses = match &doc["buses"] {
        Value::Null => &none,
        Value::Array(b) if b.iter().all(Value::is_object) => b,
        _ => return Err(format!("{given}: buses: not a list of buses: {look}")),
    };
    for b in buses.iter().filter_map(Value::as_object) {
        keys_of(b, &all.of("bus"), &format!("{given}: a bus"))?;
    }
    known_protocols(buses.iter().filter_map(named), given)?;
    for b in buses {
        settings(
            &all,
            &b["protocol"],
            b["params"].as_object().into_iter().flat_map(|p| p.keys()),
            given,
        );
    }
    Ok(())
}

/// The buses `PROTOCOL(ITEM,...)` a text holds, one after another (a space, `;`, `,` or `+` between); None when it
/// holds anything else.
fn buses_in(text: &str) -> Option<Vec<(String, Vec<&str>)>> {
    let mut left = text.trim();
    let mut out = vec![];
    while !left.is_empty() {
        let (name, rest) = left.split_once('(')?;
        let (items, rest) = rest.split_once(')')?;
        let name = name.trim_end();
        let word = |c: char| c.is_alphanumeric() || c == '_';
        if name.is_empty() || !name.chars().all(word) || name.starts_with(char::is_numeric) || items.contains('(') {
            return None;
        }
        let items = items.split(',').map(str::trim).filter(|x| !x.is_empty()).collect();
        out.push((name.to_lowercase(), items));
        let rest = rest.trim_start();
        left = rest.strip_prefix([';', ',', '+']).unwrap_or(rest).trim_start();
    }
    (!out.is_empty()).then_some(out)
}

/// A UART's frame, `8n1`: its data bits, parity and stop bits.
fn frame(x: &str) -> Option<(i32, &'static str, i32)> {
    let c: Vec<char> = x.to_ascii_lowercase().chars().collect();
    let &[bits, parity, stop] = c.as_slice() else {
        return None;
    };
    let parity = match parity {
        'n' => "none",
        'e' => "even",
        'o' => "odd",
        _ => return None,
    };
    let bits = bits.to_digit(10).filter(|b| (5..=9).contains(b))?;
    let stop = stop.to_digit(10).filter(|s| (1..=2).contains(s))?;
    Some((bits as i32, parity, stop as i32))
}

/// A bus written short, its lines and settings in the order given.
#[derive(Default)]
pub struct Short {
    pub protocol: String,
    /// (role, line)
    pub pins: Vec<(String, String)>,
    pub params: Vec<(String, J)>,
}

impl Short {
    fn has(&self, role: &str) -> bool {
        self.pins.iter().any(|(r, _)| r == role)
    }
}

/// `of`'s value for a key, one given before replaced (as a dict takes it).
fn put<T>(of: &mut Vec<(String, T)>, key: &str, v: T) {
    match of.iter_mut().find(|(k, _)| k == key) {
        Some(x) => x.1 = v,
        None => of.push((key.to_string(), v)),
    }
}

/// Buses written short, `i2c(SCL,SDA) uart(RX,115200,8n1) spi(clk=SCK,mosi=MOSI,mode=3)`: the lines in the order of the
/// protocol's roles or named (ROLE=LINE), then its settings (SETTING=VALUE; a UART's baud and frame bare). None:
/// written in no such way.
pub fn short_buses(text: &str, given: &str) -> Result<Option<Vec<Short>>, String> {
    let Some(found) = buses_in(text) else {
        return Ok(None);
    };
    known_protocols(found.iter().map(|(p, _)| p.as_str()), given)?;
    let all = Keys::read();
    let buses = found.into_iter().map(|(p, items)| short_bus(p, &items, &all, given));
    buses.collect::<Result<_, _>>().map(Some)
}

fn short_bus(proto: String, items: &[&str], all: &Keys, given: &str) -> Result<Short, String> {
    let sets = protocols::ledger_roles(&proto);
    let mut names: Vec<&str> = vec![];
    for r in sets.iter().flatten() {
        if !names.contains(&r.name.as_str()) {
            names.push(&r.name);
        }
    }
    let is_role = |key: &str| {
        names.contains(&key)
            || sets.iter().flatten().filter(|r| r.many).any(|r| {
                let n = key.strip_prefix(r.name.as_str());
                n.is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
            })
    };
    let order = sets.first().into_iter().flatten();
    let order: Vec<&str> = order
        .filter(|r| !r.many && !r.optional)
        .map(|r| r.name.as_str())
        .collect();
    let there = all.settings(&proto);
    let count = |v: &str| crate::capture::parse_count(v).map(|n| J::Int(n as i64));
    let mut b = Short {
        protocol: proto,
        ..Default::default()
    };
    for &x in items {
        if let Some((key, v)) = x.split_once('=').map(|(k, v)| (k.trim(), v.trim())) {
            if v.is_empty() {
                return Err(format!("{given}: {}: {key}=: nothing after it", b.protocol));
            }
            if is_role(key) {
                put(&mut b.pins, key, v.to_string());
            } else if there.contains(&key) {
                put(&mut b.params, key, count(v).unwrap_or_else(|_| v.into()));
            } else {
                let every: Vec<&str> = names.iter().chain(&there).copied().collect();
                let settings = if there.is_empty() {
                    String::new()
                } else {
                    format!("; its settings: {}", there.join(", "))
                };
                return Err(format!(
                    "{given}: {} has no {key}{} (its roles: {}{settings})",
                    b.protocol,
                    meant(key, &every),
                    names.join(", ")
                ));
            }
        } else if b.protocol == "uart" && !b.pins.is_empty() {
            if let Some((bits, parity, stop)) = frame(x) {
                put(&mut b.params, "data_bits", bits.into());
                put(&mut b.params, "stop_bits", stop.into());
                put(&mut b.params, "parity", parity.into());
            } else {
                let not = |_| format!("{given}: uart: {x}: neither a baud rate nor a frame as 8n1");
                put(&mut b.params, "baud", count(x).map_err(not)?);
            }
        } else if let Some(role) = order.iter().find(|r| !b.has(r)) {
            put(&mut b.pins, role, x.to_string());
        } else {
            let left: Vec<&str> = names.iter().filter(|r| !b.has(r)).copied().collect();
            let what = if left.is_empty() {
                "a line too many".to_string()
            } else {
                format!("say which line it is, ROLE={x} (roles left: {})", left.join(", "))
            };
            return Err(format!("{given}: {}: {x}: {what}", b.protocol));
        }
    }
    Ok(b)
}

/// Buses written short as a decode's spec, or as hints: `{"buses": [...]}`.
pub fn short_spec(text: &str, given: &str) -> Result<Option<J>, String> {
    let Some(buses) = short_buses(text, given)? else {
        return Ok(None);
    };
    let bus = |b: Short| {
        let mut o = J::dict();
        o.set("protocol", b.protocol);
        o.set(
            "pins",
            J::Dict(b.pins.into_iter().map(|(r, l)| (r, l.into())).collect()),
        );
        if !b.params.is_empty() {
            o.set("params", J::Dict(b.params));
        }
        o
    };
    let mut doc = J::dict();
    doc.set("buses", J::List(buses.into_iter().map(bus).collect()));
    Ok(Some(doc))
}

/// The layers named, PROTOCOL.LAYER: a protocol there is not is refused, a layer a protocol has not told on stderr (it
/// picks nothing).
pub fn select(paths: &[String], given: &str) -> Result<(), String> {
    let wild = |s: &str| s.contains(['*', '?', '[']);
    let own: Vec<String> = crate::defs()
        .tables
        .iter()
        .filter_map(|t| t["path"].as_str().zip(t["text"].as_str()))
        .filter_map(|(p, t)| wireskein_core::declared::Declared::parse(t, p).ok())
        .map(|t| t.name.split('.').next().unwrap_or("").to_string())
        .collect();
    for p in paths {
        let (protocol, layer) = p.split_once('.').unwrap_or((p, ""));
        if wild(protocol) || own.iter().any(|x| x == protocol) {
            continue;
        }
        let Some(there) = protocols::layers(protocol) else {
            known_protocols(std::iter::once(protocol), given)?;
            continue;
        };
        let near: Vec<&str> = there.iter().map(String::as_str).collect();
        if !(layer.is_empty() || wild(layer) || ["final", "devices"].contains(&layer) || near.contains(&layer)) {
            eprintln!(
                "note: {given}: {protocol} has no layer {layer}{} (those there are: {})",
                meant(layer, &near),
                there.join(", ")
            );
        }
    }
    Ok(())
}

/// What is wrong with the roles a bus was given, when it was not read: one its protocol has not, or one missing.
pub fn roles(protocol: &str, pins: &[String]) -> Option<String> {
    let sets = protocols::ledger_roles(protocol);
    let fits = |r: &str, x: &protocols::Role| {
        let n = r.strip_prefix(x.name.as_str());
        n == Some("") || x.many && n.is_some_and(|n| n.bytes().all(|c| c.is_ascii_digit()))
    };
    let odd: Vec<Vec<&str>> = sets
        .iter()
        .map(|s| {
            let given = pins.iter().map(String::as_str);
            given.filter(|r| !s.iter().any(|x| fits(r, x))).collect()
        })
        .collect();
    let least = odd.iter().min_by_key(|o| o.len())?;
    if !least.is_empty() {
        let mut names: Vec<String> = vec![];
        for x in sets.iter().flatten() {
            let n = if x.many {
                format!("{0}0, {0}1 ...", x.name)
            } else {
                x.name.clone()
            };
            if !names.contains(&n) {
                names.push(n);
            }
        }
        return Some(format!(
            "{} not a role of {protocol} (its roles: {}){}",
            least.join(", "),
            names.join(", "),
            if names.len() == 1 && pins.len() > 1 {
                "; a line is a bus of its own"
            } else {
                ""
            }
        ));
    }
    let lacks = sets
        .iter()
        .zip(&odd)
        .filter(|(_, o)| o.is_empty())
        .map(|(s, _)| {
            let needed = s.iter().filter(|x| !x.optional);
            let lacks = needed.filter(|x| !pins.iter().any(|r| r.starts_with(x.name.as_str())));
            lacks.map(|x| x.name.as_str()).collect::<Vec<_>>()
        })
        .min_by_key(|l| l.len())?;
    if !lacks.is_empty() {
        return Some(format!("{protocol} needs {} too", lacks.join(", ")));
    }
    (protocol == "uart").then(|| UART_NOT_READ.to_string())
}

const UART_NOT_READ: &str =
    "too little on it to tell its settings by, or not as given (params: baud, data_bits, parity, idle)";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_settings_are_those_a_form_offers_and_more() {
        let all = Keys::read();
        for p in protocols::protocols() {
            let there = all.settings(&p.name);
            for s in p.settings.iter().filter(|s| s.key != "idle_s") {
                assert!(there.contains(&s.key), "{} {}", p.name, s.key);
            }
        }
    }
}
