//! What goes in and out of the MCP server's tools: the arguments as their schemas have them, the answers made short
//! (Python's `wireskein.mcp`: `arguments`, `summarize`, `_shorten`, `_rows`).

use wireskein_io::j::{J, py_str};
use wireskein_io::meant;

/// "1ms", "250 us", "2e-3" or a number, in seconds.
pub fn seconds(v: &J) -> Result<f64, String> {
    let bad = || format!("not a time: {} (a number with s, ms, us, ns or ps)", v.repr());
    let text = py_str(v);
    let t = text.trim();
    let units = [
        ("ms", 1e-3),
        ("us", 1e-6),
        ("µs", 1e-6),
        ("ns", 1e-9),
        ("ps", 1e-12),
        ("s", 1.0),
    ];
    let (n, unit) = (units.iter())
        .find_map(|(u, x)| Some((t.strip_suffix(u)?.trim_end(), *x)))
        .unwrap_or((t, 1.0));
    if !n.chars().all(|c| c.is_ascii_digit() || "+-.eE".contains(c)) {
        return Err(bad());
    }
    Ok(n.parse::<f64>().map_err(|_| bad())? * unit)
}

fn is(v: &J, kind: &str) -> bool {
    match kind {
        "string" => matches!(v, J::Str(_)),
        "integer" => matches!(v, J::Int(_)),
        "number" => matches!(v, J::Int(_) | J::Float(_)),
        "boolean" => matches!(v, J::Bool(_)),
        "array" => matches!(v, J::List(_)),
        "object" => matches!(v, J::Dict(_)),
        _ => false,
    }
}

fn said(kind: &str) -> &'static str {
    match kind {
        "string" => "a text",
        "integer" => "a whole number",
        "number" => "a number",
        "boolean" => "true or false",
        "array" => "a list",
        _ => "an object",
    }
}

/// An argument as its schema has it. What is meant without a doubt is taken: a list or an object written as JSON
/// text, names in one text ("SCL,SDA"), one item for a list of them, a number in quotes.
fn value(name: &str, schema: &J, v: &J) -> Result<J, String> {
    let kinds: Vec<&str> = match schema.get("type") {
        J::Str(k) => vec![k],
        J::List(all) => all.iter().filter_map(J::s).collect(),
        _ => return Ok(v.clone()),
    };
    let what = schema.get("description").s().unwrap_or("");
    let mut v = v.clone();
    if !kinds.iter().any(|k| is(&v, k)) {
        v = meant_value(schema, &kinds, v);
        if !kinds.iter().any(|k| is(&v, k)) {
            let of: Vec<&str> = kinds.iter().map(|k| said(k)).collect();
            let m = format!("{name}: {}, not {}. {what}", of.join(" or "), v.dumps_py());
            return Err(m.trim_end_matches([' ', '.']).to_string());
        }
    }
    if let (J::List(items), true) = (&v, kinds.contains(&"array")) {
        let of = schema.get("items");
        let items: Vec<J> = (items.iter().enumerate())
            .map(|(i, x)| value(&format!("{name}[{i}]"), of, x))
            .collect::<Result<_, _>>()?;
        let n = items.len() as i64;
        let lo = schema.get("minItems").i().unwrap_or(0);
        if n < lo || n > schema.get("maxItems").i().unwrap_or(n) {
            return Err(format!("{name}: {lo} items, not {n}. {what}").trim().to_string());
        }
        v = J::List(items);
    }
    let there = schema.get("enum").list();
    if !there.is_empty() && !there.contains(&v) {
        let of: Vec<String> = there.iter().map(py_str).collect();
        let of: Vec<&str> = of.iter().map(String::as_str).collect();
        let v = py_str(&v);
        return Err(format!(
            "{name}: no {v}{} (those there are: {})",
            meant(&v, &of),
            of.join(", ")
        ));
    }
    let least = schema.get("minimum");
    if let (Some(lo), Some(x)) = (least.f(), v.f().filter(|_| is(&v, "number")))
        && x < lo
    {
        return Err(format!("{name}: {} at least, not {}", py_str(least), py_str(&v)));
    }
    Ok(v)
}

