//! WireSkein's analysis document in plain Rust (docs/analysis-format.md §4; Python's `decode.analyze_file`): a capture
//! file (a WireSkein file, a sigrok session or a VCD) read (wireskein-io), each part analyzed by the core, each claim
//! given as the document gives it with what analyze tells beside it (`report`), a long part read in pieces (`split`).
//! Beside it, what is made from a capture without the engine's choice or from the document: the states of a line
//! (`states`), the overview of a capture (`survey`), the rows a viewer draws (`annotate`); and the buses a spec names
//! decoded with exactly those roles (`decode`, Python's `decode.decode_file`).
//! Shared by the command line (wireskein-cli) and the Python module (wireskein-py).

pub mod align;
pub mod analog;
pub mod annotate;
mod beside;
mod counter;
pub mod decode;
mod drives;
pub mod findings;
mod matrix;
pub mod order;
pub mod other_lines;
pub mod radio_clock;
pub mod report;
pub mod segments;
pub mod split;
pub mod states;
pub mod survey;
pub mod volts;

use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::path::Path;
use wireskein_core::{Channel, View};

/// The document's format.
pub const FORMAT: &str = "wireskein-analysis/1";

/// The layer a claim's result gives in final mode, the first of these that has items (Python's `export.FINAL`).
pub fn final_layers(protocol: &str) -> &'static [&'static str] {
    match protocol {
        "i2c" => &["transactions"],
        "spi" => &["sd", "commands", "transfers"],
        "uart" => &["nmea", "modbus_rtu", "midi", "rc", "modules", "lines", "bytes"],
        "lin" => &["frames"],
        "dmx512" => &["packets"],
        "rvswd" | "swio" => &["dm", "dmi"],
        "sync_unknown" => &["transfers", "summary"],
        "swd" | "usb_pd" | "dcc" => &["packets"],
        "swim" | "microwire" => &["transactions"],
        "cec" | "sent" | "hd44780" => &["messages"],
        "lcd8080" => &["writes"],
        "parallel" => &["transfers"],
        "spdif" => &["subframes"],
        "jtag" => &["scans"],
        "dht" | "hx711" | "caliper" | "sht1x" => &["readings"],
        "onewire" => &["resets"],
        "usb" => &["transactions", "packets"],
        _ => &["frames"],
    }
}

/// The clock the hints give an SPI bus (`params.freq_hz` of a bus of theirs whose `clk` is this line): its
/// expected clock (docs/analysis-format.md §4.1).
pub fn given_clock_hz(hints: &Value, protocol: &str, clk: &str) -> Option<f64> {
    hints["buses"].as_array()?.iter().find_map(|b| {
        (b["protocol"].as_str() == Some(protocol) && b["pins"]["clk"].as_str() == Some(clk))
            .then(|| b["params"]["freq_hz"].as_f64())
            .flatten()
            .filter(|f| *f > 0.0 && f.is_finite())
    })
}

/// An SPI claim's clock as the hints give it (`given_clock_hz`) too fast for the rate: the claim told `undersampled`
/// by it (`report::undersampled_given`) where its own frames did not tell it (a clock too fast for the rate reads
/// slower than it is, or as another bus).
fn note_given_clock(claims: &mut [Value], hints: &Value, rate: f64) {
    for c in claims.iter_mut() {
        if c["protocol"] != "spi" || c.get("undersampled").is_some() {
            continue;
        }
        let Some(clk) = c["roles"]["clk"].as_str().map(String::from) else {
            continue;
        };
        let Some(f) = given_clock_hz(hints, "spi", &clk) else {
            continue;
        };
        let frames: i64 = c["clock_speeds"]
            .as_array()
            .map(|a| a.iter().filter_map(|g| g["frames"].as_i64()).sum())
            .unwrap_or(0);
        if let Some(u) = report::undersampled_given(rate, f, &clk, frames) {
            c["undersampled"] = u;
        }
    }
}

/// `--items` on a part read whole, as a part read in pieces writes them (`split::analyze`): each claim's result (in
/// all mode its final layer) as items `{"part", "bus": the claim's index, "layer", ...}`, then its stretches not read
/// (`uninterpreted`); its result then the file and their counts, its stretches not read summed up (all mode keeps its
/// layers as they are).
fn items_of_whole(claims: &mut [Value], f: &Path, name: &str, part: usize) -> Result<(), String> {
    let protocols = claims
        .iter()
        .map(|c| c["protocol"].as_str().unwrap_or("").to_string())
        .collect();
    let mut sink = decode::Items::plain(f, protocols, part)?;
    for (j, c) in claims.iter_mut().enumerate() {
        let Some(o) = c.as_object_mut() else { continue };
        let res: Map<String, Value> = match o.get("result").and_then(|r| r.as_object()) {
            Some(r) => r.clone(),
            None => {
                let lay = o.get("layers").and_then(|l| l.as_object()).cloned().unwrap_or_default();
                let protocol = o.get("protocol").and_then(|p| p.as_str()).unwrap_or("");
                final_result(protocol, &lay)
            }
        };
        for (k, v) in &res {
            if let Value::Array(rows) = v {
                sink.write(j, k, rows)?;
            }
        }
        let un = o
            .get("uninterpreted")
            .and_then(|u| u.as_array())
            .cloned()
            .unwrap_or_default();
        sink.write(j, "uninterpreted", &un)?;
        if o.contains_key("result") {
            // (a layer not of items, an ambiguous UART's bytes as columns: kept in the result as it is)
            let mut kept = Map::new();
            kept.insert("items".into(), json!({"file": name, "counts": sink.counts[j]}));
            kept.extend(res.into_iter().filter(|(_, v)| !v.is_array()));
            o.insert("result".into(), Value::Object(kept));
            o.remove("uninterpreted");
            o.insert("uninterpreted_summary".into(), split::unread_summary(&un));
        }
    }
    sink.close()
}

/// The layer a claim's result gives in final mode among its layers (Python's `export.final_of`): a protocol of one's
/// own whose checks held, else the first of `final_layers` that has items; None when none has.
pub fn final_name(protocol: &str, lay: &Map<String, Value>) -> Option<String> {
    if let Some(k) = wireskein_core::declared::final_user(lay) {
        return Some(k.clone());
    }
    final_layers(protocol)
        .iter()
        .find(|k| lay.get(**k).is_some_and(nonempty))
        .map(|k| k.to_string())
}

/// A claim's result in final mode (Python's `export.final_of`): its final layer, and beside a CAN bus's frames those
/// an error flag broke (`broken_of`).
pub fn final_result(protocol: &str, lay: &Map<String, Value>) -> Map<String, Value> {
    let last = final_name(protocol, lay).map(|k| (k.clone(), lay[&k].clone()));
    last.into_iter().chain(broken_of(protocol, lay)).collect()
}

/// What a result has beside a CAN bus's frames: those an error flag broke (`errors`).
pub fn broken_of(protocol: &str, lay: &Map<String, Value>) -> Option<(String, Value)> {
    let errors = lay.get("errors").filter(|v| protocol == "can" && nonempty(v))?;
    Some(("errors".into(), errors.clone()))
}

pub fn nonempty(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
        Value::String(s) => !s.is_empty(),
        _ => true,
    }
}

/// A UART's text lines whose first byte is inside ticks [s0, s1): its `lines` are its `bytes` split at "\n" (a "\r"
/// before it dropped, the text after the last left out: the core's `textup`), so each line's start is its first
/// byte's. None when the lines are not those of its bytes (left as they are).
fn lines_inside(lay: &Map<String, Value>, s0: i64, s1: i64) -> Option<Vec<Value>> {
    let lines = lay.get("lines")?.as_array()?;
    let all = lines_of_bytes(lay.get("bytes")?)?;
    let same = all.len() == lines.len() && all.iter().zip(lines).all(|((_, t), l)| l.as_str() == Some(t.as_str()));
    same.then(|| {
        all.into_iter()
            .filter(|(t, _)| s0 <= *t && *t < s1)
            .map(|(_, l)| Value::String(l))
            .collect()
    })
}