fn meant_value(schema: &J, kinds: &[&str], v: J) -> J {
    let of = schema.get("items").get("type").s().unwrap_or("");
    match &v {
        J::Str(t) => {
            for k in kinds {
                let got = match *k {
                    "integer" => t.trim().parse::<i64>().ok().map(J::Int),
                    "boolean" => t.to_lowercase().parse::<bool>().ok().map(J::Bool),
                    _ => None,
                };
                let got = got.or_else(|| J::parse(t).ok().filter(|g| is(g, k) && *k != "string"));
                if let Some(got) = got {
                    return got;
                }
            }
            if kinds.contains(&"array") && of == "string" && !t.trim().is_empty() {
                let names = t.split(',').map(str::trim).filter(|x| !x.is_empty());
                return J::List(names.map(J::from).collect());
            }
        }
        J::Float(x) if kinds.contains(&"integer") && x.fract() == 0.0 && x.abs() < 9e15 => {
            return J::Int(*x as i64);
        }
        J::Int(_) | J::Float(_) if kinds.contains(&"string") => return J::from(v.repr()),
        J::Dict(_) if kinds.contains(&"array") && of == "object" => return J::List(vec![v]),
        _ => {}
    }
    v
}

/// A tool's arguments as its schema has them; one it has not is refused (the tool would pass it by without a word and
/// answer something else than was asked). null: not given.
pub fn arguments(schema: &J, args: &J) -> Result<J, String> {
    let props = schema.get("properties");
    let there: Vec<&str> = props.items().iter().map(|(k, _)| k.as_str()).collect();
    if let Some((k, _)) = args.items().iter().find(|(k, _)| !props.has(k)) {
        return Err(format!(
            "no argument {k}{} (those there are: {})",
            meant(k, &there),
            there.join(", ")
        ));
    }
    let needed = schema.get("required").list().iter().filter_map(J::s);
    let missing: Vec<&str> = needed.filter(|k| args.get(k).is_null()).collect();
    if !missing.is_empty() {
        return Err(format!("missing: {}", missing.join(", ")));
    }
    let given = args.items().iter().filter(|(_, v)| !v.is_null());
    given
        .map(|(k, v)| Ok((k.clone(), value(k, props.get(k), v)?)))
        .collect::<Result<_, String>>()
        .map(J::Dict)
}

/// Of each item the keys asked for (`fields`; none: as they are), one of them at least there.
pub fn with_fields(fields: &J, items: &[J]) -> Result<Vec<J>, String> {
    let fields: Vec<&str> = fields.list().iter().filter_map(J::s).collect();
    if fields.is_empty() {
        return Ok(items.to_vec());
    }
    let mut there: Vec<&str> = vec![];
    for (k, _) in items.iter().flat_map(J::items) {
        if !there.contains(&k.as_str()) {
            there.push(k);
        }
    }
    if !there.is_empty() && !fields.iter().any(|f| there.contains(f)) {
        return Err(format!(
            "fields: no {} (those there are: {})",
            fields.join(", "),
            there.join(", ")
        ));
    }
    Ok(items.iter().map(|x| of_keys(x, &fields)).collect())
}

/// An object's keys of those named, in the names' order; what is no object as it is.
pub fn of_keys(x: &J, keys: &[&str]) -> J {
    match x {
        J::Dict(_) => J::Dict(
            (keys.iter().filter(|k| x.has(k)))
                .map(|k| (k.to_string(), x.get(k).clone()))
                .collect(),
        ),
        _ => x.clone(),
    }
}

/// The first `most` characters of a text (0: all), and whether it had more.
pub fn cut(text: &str, most: usize) -> (&str, bool) {
    match text.char_indices().nth(most) {
        Some((at, _)) if most > 0 => (&text[..at], true),
        _ => (text, false),
    }
}

/// A document made short: lists to their first n (and how many there were), long strings cut.
pub fn shorten(v: &J, n: usize, depth: usize) -> J {
    match v {
        J::List(all) => {
            let mut head: Vec<J> = all.iter().take(n).map(|x| shorten(x, n, depth + 1)).collect();
            if all.len() > n {
                head.push(J::from(format!("... {} more ({} in all)", all.len() - n, all.len())));
            }
            J::List(head)
        }
        J::Dict(_) if depth > 6 => J::from("{...}"),
        J::Dict(all) => J::Dict(all.iter().map(|(k, x)| (k.clone(), shorten(x, n, depth + 1))).collect()),
        J::Str(t) => match cut(t, 400) {
            (head, true) => J::from(format!("{head}... ({} characters)", t.chars().count())),
            _ => v.clone(),
        },
        _ => v.clone(),
    }
}