/// A UART's bytes (`{"s": [...], "hex": ...}`) as its text lines with their first byte's tick (`lines_inside`).
pub(crate) fn lines_of_bytes(bytes: &Value) -> Option<Vec<(i64, String)>> {
    let b = bytes.as_object()?;
    let starts = b.get("s")?.as_array()?;
    let hex = b.get("hex")?.as_str()?;
    if hex.len() != 2 * starts.len() || !hex.is_ascii() {
        return None;
    }
    let mut all: Vec<(i64, String)> = vec![];
    let (mut cur, mut first): (Vec<u8>, Option<i64>) = (vec![], None);
    for (i, s) in starts.iter().enumerate() {
        let x = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()?;
        let t = s.as_i64()?;
        first.get_or_insert(t);
        if x == b'\n' {
            if cur.last() == Some(&b'\r') {
                cur.pop();
            }
            all.push((first.take()?, cur.iter().map(|&c| c as char).collect()));
            cur.clear();
        } else {
            cur.push(x);
        }
    }
    Some(all)
}

/// Only the items inside ticks [s0, s1) (Python's `export._window`: what a GUI needs for the visible range); a UART's
/// text lines those that start inside (`lines_inside`).
fn windowed(lay: Map<String, Value>, s0: i64, s1: i64) -> Map<String, Value> {
    let lines = lines_inside(&lay, s0, s1);
    let mut out = windowed_items(lay, s0, s1);
    if let Some(l) = lines {
        out.insert("lines".into(), Value::Array(l));
    }
    out
}

fn windowed_items(lay: Map<String, Value>, s0: i64, s1: i64) -> Map<String, Value> {
    let inside = |v: &Value| v.as_i64().is_some_and(|s| s0 <= s && s < s1);
    lay.into_iter()
        .map(|(k, v)| {
            let w = match v {
                Value::Array(a) if a.first().is_some_and(|x| x.get("s").is_some()) => {
                    Value::Array(a.into_iter().filter(|x| x.get("s").is_some_and(inside)).collect())
                }
                // (a clocked reading's bits: its sampling edges `t`, each data line's row of `values` alike)
                Value::Object(mut o) if o.get("t").is_some_and(|x| x.is_array()) => {
                    let sel: Vec<bool> = o["t"].as_array().unwrap().iter().map(inside).collect();
                    let keep = |a: &mut Vec<Value>| {
                        let mut k = sel.iter();
                        a.retain(|_| k.next().copied().unwrap_or(false));
                    };
                    if let Some(Value::Array(t)) = o.get_mut("t") {
                        keep(t);
                    }
                    if let Some(Value::Array(rows)) = o.get_mut("values") {
                        for r in rows.iter_mut() {
                            if let Value::Array(r) = r {
                                keep(r);
                            }
                        }
                    }
                    Value::Object(o)
                }
                Value::Object(o) if o.get("s").is_some_and(|x| x.is_array()) => {
                    let sel: Vec<bool> = o["s"].as_array().unwrap().iter().map(inside).collect();
                    let n = sel.len();
                    let mut w = Map::new();
                    for (kk, vv) in &o {
                        let x = match vv {
                            Value::Array(a) if a.len() == n => Value::Array(
                                a.iter()
                                    .zip(&sel)
                                    .filter(|(_, k)| **k)
                                    .map(|(x, _)| x.clone())
                                    .collect(),
                            ),
                            Value::String(h) if kk == "hex" => Value::String(
                                (0..h.len() / 2)
                                    .filter(|&i| sel.get(i).copied().unwrap_or(false))
                                    .map(|i| &h[2 * i..2 * i + 2])
                                    .collect(),
                            ),
                            x => x.clone(),
                        };
                        w.insert(kk.clone(), x);
                    }
                    Value::Object(w)
                }
                v => v,
            };
            (k, w)
        })
        .collect()
}

/// A claim as the document gives it: in final mode its result (the final layer), in all mode its layers and
/// evidence.
/// lines / rate / n: the part's, for what analyze tells beside it (notes); window: only the items inside these ticks.
pub fn claim_doc(
    c: &wireskein_core::Claim,
    mode: &str,
    lines: &[wireskein_io::Line],
    rate: f64,
    n: i64,
    window: Option<(i64, i64)>,
    notes: bool,
) -> Value {
    claim_doc_shaped(c, &Shape::of(mode), lines, rate, n, window, notes).unwrap_or(Value::Null)
}

/// How the document gives each claim (Python's `export.export`'s mode, select and depth): "final" (its result, the
/// layer `depth` reaches), "all" (its layers and evidence) or "select" (only the layers the paths name,
/// "<protocol>.<layer>" with wildcards, "<protocol>.final" its final layer; a claim none names is left out).
#[derive(Debug, Clone, Copy)]
pub struct Shape<'a> {
    pub mode: &'a str,
    pub select: &'a [String],
    /// "transport" (no result), "frames" (the lower layer), "protocol" (the final layer) or "device" (the final
    /// layer and the device packs' matches)
    pub depth: &'a str,
}