/// An object of these keys.
pub fn dict<const N: usize>(items: [(&str, J); N]) -> J {
    J::Dict(items.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

/// A bus's or claim's `result` as its layers: name, how many items, the first n.
fn layers(result: &J, n: usize) -> J {
    let each = result.items().iter().map(|(name, v)| {
        let name = J::from(name);
        let count = match v {
            J::List(all) => Some(all.len()),
            _ => match v.get("s") {
                J::List(all) => Some(all.len()), // {"s": [...], "hex": ...}
                _ => None,
            },
        };
        match (count, v) {
            (Some(count), J::List(all)) => {
                let first = J::List(all.iter().take(n).map(|x| shorten(x, n, 1)).collect());
                dict([("layer", name), ("items", J::from(count)), ("first", first)])
            }
            (Some(count), v) => dict([("layer", name), ("items", J::from(count)), ("first", shorten(v, n, 0))]),
            (None, v) => dict([("layer", name), ("value", shorten(v, n, 0))]),
        }
    });
    J::List(each.collect())
}

/// A layer's items as rows: a list as it is, a layer in columns ({"s": [...], "hex": ...}) a row an item.
pub fn rows(v: &J) -> Vec<J> {
    let key = ["s", "t"].into_iter().find(|k| matches!(v.get(k), J::List(_)));
    match (v, key) {
        (J::List(all), _) => all.clone(),
        (J::Dict(_), None) => vec![v.clone()],
        (J::Dict(columns), Some(key)) => {
            let n = v.get(key).list().len();
            let mut rows = vec![J::dict(); n];
            for (k, column) in columns {
                match column {
                    J::List(all) if all.len() == n => {
                        rows.iter_mut().zip(all).for_each(|(r, x)| r.set(k, x));
                    }
                    J::Str(hex) if k == "hex" && hex.len() >= 2 * n && hex.is_ascii() => {
                        for (i, r) in rows.iter_mut().enumerate() {
                            r.set("hex", &hex[2 * i..2 * i + 2]);
                        }
                    }
                    _ => {}
                }
            }
            rows
        }
        _ => vec![],
    }
}

/// An analysis document (wireskein-analysis/1) made short for an agent: each part's buses and claims.
pub fn summarize(doc: &J, most: usize) -> J {
    let mut out = of_keys(doc, &["format", "wireskein", "analysis_seconds"]);
    if let cap @ J::Dict(_) = doc.get("capture") {
        out.set(
            "capture",
            of_keys(cap, &["file", "tick_hz", "complete", "lost", "layout", "parts"]),
        );
    }
    let mut parts = vec![];
    for p in doc.get("parts").list().iter().filter(|p| matches!(p, J::Dict(_))) {
        let mut sp = of_keys(p, &["part", "parts", "ticks", "tick0", "start_ns"]);
        for key in ["buses", "claims"] {
            if !p.has(key) {
                continue;
            }
            let of = p.get(key).list().iter().filter(|c| matches!(c, J::Dict(_)));
            let items = of.map(|c| {
                let mut e = of_keys(
                    c,
                    &[
                        "protocol", "verdict", "score", "roles", "pins", "decoded", "params", "fit", "reading",
                        "device", "bus", "reads_as",
                    ],
                );
                let result = if c.has("result") { "result" } else { "layers" };
                e.set("layers", layers(c.get(result), most));
                if c.get("uninterpreted").truthy() {
                    e.set("uninterpreted", c.get("uninterpreted").list().len());
                }
                e
            });
            sp.set(key, items.collect::<Vec<_>>());
        }
        if p.get("undeclared").truthy() {
            sp.set("undeclared", shorten(p.get("undeclared"), most, 0));
        }
        parts.push(sp);
    }
    out.set("parts", parts);
    out
}

/// Bytes as base64.
pub fn base64(b: &[u8]) -> String {
    const OF: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = u32::from(c[0]) << 16 | u32::from(*c.get(1).unwrap_or(&0)) << 8 | u32::from(*c.get(2).unwrap_or(&0));
        for k in 0..4 {
            out.push(if k <= c.len() {
                OF[(n >> (18 - 6 * k)) as usize & 63] as char
            } else {
                '='
            });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_and_base64_as_the_standards() {
        for (t, s) in [
            ("1ms", Some(1e-3)),
            (" 250 us ", Some(250.0 * 1e-6)),
            ("2e-3", Some(2e-3)),
            (".5s", Some(0.5)),
            ("soon", None),
            ("inf", None),
            ("", None),
            ("1 1", None),
            ("e", None),
        ] {
            assert_eq!(seconds(&J::from(t)).ok(), s, "{t}");
        }
        assert_eq!(seconds(&J::Float(0.5)), Ok(0.5));
        for (b, s) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
        ] {
            assert_eq!(base64(b.as_bytes()), s);
        }
    }

    #[test]
    fn rows_of_columns() {
        let v = J::parse(r#"{"s": [1, 5], "hex": "0aff", "baud": 9600, "e": [4, 8]}"#).unwrap();
        let want = J::parse(r#"[{"s": 1, "hex": "0a", "e": 4}, {"s": 5, "hex": "ff", "e": 8}]"#).unwrap();
        assert_eq!(J::List(rows(&v)), want);
    }
}