impl<'a> Shape<'a> {
    pub fn of(mode: &'a str) -> Shape<'a> {
        Shape {
            mode,
            select: &[],
            depth: "protocol",
        }
    }
}

/// The depths a final document can reach (Python's `export.DEPTHS`).
pub const DEPTHS: [&str; 4] = ["transport", "frames", "protocol", "device"];

/// Python's `fnmatch.fnmatchcase`: `*`, `?`, `[seq]` and `[!seq]` (a `[` without its `]` is itself).
pub fn fnmatch(name: &str, pat: &str) -> bool {
    /// p: after the "[" -> (whether c is in the class, the class's length with its "]"); None: no "]"
    fn class(p: &[char], c: char) -> Option<(bool, usize)> {
        let neg = p.first() == Some(&'!');
        let start = usize::from(neg);
        let (mut i, mut hit) = (start, false);
        while i < p.len() {
            if p[i] == ']' && i > start {
                return Some((hit != neg, i + 1));
            }
            if i + 2 < p.len() && p[i + 1] == '-' && p[i + 2] != ']' {
                hit |= p[i] <= c && c <= p[i + 2];
                i += 3;
            } else {
                hit |= p[i] == c;
                i += 1;
            }
        }
        None
    }
    fn go(p: &[char], s: &[char]) -> bool {
        match p.first() {
            None => s.is_empty(),
            Some('*') => (0..=s.len()).any(|k| go(&p[1..], &s[k..])),
            Some('?') => !s.is_empty() && go(&p[1..], &s[1..]),
            Some('[') => match class(&p[1..], s.first().copied().unwrap_or('\0')) {
                Some((ok, k)) => !s.is_empty() && ok && go(&p[1 + k..], &s[1..]),
                None => s.first() == Some(&'[') && go(&p[1..], &s[1..]),
            },
            Some(c) => s.first() == Some(c) && go(&p[1..], &s[1..]),
        }
    }
    let p: Vec<char> = pat.chars().collect();
    let s: Vec<char> = name.chars().collect();
    go(&p, &s)
}

/// A claim as the document gives it in a shape (`Shape`); None when the select paths name none of its layers.
pub fn claim_doc_shaped(
    c: &wireskein_core::Claim,
    shape: &Shape,
    lines: &[wireskein_io::Line],
    rate: f64,
    n: i64,
    window: Option<(i64, i64)>,
    notes: bool,
) -> Option<Value> {
    let mut out = Map::new();
    out.insert("protocol".into(), json!(c.protocol));
    out.insert("roles".into(), json!(c.roles));
    out.insert("verdict".into(), json!(c.verdict));
    out.insert("score".into(), json!(c.score));
    out.insert("margin".into(), json!(c.margin));
    out.insert("params".into(), Value::Object(c.params.clone()));
    // (a final document gives none of a clocked reading's sampled layers: left unread)
    let mut lay: Map<String, Value> = if matches!(shape.mode, "all" | "select") {
        order::layers(&c.layers)
    } else {
        order::layers_without(&c.layers, order::sampled_layers(&c.protocol))
    };
    let notes_on = notes;
    let mut notes = if notes {
        note(c, &mut lay, lines, rate, n)
    } else {
        Map::new()
    };
    // (a claim whose reader read too little of what it framed, or whose accesses do not hold together, is held from
    // confirmed: `read_fit`)
    if notes_on {
        let told = read_fit(&c.protocol, &c.evidence, &lay);
        if !told.is_empty()
            && let Value::Object(r) = notes.entry("reading").or_insert_with(|| json!({}))
        {
            r.extend(told);
            if held_by_reading(r) && c.verdict == "confirmed" {
                out.insert("verdict".into(), json!("likely"));
            }
        }
    }
    if let Some((s0, s1)) = window {
        lay = windowed(lay, s0, s1);
    }
    let final_of = |lay: &Map<String, Value>| final_result(&c.protocol, lay);
    match shape.mode {
        "all" => {
            out.insert("layers".into(), Value::Object(lay));
            out.insert("evidence".into(), Value::Object(c.evidence.clone()));
        }
        "select" => {
            let mut picked = Map::new();
            for path in shape.select {
                let (proto, layer) = path.split_once('.').unwrap_or((path, ""));
                if !fnmatch(&c.protocol, proto) {
                    continue;
                }
                if layer == "final" {
                    picked.extend(final_of(&lay));
                } else {
                    let layer = if layer.is_empty() { "*" } else { layer };
                    for (k, v) in &lay {
                        if fnmatch(k, layer) {
                            picked.insert(k.clone(), v.clone());
                        }
                    }
                }
            }
            if picked.is_empty() {
                return None;
            }
            out.insert("result".into(), Value::Object(picked));
        }
        _ => match shape.depth {
            "transport" => {}
            "frames" => {
                let k = report::lower(&c.protocol);
                if let Some(v) = lay.get(k) {
                    let low = std::iter::once((k.to_string(), v.clone()));
                    let res: Map<String, Value> = low.chain(broken_of(&c.protocol, &lay)).collect();
                    out.insert("result".into(), Value::Object(res));
                }
            }
            depth => {
                out.insert("result".into(), Value::Object(final_of(&lay)));
                if depth == "device" {
                    // the device packs' matches, candidates (an address alone) too (Python's `export.devices_of`)
                    let ds: Vec<Value> = lay
                        .get("devices")
                        .and_then(|v| v.as_array())
                        .map(|a| {
                            a.iter()
                                .filter(|m| {
                                    matches!(
                                        m.get("level").and_then(|v| v.as_str()),
                                        Some("identified" | "consistent" | "address_only")
                                    )
                                })
                                .cloned()
                                .collect()
                        })
                        .unwrap_or_default();
                    if !ds.is_empty() {
                        out.insert("devices".into(), Value::Array(ds));
                    }
                } else if let Some(ds) = known_devices(&lay) {
                    out.insert("devices".into(), ds);
                }
            }
        },
    }
    out.extend(notes);
    Some(Value::Object(out))
}

/// The last of each value some readings give (`values`: `name`, `value`, `unit`), in the order they first came, with
/// the converter's `channel` or the thermometer's `rom` it is of; one whose check does not hold gives none (Python's
/// `export.last_values`).
pub fn last_values<'a>(rows: impl IntoIterator<Item = &'a Value>) -> Vec<Value> {
    let mut out: Vec<Value> = vec![];
    for r in rows
        .into_iter()
        .filter(|r| r["ok"] != false && r["checksum_ok"] != false)
    {
        for v in r["values"].as_array().into_iter().flatten() {
            let mut v = v.clone();
            for k in ["channel", "rom"] {
                if let Some(x) = r.get(k).filter(|x| !x.is_null()) {
                    v[k] = x.clone();
                }
            }
            let same = |x: &&mut Value| ["name", "channel", "rom"].iter().all(|k| x.get(k) == v.get(k));
            match out.iter_mut().find(same) {
                Some(x) => *x = v,
                None => out.push(v),
            }
        }
    }
    out
}

/// What was measured on a bus, the last of each value: of the parts known on it (`device`, `address`), else of its own
/// readings (a thermometer's on 1-Wire, a DHT, a caliper). `layers` are a claim's, or its result's (Python's
/// `summary.measured`).
pub fn measured(protocol: &str, layers: &Map<String, Value>, devices: Option<&Value>) -> Vec<Value> {
    let mut out = vec![];
    let rows = |k: &str| layers.get(k).and_then(|v| v.as_array()).into_iter().flatten();
    for d in devices.and_then(|d| d.as_array()).into_iter().flatten() {
        if d["level"] == "address_only" || !d["device"].is_string() {
            continue;
        }
        let mut got = d["values"].as_array().cloned().unwrap_or_default();
        if got.is_empty() {
            got = last_values(d["messages"].as_array().into_iter().flatten());
        }
        if got.is_empty() {
            got = last_values(rows("modules"));
        }
        for mut v in got {
            v["device"] = d["device"].clone();
            for k in ["address", "behind"] {
                if let Some(x) = [&d["evidence"][k], &d[k]].into_iter().find(|x| !x.is_null()) {
                    v[k] = x.clone();
                }
            }
            out.push(v);
        }
    }
    if out.is_empty() {
        let last = rows("readings").rfind(|r| r["ok"] != false && r["checksum_ok"] != false);
        match (protocol, last) {
            ("dht", Some(r)) => {
                out.push(json!({"name": "temperature", "value": r["t"], "unit": "\u{b0}C"}));
                out.push(json!({"name": "humidity", "value": r["rh"], "unit": "%"}));
            }
            ("caliper", Some(r)) => out.push(json!({"name": "length", "value": r["value"], "unit": r["unit"]})),
            _ => out = last_values(rows("resets").chain(rows("readings"))),
        }
    }
    out
}

/// "SHT30 0x44", "SHT30 0x44 ch 3" behind a switch (Python's `summary.part_text`).
pub fn part_text(name: &str, address: Option<i64>, channel: Option<i64>) -> String {
    let mut s = name.to_string();
    if let Some(a) = address {
        s += &format!(" 0x{a:02x}");
    }
    if let Some(c) = channel {
        s += &format!(" ch {c}");
    }
    s
}

/// The parts on a bus known by what they said, a line each: the name, how sure, the address where it has one, the last
/// of each value it gave (Python's `export.known_devices`).
fn known_devices(lay: &Map<String, Value>) -> Option<Value> {
    let all = lay.get("devices")?.as_array()?.iter();
    let known = all.filter(|m| matches!(m["level"].as_str(), Some("identified" | "consistent")));
    let short = known.map(|m| {
        let mut d = json!({"device": m["device"], "level": m["level"]});
        if let Some(a) = m["evidence"].get("address").filter(|a| a.is_i64()) {
            d["address"] = a.clone();
        }
        if let Some(b) = m["evidence"].get("behind") {
            d["behind"] = b.clone();
        }
        let got = last_values(m["messages"].as_array().into_iter().flatten());
        let got = match lay.get("modules").and_then(|v| v.as_array()) {
            Some(rows) if got.is_empty() => last_values(rows),
            _ => got,
        };
        if !got.is_empty() {
            d["values"] = got.into();
        }
        d
    });
    let ds: Vec<Value> = short.collect();
    (!ds.is_empty()).then(|| ds.into())
}

/// A part's claims as the document gives them (`claim_doc_shaped` with what analyze tells beside each: its notes and
/// the read-fit cap), a target's claim with its bus.
pub fn claims_shaped(
    claims: &[wireskein_core::Claim],
    shape: &Shape,
    lines: &[wireskein_io::Line],
    rate: f64,
    n: i64,
    window: Option<(i64, i64)>,
) -> Vec<Value> {
    claims
        .iter()
        .filter_map(|c| {
            let mut d = claim_doc_shaped(c, shape, lines, rate, n, window, true)?;
            if let Some(b) = &c.bus {
                // a target's claim: the claims with the same bus share its lines
                d["bus"] = json!(b);
            }
            Some(d)
        })
        .collect()
}

/// The core's claims and relations on a view (`wireskein_core::analyze_full`), with the protocol tables the hints
/// carry (`wireskein_core::declared::HINTS_KEY`: a definitions directory's `protocols/*.toml`, taken out before the
/// engine reads the hints) run on them after its upper stage (`declared::on_claims`), as Python's upper stage runs
/// them (`wireskein --definitions DIR analyze`).
pub fn analyze_full(view: &View, hints: &Value) -> (Vec<wireskein_core::Claim>, Vec<Value>) {
    if hints.get(wireskein_core::declared::HINTS_KEY).is_none() {
        return wireskein_core::analyze_full(view, hints);
    }
    let mut h = hints.clone();
    let tables = wireskein_core::declared::take_tables(&mut h);
    let (mut claims, mut relations) = wireskein_core::analyze_full(view, &h);
    wireskein_core::declared::on_claims(&mut claims, &mut relations, &tables, view.rate);
    // (the tables' relations written in Python's order: their keys' order learned for the document; the relations
    // pair by pair, a table's among the engine's)
    let read = wireskein_core::declared::tables_read(&tables);
    for r in &relations {
        let name = r.get("protocol").and_then(|p| p.as_str()).unwrap_or("");
        if read.iter().any(|t| t.name == name) {
            order::learn_text(&wireskein_core::declared::found_text(&read, name, r));
        }
    }
    (claims, relations)
}

/// What analyze finds in one part's lines held in memory, as `analyze_file_asked` gives a part read whole (not in
/// pieces, no window, no segment): the core's claims after the upper stage, shaped (`claims_shaped`), and the
/// relations the shape keeps. For a caller holding the lines and not the file (the bench's engine.rust: what the
/// Rust default gives a user).
pub fn analyze_lines(
    lines: &[wireskein_io::Line],
    rate: f64,
    n: i64,
    hints: &Value,
    shape: &Shape,
) -> Result<(Vec<Value>, Vec<Value>), String> {
    analyze_found(lines, &volts::Volts::default(), rate, n, hints, shape).map(|(c, r, _)| (c, r))
}

/// `analyze_lines` with what is worth a look beside the claims and the relations (`findings::of`; `volts`: what the
/// voltages of the lines that have one tell).
#[allow(clippy::type_complexity)]
pub fn analyze_found(
    lines: &[wireskein_io::Line],
    volts: &volts::Volts,
    rate: f64,
    n: i64,
    hints: &Value,
    shape: &Shape,
) -> Result<(Vec<Value>, Vec<Value>, Vec<Value>), String> {
    let chans: Vec<Channel> = lines
        .iter()
        .map(|l| Channel::new(&l.name, l.initial, &l.edges))
        .collect();
    let view = View::new(rate, n, chans)?;
    let (claims, relations) = crate::analyze_full(&view, hints);
    Ok((
        claims_shaped(&claims, shape, lines, rate, n, None),
        relations_shaped(relations, shape),
        findings::of(&claims, lines, volts, rate, n, None),
    ))
}

/// The relations a shape keeps: in select mode only those of a protocol the paths name.
pub fn relations_shaped(relations: Vec<Value>, shape: &Shape) -> Vec<Value> {
    if shape.mode != "select" {
        return relations;
    }
    relations
        .into_iter()
        .filter(|r| {
            let p = r.get("protocol").and_then(|v| v.as_str()).unwrap_or("");
            shape
                .select
                .iter()
                .any(|s| fnmatch(p, s.split_once('.').map_or(s.as_str(), |x| x.0)))
        })
        .collect()
}

/// A claim whose reader read less than this of the frames it cut, or of the bits in them, is at most likely
/// (Python's `decode.READ_FIT`).
pub const READ_FIT: f64 = 0.95;

/// What a claim's reading tells of how much of it was read (Python's `decode.read_fit`): a reader that cuts frames
/// before reading them (RVSWD: the clock's bursts between idles; I2C: START to STOP; SPI: a select's windows, or the
/// clock's bursts) tells, from its own measures (`frames`, or `frames_whole` where the capture cuts some of them, and
/// `matched` or `frames_fit`, and `bit_coverage`), how many it cut (`framed`), how many fit a frame of
/// the protocol and were read (`fit`) and the share of the bits inside the frames its reading explains
/// (`bit_coverage`); a reading of RISC-V DMI accesses (RVSWD, SWIO) how far they hold together as the Debug Module
/// runs them (`dm_checked`, `dm_broken`: `address_runs`); a reading its upper readings check (SD on SPI's CRCs, a
/// device pack's commands and CRCs) how many checks they made of it and how many failed (`upper_checked`,
/// `upper_broken`: `upper_checks`). Empty when it tells none.
pub fn read_fit(protocol: &str, evidence: &Map<String, Value>, lay: &Map<String, Value>) -> Map<String, Value> {
    let mut r = Map::new();
    let fit = evidence
        .get("matched")
        .or_else(|| evidence.get("frames_fit"))
        .and_then(|v| v.as_u64());
    // (of the frames the capture holds whole, where it cuts some: an SPI transfer it holds a part of)
    let framed = evidence
        .get("frames_whole")
        .or_else(|| evidence.get("frames"))
        .and_then(|v| v.as_u64());
    if let (Some(framed), Some(fit)) = (framed, fit) {
        r.insert("framed".into(), json!(framed));
        r.insert("fit".into(), json!(fit));
        if let Some(cov) = evidence.get("bit_coverage").and_then(|v| v.as_f64()) {
            r.insert("bit_coverage".into(), json!(cov));
        }
    }
    if (protocol == "rvswd" || protocol == "swio")
        && let Some(Value::Array(dmi)) = lay.get("dmi")
    {
        let (checked, broken) = address_runs(dmi);
        r.insert("dm_checked".into(), json!(checked));
        r.insert("dm_broken".into(), json!(broken));
    }
    let (checked, broken) = upper_checks(lay);
    if checked > 0 {
        r.insert("upper_checked".into(), json!(checked));
        r.insert("upper_broken".into(), json!(broken));
    }
    r
}

/// The device packs whose checks are the bus's (a pack the bus fits; Python's `_upper.CHECKED_LEVELS`).
pub const CHECKED_LEVELS: [&str; 2] = ["identified", "consistent"];

/// The checks a reading's upper readings make of what it read, and how many failed: (checked, broken) (Python's
/// `_upper.checks`). SD on SPI (`sd`): each command's CRC7 where the card checks it (CMD0 and CMD8 always; every
/// command once CMD59 turned CRC on and was answered without error) and, CRC on, each whole data block's CRC16.
/// Device packs (`devices`) the bus fits: each command the pack's table names or not, each CRC of its answers.
pub fn upper_checks(lay: &Map<String, Value>) -> (u64, u64) {
    let (mut checked, mut broken, mut on) = (0u64, 0u64, false);
    let count = |ok: Option<bool>, checked: &mut u64, broken: &mut u64| {
        if let Some(ok) = ok {
            *checked += 1;
            *broken += u64::from(!ok);
        }
    };
    for c in lay.get("sd").and_then(|v| v.as_array()).into_iter().flatten() {
        let cmd = c.get("cmd").and_then(|v| v.as_str()).unwrap_or("");
        if cmd == "CMD0" || cmd == "CMD8" || on {
            count(c.get("crc_ok").and_then(|v| v.as_bool()), &mut checked, &mut broken);
        }
        if on {
            for b in c.get("blocks").and_then(|v| v.as_array()).into_iter().flatten() {
                count(b.get("crc_ok").and_then(|v| v.as_bool()), &mut checked, &mut broken);
            }
        }
        if cmd == "CMD59"
            && let Some(r1) = c.get("r1").and_then(|v| v.as_u64())
            && r1 & 0xFE == 0
        {
            on = c.get("arg").and_then(|v| v.as_u64()).unwrap_or(0) & 1 == 1;
        }
    }
    for m in lay.get("devices").and_then(|v| v.as_array()).into_iter().flatten() {
        let level = m.get("level").and_then(|v| v.as_str()).unwrap_or("");
        if !CHECKED_LEVELS.contains(&level) {
            continue;
        }
        let n = |k: &str| m["evidence"].get(k).and_then(|v| v.as_u64()).unwrap_or(0);
        // (none that holds: what the part says is wrong, not how the bus was read)
        let failed = if n("crc_passed") > 0 { n("crc_failed") } else { 0 };
        checked += n("known_commands") + n("unknown_commands") + n("crc_passed") + failed;
        broken += n("unknown_commands") + failed;
    }
    (checked, broken)
}

/// How far RISC-V DMI accesses hold together as the Debug Module runs them (Python's `riscv_dm.address_runs`):
/// (checked, broken). An Access Memory command with aampostincrement moves data1 on by its size each time it runs
/// (written, and again at each access of data0 while autoexec names it: a burst is that many reads); where the
/// debugger then writes or reads data1, the address is checked against where the accesses read leave it (a burst not
/// read at all leaves it a run short). An address before the run's start, or past it by more than twice the longest
/// run read so far (or this one), starts a run elsewhere: not checked. Accesses not read whole or failed are left out.
pub fn address_runs(dmi: &[Value]) -> (u64, u64) {
    const MASK: u64 = 0xFFFF_FFFF;
    let (mut addr, mut cmd, mut auto, mut size, mut runs) = (None::<u64>, None::<u64>, 0u64, 0u64, 0u64);
    let (mut checked, mut broken, mut longest) = (0u64, 0u64, 0u64);
    let run = |cmd: Option<u64>, addr: Option<u64>, size: &mut u64, runs: &mut u64| {
        if let (Some(c), Some(_)) = (cmd, addr)
            && c >> 24 == 2
            && (c >> 19) & 1 == 1
        {
            *size = 1 << ((c >> 20) & 7);
            *runs += 1;
        }
    };
    for x in dmi {
        let op = x.get("op").and_then(|v| v.as_str()).unwrap_or("");
        // (as Python's `riscv_dm._skip`: an access not read whole, or one the DMI answered failed or busy)
        let failed = x.get("ok") == Some(&json!(false))
            || (x.get("form").and_then(|v| v.as_str()) == Some("long")
                && x.get("status").and_then(|s| s.as_u64()).is_some_and(|s| s != 0));
        let Some(a) = x.get("addr").and_then(|v| v.as_u64()) else {
            continue;
        };
        if op != "BURST" && failed {
            continue;
        }
        let v = x.get("data");
        let vi = v.and_then(|v| v.as_u64());
        match (a, vi) {
            (0x05, Some(v)) if op == "R" || op == "W" => {
                if let Some(at) = addr
                    && runs > 0
                {
                    let span = size * runs;
                    if v.wrapping_sub(at) & MASK <= 2 * span.max(longest) {
                        checked += 1;
                        if v == (at + span) & MASK {
                            longest = longest.max(span);
                        } else {
                            broken += 1;
                        }
                    }
                }
                addr = Some(v);
                runs = 0;
            }
            (0x17, Some(v)) if op == "W" => {
                cmd = Some(v);
                run(cmd, addr, &mut size, &mut runs);
            }
            (0x18, Some(v)) => auto = v,
            (0x04, _) if auto & 1 == 1 => {
                let n = match (op, v) {
                    ("BURST", Some(Value::Array(w))) => w.len(),
                    _ => 1,
                };
                for _ in 0..n {
                    run(cmd, addr, &mut size, &mut runs);
                }
            }
            _ => {}
        }
    }
    (checked, broken)
}

/// Whether a claim's reading keeps it from confirmed: under READ_FIT of the frames it cut read, of the bits in them
/// explained, or of the checks made of what it read holding (the DMI accesses' memory runs, an upper reading's CRCs
/// and commands; Python's `decode.held_by_reading`).
pub fn held_by_reading(r: &Map<String, Value>) -> bool {
    // (the checks made of what it read: the DMI accesses' memory runs, an upper reading's CRCs and commands - under
    // READ_FIT of those checked holding, each alike: Python's `decode.CHECKS`)
    for k in ["dm", "upper"] {
        let n = r.get(&format!("{k}_checked")).and_then(|v| v.as_u64()).unwrap_or(0);
        let broken = r.get(&format!("{k}_broken")).and_then(|v| v.as_u64()).unwrap_or(0);
        if n > 0 && ((n - broken.min(n)) as f64) < READ_FIT * n as f64 {
            return true;
        }
    }
    let framed = r.get("framed").and_then(|v| v.as_u64()).unwrap_or(0);
    if framed == 0 {
        return false;
    }
    let fit = r.get("fit").and_then(|v| v.as_u64()).unwrap_or(0);
    let cov = r.get("bit_coverage").and_then(|v| v.as_f64()).unwrap_or(1.0);
    (fit as f64) < READ_FIT * framed as f64 || cov < READ_FIT
}

/// A reading of one of several targets on a bus: its select has not stopped where the others are spoken to.
fn selected_apart(c: &wireskein_core::Claim, mut r: Map<String, Value>) -> Map<String, Value> {
    if let (true, Some(cs), Some(Value::Array(st))) = (c.bus.is_some(), c.roles.get("cs"), r.get_mut("stopped")) {
        st.retain(|x| x["line"] != cs.as_str());
        if st.is_empty() {
            r.remove("stopped");
        }
    }
    r
}

/// What analyze tells beside a claim (Python's `decode._note_undersampled`): an RVSWD or SWIO claim's unread
/// stretches and `reading`; a clocked claim's frames given their clock (`period_ns`, `high_ns`), its `reading`,
/// `clock_speeds` and `undersampled`.
fn note(
    c: &wireskein_core::Claim,
    lay: &mut Map<String, Value>,
    lines: &[wireskein_io::Line],
    rate: f64,
    n: i64,
) -> Map<String, Value> {
    let mut out = Map::new();
    let line = |name: &str| lines.iter().find(|l| l.name == name);
    let pins: Vec<&wireskein_io::Line> = c.roles.values().filter_map(|p| line(p)).collect();
    let clk = c.roles.get("clk").and_then(|p| line(p));
    let data: Vec<&wireskein_io::Line> = c
        .roles
        .iter()
        .filter(|(k, _)| *k != "clk")
        .filter_map(|(_, p)| line(p))
        .collect();
    let un = if c.protocol == "rvswd" || c.protocol == "swio" {
        // 16 bit times (the median interval of the clock's rises, as Python's `decode._idle` takes another engine's
        // reading); without a clock, 1 ms
        let rises: Vec<i64> = clk
            .map(|l| {
                (0..l.edges.len())
                    .filter(|&i| l.initial ^ (((i + 1) & 1) as u8) == 1)
                    .map(|i| l.edges[i])
                    .collect()
            })
            .unwrap_or_default();
        let idle = if rises.len() > 1 {
            let mut d: Vec<f64> = rises.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
            (report::IDLE_BITS as f64 * report::median(&mut d)) as i64
        } else {
            (report::IDLE_S * rate).round_ties_even() as i64
        };
        let mut empty = vec![];
        let un = report::unread(&c.protocol, &pins, lay, idle, None, n, &mut empty);
        if clk.is_none() {
            let frames = report::frame_items(lay, &c.protocol).cloned().unwrap_or_default();
            let r = report::reading(&frames, Some(&un), &[], &pins, None, &[], n);
            out.insert("reading".into(), Value::Object(r));
        }
        Some(un)
    } else {
        None
    };
    let Some(clk) = clk else { return out };
    let Some(frames) = report::frame_items(lay, &c.protocol) else {
        let r = selected_apart(c, report::reading(&[], un.as_deref(), &[], &pins, Some(clk), &data, n));
        out.insert("reading".into(), Value::Object(r));
        return out;
    };
    report::frame_clocks(frames, clk, rate);
    let speeds = report::clock_speeds(rate, frames);
    let r = selected_apart(
        c,
        report::reading(frames, un.as_deref(), &speeds, &pins, Some(clk), &data, n),
    );
    out.insert("reading".into(), Value::Object(r));
    if !speeds.is_empty() {
        out.insert("clock_speeds".into(), json!(speeds));
    }
    if let Some(u) = report::undersampled(rate, &speeds, &clk.name) {
        out.insert("undersampled".into(), u);
    }
    out
}

/// The hints of `--hint`: protocol names ("uart,spi"), JSON, or @a file of JSON.
pub fn hints_of(arg: &str) -> Result<Value, String> {
    let text = match arg.strip_prefix('@') {
        Some(p) => std::fs::read_to_string(p).map_err(|e| format!("{p}: {e}"))?,
        None => arg.to_string(),
    };
    if text.trim_start().starts_with('{') {
        return serde_json::from_str(&text).map_err(|e| format!("--hint: {e}"));
    }
    Ok(json!({"protocols": text.split(',').map(|s| s.trim()).filter(|s| !s.is_empty()).collect::<Vec<_>>()}))
}

/// What analyze is asked beyond the file, the part, the mode and the window (Python's `decode.analyze_file`'s
/// other arguments; the defaults: none of them).
#[derive(Debug, Default, Clone)]
pub struct Asked<'a> {
    /// only these channels read (the others dropped before anything reads them)
    pub pins: Option<&'a [String]>,
    /// the analog channels also read as logic (the default: those that are digital signals)
    pub thresholds: &'a analog::Cuts,
    /// a part read in pieces: its items written to this file as they are read (ndjson), with the name the
    /// document gives it
    pub items: Option<(&'a Path, &'a str)>,
    /// only the items inside the first marker segment whose path matches this glob
    pub segment: Option<&'a str>,
    /// the marker source ({"pin", "dialect"}), the dialects ({name: {"dialect", "marker"}}), and whether the
    /// segment's text lines go in as events
    pub markers: Option<&'a Value>,
    pub dialects: Option<&'a Value>,
    pub events: bool,
    /// select paths ("i2c.transactions", "*.final"): given, the mode is "select" (Python's `analyze_file`)
    pub select: &'a [String],
    /// how far up a final document goes (None: "protocol")
    pub depth: Option<&'a str>,
    /// each claim's runner-up in all mode: the Rust core tells none (its rival readings are not kept), as Python's
    /// document of the Rust engine
    pub alternatives: bool,
}

impl Asked<'_> {
    /// The shape the document gives its claims in, for a mode.
    pub fn shape<'b>(&'b self, mode: &'b str) -> Shape<'b> {
        Shape {
            mode: if self.select.is_empty() { mode } else { "select" },
            select: self.select,
            depth: self.depth.unwrap_or("protocol"),
        }
    }
}

/// The document of what analyze finds in a capture file.
pub fn analyze_file(
    path: &Path,
    hints: &Value,
    part: Option<usize>,
    mode: &str,
    window_s: Option<(f64, f64)>,
    split_opts: Option<&split::Options>,
) -> Result<Value, String> {
    analyze_file_asked(path, hints, part, mode, window_s, split_opts, &Asked::default())
}

/// The lines of a part as analyze reads them: the analog channels asked read as logic too (after the part's own),
/// then those that are digital signals (`analog::auto_logic`), then only the pins asked (Python's `_with_analog`,
/// then `only`).
pub fn lines_asked(
    p: &wireskein_io::Part,
    tick_hz: (i64, i64),
    asked: &Asked,
) -> Result<Vec<wireskein_io::Line>, String> {
    let mut extra = vec![];
    for (name, lo, hi) in &asked.thresholds.at {
        let a = p
            .analog
            .iter()
            .find(|a| &a.name == name)
            .ok_or_else(|| format!("{name}: not an analog channel in this capture"))?;
        if p.lines.iter().any(|l| &l.name == name) {
            return Err(format!("{name}: already a logic channel"));
        }
        extra.push(analog::to_logic(a, tick_hz, *lo, *hi)?);
    }
    let pins = asked.pins.filter(|x| !x.is_empty());
    for a in &p.analog {
        if asked.thresholds.finds(&a.name)
            && pins.is_none_or(|x| x.contains(&a.name))
            && !p.lines.iter().any(|l| l.name == a.name)
        {
            extra.extend(analog::auto_logic(a, tick_hz, &p.lines));
        }
    }
    let Some(pins) = pins else {
        let mut out = p.lines.clone();
        out.extend(extra);
        return Ok(out);
    };
    let names: std::collections::BTreeSet<&str> = p
        .lines
        .iter()
        .map(|l| l.name.as_str())
        .chain(p.analog.iter().map(|a| a.name.as_str()))
        .chain(p.skipped.iter().filter_map(|x| x["name"].as_str()))
        .chain(p.events.iter().map(|e| e.name.as_str()))
        .collect();
    let miss: Vec<&str> = pins.iter().map(|x| x.as_str()).filter(|x| !names.contains(x)).collect();
    if !miss.is_empty() {
        return Err(format!("pins not in the capture: {}", miss.join(", ")));
    }
    Ok(p.lines
        .iter()
        .cloned()
        .chain(extra)
        .filter(|l| pins.contains(&l.name))
        .collect())
}

/// The document of what analyze finds in a capture file, with what else was asked (`Asked`).
#[allow(clippy::too_many_arguments)]
pub fn analyze_file_asked(
    path: &Path,
    hints: &Value,
    part: Option<usize>,
    mode: &str,
    window_s: Option<(f64, f64)>,
    split_opts: Option<&split::Options>,
    asked: &Asked,
) -> Result<Value, String> {
    let at = |e: String| format!("{}: {e}", path.display());
    if !matches!(mode, "final" | "all" | "select") {
        return Err(format!(
            "mode {}: final, all or select",
            wireskein_io::j::py_str_repr(mode)
        ));
    }
    let shape = asked.shape(mode);
    if !DEPTHS.contains(&shape.depth) {
        return Err(format!(
            "depth {}: one of {}",
            wireskein_io::j::py_str_repr(shape.depth),
            DEPTHS.join(", ")
        ));
    }
    let splitting = split_opts.filter(|_| window_s.is_none() && asked.segment.is_none() && part.is_none());
    // a WireSkein file of parts each read a block at a time when it is split (its header only, now); else read whole
    let kind = wireskein_io::sniff_path(path);
    let (cap, streamed) = match (kind, splitting) {
        (Some(wireskein_io::Kind::WireSkein), Some(_)) if asked.thresholds.at.is_empty() => {
            let f = std::fs::File::open(path).map_err(|e| at(e.to_string()))?;
            match wireskein_io::wsk::head_from(f).map_err(at)? {
                (c, true) if !cfg!(target_family = "wasm") => (c, true),
                _ => (wireskein_io::read(path)?, false),
            }
        }
        _ => (wireskein_io::read(path)?, false),
    };
    if let Some((f, _)) = asked.items {
        std::fs::write(f, b"").map_err(|e| format!("{}: {e}", f.display()))?; // written part after part
    }
    let rate = cap.rate();
    if (window_s.is_some() || asked.segment.is_some()) && part.is_none() && cap.parts.len() > 1 {
        return Err(at(format!(
            "{} parts: give the part a window or segment is inside (--part)",
            cap.parts.len()
        )));
    }
    let window = window_s.map(|(a, b)| ((a * rate) as i64, (b * rate) as i64));
    let mut capture = Map::new();
    capture.insert("file".into(), json!(path.file_name().map(|s| s.to_string_lossy())));
    capture.insert("sha256".into(), json!(sha256_of(path).map_err(at)?));
    capture.insert("id".into(), json!(cap.id));
    capture.insert("tick_hz".into(), json!([cap.tick_hz.0, cap.tick_hz.1]));
    capture.insert("complete".into(), json!(cap.complete));
    if !cap.lost.is_empty() {
        capture.insert("lost".into(), json!(cap.lost));
    }
    capture.insert("layout".into(), json!(cap.layout));
    capture.insert("parts".into(), json!(cap.n_parts));
    let mut parts = vec![];
    for p in &cap.parts {
        if let Some(k) = part {
            let (a, b) = p.parts.unwrap_or((p.part, p.part));
            if !(a <= k && k <= b) {
                continue;
            }
        }
        let mut head = Map::new();
        head.insert("part".into(), json!(p.part));
        head.insert("ticks".into(), json!(p.ticks));
        if let Some((a, b)) = p.parts {
            head.insert("parts".into(), json!([a, b]));
        }
        if cap.kind == wireskein_io::Kind::WireSkein {
            if let Some(t0) = p.tick0 {
                head.insert("tick0".into(), json!(t0));
            }
        } else {
            // (an oscilloscope's segments: where each is from the first)
            head.insert("tick0".into(), json!(p.tick0.filter(|_| cap.n_parts > 1).unwrap_or(0)));
        }
        head.extend(wireskein_io::wsk::part_keys(&p.meta));
        // a long part read in pieces (a WireSkein file's part straight from the file, a block at a time)
        let mut whole: Option<Vec<wireskein_io::Line>> = None;
        let mut found = Map::new();
        if let Some(o) = splitting {
            let gf = decode::glitch_filter(&p.meta);
            let got = if streamed {
                let mut src = wireskein_io::stream::file_source_of(path, p.part, asked.pins.filter(|x| !x.is_empty()))
                    .map_err(at)?
                    .ok_or_else(|| at(format!("part {}: not a part to read a block at a time", p.part)))?;
                split::analyze(
                    &mut src,
                    rate,
                    hints,
                    o,
                    asked.items,
                    &head,
                    gf.as_ref(),
                    shape.depth,
                    &Default::default(),
                )?
            } else {
                let lines = lines_asked(p, cap.tick_hz, asked)?;
                found = analog::found(&lines);
                let mut src = wireskein_io::stream::MemSource::new(&lines, p.ticks);
                let volts = volts::of_lines(&lines, &p.analog, cap.tick_hz);
                split::analyze(
                    &mut src,
                    rate,
                    hints,
                    o,
                    asked.items,
                    &head,
                    gf.as_ref(),
                    shape.depth,
                    &volts,
                )?
            };
            match got {
                split::Split::Pieces(claims, sp, worth, does) => {
                    let mut d = head;
                    if shape.mode != "select" && (!does.is_empty() || claims.is_empty()) {
                        d.insert("other_lines".into(), Value::Array(does));
                    }
                    d.insert("claims".into(), Value::Array(claims));
                    d.insert("split".into(), sp);
                    if !worth.is_empty() && shape.mode != "select" {
                        d.insert("findings".into(), Value::Array(worth));
                    }
                    if !found.is_empty() {
                        d.insert("thresholds_found".into(), Value::Object(found));
                    }
                    parts.push(Value::Object(d));
                    continue;
                }
                split::Split::Whole(lines) => {
                    if streamed {
                        whole = Some(lines);
                    }
                }
            }
        }
        let whole = match whole {
            Some(w) => w,
            None => lines_asked(p, cap.tick_hz, asked)?,
        };
        let lines: &[wireskein_io::Line] = &whole;
        let found = analog::found(lines);
        let chans: Vec<Channel> = lines
            .iter()
            .map(|l| Channel::new(&l.name, l.initial, &l.edges))
            .collect();
        let view = View::new(rate, p.ticks, chans).map_err(|e| format!("part {}: {e}", p.part))?;
        let (claims, relations) = crate::analyze_full(&view, hints);
        // a marker segment: its window, the text lines in it
        let (mut window, mut seg, mut events) = (window, None, None);
        if let Some(pat) = asked.segment {
            let own = segments::heading();
            let ds = segments::dialects(asked.dialects.unwrap_or(&own))?;
            let us = segments::uarts(&claims);
            let f = segments::find(&us, &ds, rate, p.ticks, asked.markers)
                .ok_or("no marker stream found (give --markers)")?;
            let Some(&h) = f.tree.select(pat).first() else {
                return Err(format!(
                    "no segment matches {}; see: wireskein segments CAPTURE",
                    wireskein_io::j::py_str_repr(pat)
                ));
            };
            let s = &f.tree.segs[h];
            let w = (s.begin, s.end.unwrap_or(p.ticks));
            window = Some(w);
            seg = Some(json!({"path": f.tree.path(h), "raw": s.raw, "issues": s.issues}));
            if asked.events || mode == "all" {
                events = Some(segments::events_in(&us, &f, &ds, rate, w));
            }
        }
        let mut d = head;
        let mut shaped = claims_shaped(&claims, &shape, lines, rate, p.ticks, window);
        note_given_clock(&mut shaped, hints, rate);
        if let Some((f, name)) = asked.items {
            items_of_whole(&mut shaped, f, name, p.part)?;
        }
        d.insert("claims".into(), Value::Array(shaped));
        // (select mode gives the layers asked for, and nothing beside them)
        if shape.mode != "select" {
            let volts = volts::of_lines(lines, &p.analog, cap.tick_hz);
            let mut found = findings::of(&claims, lines, &volts, rate, p.ticks, window);
            if window.is_none() {
                let used: Vec<&str> = claims
                    .iter()
                    .flat_map(|c| c.roles.values())
                    .map(|l| l.as_str())
                    .collect();
                let does = other_lines::of(lines, &p.analog, asked.pins, &used, rate);
                findings::of_other_lines(&does, lines, rate, &mut found);
                if !does.is_empty() || claims.is_empty() {
                    d.insert("other_lines".into(), Value::Array(does));
                }
            }
            if !found.is_empty() {
                d.insert("findings".into(), Value::Array(found));
            }
        }
        if let Some((a, b)) = window {
            d.insert("window".into(), json!([a, b]));
        }
        let relations = relations_shaped(relations, &shape);
        if !relations.is_empty() {
            d.insert("relations".into(), Value::Array(relations));
        }
        if let Some(x) = seg {
            d.insert("segment".into(), x);
        }
        if let Some(x) = events {
            d.insert("events".into(), Value::Array(x));
        }
        // the channels not read as logic (an analog one read at a threshold is; those not asked for are not told)
        let skipped: Vec<Value> = p
            .skipped
            .iter()
            .filter(|x| {
                let name = x["name"].as_str().unwrap_or("");
                !asked.thresholds.at.iter().any(|(t, _, _)| t == name)
                    && !found.contains_key(name)
                    && asked
                        .pins
                        .filter(|ps| !ps.is_empty())
                        .is_none_or(|ps| ps.iter().any(|q| q == name))
            })
            .cloned()
            .collect();
        if !found.is_empty() {
            d.insert("thresholds_found".into(), Value::Object(found));
        }
        if !skipped.is_empty() {
            d.insert("skipped_channels".into(), Value::Array(skipped));
        }
        parts.push(Value::Object(d));
    }
    if let Some(k) = part
        && parts.is_empty()
    {
        return Err(at(format!("part {k} of {}", cap.n_parts)));
    }
    Ok(
        json!({"format": FORMAT, "wireskein": env!("CARGO_PKG_VERSION"), "hints": hints,
              "capture": capture, "parts": parts}),
    )
}

/// A file's SHA-256, read a block at a time.
pub fn sha256_of(path: &Path) -> Result<String, String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut h = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let k = f.read(&mut buf).map_err(|e| e.to_string())?;
        if k == 0 {
            break;
        }
        h.update(&buf[..k]);
    }
    Ok(h.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// The SHA-256 of bytes held in memory (a file opened from its bytes), as `sha256_of` gives a file's.
pub fn sha256_bytes(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    h.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// "300us", "1.5ms", "2s", "0.001" as seconds.
pub fn seconds(t: &str) -> Option<f64> {
    let t = t.trim();
    let k = t.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(t.len());
    let mult = match t[k..].trim() {
        "ns" => 1e-9,
        "us" | "µs" => 1e-6,
        "ms" => 1e-3,
        "s" | "" => 1.0,
        _ => return None,
    };
    Some(t[..k].parse::<f64>().ok()? * mult)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_window_keeps_the_bits_inside_it() {
        // (Python's `export._window`: a clocked reading's `t` and each row of `values` alike)
        let lay: Map<String, Value> = serde_json::from_value(json!({
            "bits": {"clock": "SCL", "data": ["SDA"], "t": [5, 10, 15, 20], "values": [[1, 0, 1, 1]], "deglitch": 0},
            "frames": [{"s": 5, "e": 10, "bits": 2}, {"s": 15, "e": 20, "bits": 2}],
        }))
        .unwrap();
        let w = windowed(lay, 10, 20);
        assert_eq!(w["bits"]["t"], json!([10, 15]));
        assert_eq!(w["bits"]["values"], json!([[0, 1]]));
        assert_eq!(w["bits"]["clock"], json!("SCL"));
        assert_eq!(w["frames"], json!([{"s": 15, "e": 20, "bits": 2}]));
    }

    #[test]
    fn a_final_document_leaves_the_sampled_layers_unread() {
        let raw = wireskein_core::claim::raw(
            r#"{"bits":{"t":[1,2]},"frames":[{"s":1,"e":2,"bits":2}],"words":[],"transactions":[{"s":0,"e":3}],"devices":[]}"#
                .into(),
        );
        let lay = order::layers_without(&raw, order::sampled_layers("i2c"));
        assert_eq!(lay.keys().collect::<Vec<_>>(), ["devices", "transactions"]);
        assert_eq!(lay["transactions"], json!([{"s": 0, "e": 3}]));
        assert_eq!(order::layers_without(&raw, &[]).len(), 5);
    }

    #[test]
    fn a_reading_of_fewer_frames_than_it_cut_holds_the_claim() {
        // (Python's `decode.read_fit`: the counts from the reader's own `frames` and `matched`, or I2C's `frames_fit`)
        let ev = |v: Value| -> Map<String, Value> { serde_json::from_value(v).unwrap() };
        let no = Map::new();
        let held = |e: Value| held_by_reading(&read_fit("rvswd", &ev(e), &no));
        let r = read_fit(
            "rvswd",
            &ev(json!({"frames": 100, "matched": 95, "parity_ok": 1.0})),
            &no,
        );
        assert_eq!((r["framed"].clone(), r["fit"].clone()), (json!(100), json!(95)));
        assert!(!held_by_reading(&r));
        assert!(held(json!({"frames": 100, "matched": 94})));
        assert!(held(json!({"frames": 100, "matched": 100, "bit_coverage": 0.94})));
        assert!(!held(json!({"frames": 100, "matched": 100, "bit_coverage": 0.95})));
        let i2c = read_fit("i2c", &ev(json!({"frames": 20, "frames_fit": 18})), &no);
        assert_eq!((i2c["framed"].clone(), i2c["fit"].clone()), (json!(20), json!(18)));
        assert!(held_by_reading(&i2c));
        assert!(read_fit("uart", &ev(json!({"chars": 10})), &no).is_empty());
        // (SPI: of the windows the capture holds whole, a window it cuts no frame to tell a reading by)
        let spi = read_fit(
            "spi",
            &ev(json!({"frames": 21, "frames_whole": 20, "frames_fit": 19})),
            &no,
        );
        assert_eq!((spi["framed"].clone(), spi["fit"].clone()), (json!(20), json!(19)));
        assert!(!held_by_reading(&spi));
        // the memory runs: 19 of 20 holding together keeps it, 18 not
        assert!(!held_by_reading(&ev(json!({"dm_checked": 20, "dm_broken": 1}))));
        assert!(held_by_reading(&ev(json!({"dm_checked": 20, "dm_broken": 2}))));
        assert!(held_by_reading(&ev(
            json!({"framed": 100, "fit": 100, "dm_checked": 20, "dm_broken": 2})
        )));
    }

    #[test]
    fn memory_read_in_runs_holds_together_where_the_address_moves_on_as_read() {
        // (Python's `riscv_dm.address_runs`: data1 written, an Access Memory read with postincrement, a burst of
        // data0 with autoexec on, the last word read with it off, data1 written where the run left it)
        let run = |at: u64, words: usize| -> Vec<Value> {
            vec![
                json!({"op": "W", "addr": 0x18, "data": 1, "ok": true}),
                json!({"op": "W", "addr": 0x05, "data": at, "ok": true}),
                json!({"op": "W", "addr": 0x17, "data": 0x0228_0000u64, "ok": true}),
                json!({"op": "BURST", "addr": 0x04, "data": vec![0; words], "ok": true}),
                json!({"op": "W", "addr": 0x18, "data": 0, "ok": true}),
                json!({"op": "R", "addr": 0x04, "data": 7, "ok": true}),
            ]
        };
        let mut tx: Vec<Value> = (0..4).flat_map(|k| run(0x0800_0000 + 64 * k, 15)).collect();
        tx.push(json!({"op": "W", "addr": 0x05, "data": 0x0800_0100u64, "ok": true}));
        assert_eq!(address_runs(&tx), (4, 0));
        // a burst a word short: the next address is not where the reading leaves it
        tx[9] = json!({"op": "BURST", "addr": 0x04, "data": vec![0; 14], "ok": true});
        assert_eq!(address_runs(&tx), (4, 1));
        // a burst not read at all: its run reads one word, the address moved on 16 (within twice the longest run)
        tx.remove(9);
        assert_eq!(address_runs(&tx), (4, 1));
        // a run started elsewhere is not checked
        let mut far = run(0x0800_0000, 15);
        far.push(json!({"op": "W", "addr": 0x05, "data": 0x2000_0000u64, "ok": true}));
        assert_eq!(address_runs(&far), (0, 0));
    }

    #[test]
    fn an_upper_readings_checks_hold_the_claim_as_the_dms_do() {
        // (Python's `_upper.checks`: SD's CRC7 on CMD0 / CMD8, and on everything once CMD59 turned CRC on; a device
        // pack the bus fits: its commands known or not, its CRCs)
        let sd = |crc: [bool; 4], block: bool| {
            serde_json::from_value::<Map<String, Value>>(json!({"sd": [
                {"cmd": "CMD0", "arg": 0, "r1": 1, "crc_ok": crc[0]},
                {"cmd": "CMD13", "arg": 0, "r1": 1, "crc_ok": crc[1]},
                {"cmd": "CMD59", "arg": 1, "r1": 1, "crc_ok": crc[2]},
                {"cmd": "CMD17", "arg": 9, "r1": 0, "crc_ok": crc[3],
                 "blocks": [{"token": 254, "len": 512, "crc_ok": block}, {"token": 254, "len": 3, "crc_ok": null}]},
            ]}))
            .unwrap()
        };
        // (CMD13's CRC before CRC is on, and CMD59's own, are not the card's to check)
        assert_eq!(upper_checks(&sd([true, false, false, true], true)), (3, 0));
        assert_eq!(upper_checks(&sd([true, true, true, false], false)), (3, 2));
        let r = read_fit("spi", &Map::new(), &sd([true, true, true, false], false));
        assert_eq!(
            (r["upper_checked"].clone(), r["upper_broken"].clone()),
            (json!(3), json!(2))
        );
        assert!(held_by_reading(&r));
        let dev = |level: &str| {
            serde_json::from_value::<Map<String, Value>>(json!({"devices": [{"device": "SHT3x", "level": level,
                "evidence": {"known_commands": 18, "unknown_commands": 1, "crc_passed": 20, "crc_failed": 1}}]}))
            .unwrap()
        };
        assert_eq!(upper_checks(&dev("identified")), (40, 2));
        assert_eq!(upper_checks(&dev("address_only")), (0, 0));
        assert!(!held_by_reading(&read_fit("i2c", &Map::new(), &dev("identified"))));
        assert!(read_fit("i2c", &Map::new(), &dev("none")).is_empty());
    }
}
