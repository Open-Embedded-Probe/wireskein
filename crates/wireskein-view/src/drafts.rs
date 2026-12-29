//! Definitions written in the app (bench/notes/2026-11-25-gui-study.ja.md §18.140): the tables a definitions
//! directory holds (docs/extending.md §2), written in the analysis settings and put on the recording open at once,
//! as a directory chosen there is.
//!
//! A draft is a file of that directory as a path in it and a text: a device pack (`devices/<bus>/.../x.toml`,
//! wireskein-device/1), a protocol of one's own (`protocols/x.toml`, wireskein-protocol/1), a marker dialect
//! (`markers/x.toml`, wireskein-marker-dialect/1). They are the app's, as the directories are (every tab's, kept
//! with its settings), not the recording's. Only tables: no code of the user's runs.
//!
//! - **Device packs** are read by the analysis here, as the packs of a directory chosen in the browser are
//!   (`hints::definitions_from_files`, `device_packs` in analyze's hints): in both apps.
//! - **Protocol tables** are read by the core's `wireskein_core::declared` (Python's `wireskein._declared` in Rust,
//!   compared with it by tests/test_tables.py): in both apps. The analysis job runs them after the engine, as
//!   `wireskein --definitions DIR analyze` does (its upper stage): the buses whose protocol a table rides on are
//!   given, their lowest layers only, and what each table found on each bus comes back: a table whose checks give it
//!   a score of [`SHOWN`] or more becomes a layer of that bus (its messages as rows), and every table's outcome is
//!   kept in the part (`"tables"`: `Analysis::tables`). A bus a table holds on is raised as Python's analyze raises
//!   it (its score by the table's support, its margin as much, its verdict made again: [`raise`]). A [`TablesProvider`] set stands in for the core (the desktop
//!   app's `WIRESKEIN_TABLES=python`: Python's `python -m wireskein.tables --serve`, `drafts_process`, to compare).
//! - **Marker dialects** read the marker lines a DUT or a tool sends on a UART (docs/markers.md §3.2): after the
//!   tables, the analysis job finds the marker stream among the UART buses of the part with WireSkein's `heading` and
//!   the dialects in use, as `wireskein --definitions DIR segments` does (`wireskein_analysis::segments::find`), and
//!   puts its segments on that bus as layers, a level each ([`markers_on`]); what each dialect did is kept in the part
//!   (`"segments"`: `Analysis::segments`). Not in what is written out (the analysis document has no segments: they
//!   are `wireskein segments`'s). Nothing is done without a dialect of the user's.
//!
//! The request and its answer (`wireskein-tables/1`, `wireskein_core::declared`, src/wireskein/tables.py):
//!
//! ```text
//! {"format": "wireskein-tables/1", "tables": [{"path", "text"}], "tick_hz": HZ,
//!  "claims": [{"protocol", "roles", "params", "score", "layers"}]}       the buses' lowest layers only
//! -> {"tables": [{"path", "name"} | {"path", "error"}],
//!     "claims": [{NAME: {"messages", "checks_passed", "checks_failed", "score"[, "error"]}}],   one a bus given
//!     "relations": [{"protocol", "roles", "score", "messages", "user": true, ...}]}            on UART pairs
//! ```

use crate::hints::DefinitionFile;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::sync::{Arc, Mutex};

/// The most text a draft holds.
pub const MAX_TEXT: usize = 64 * 1024;
/// The most drafts.
pub const MAX_DRAFTS: usize = 32;
/// The name of the definitions the drafts make (as a directory's name is shown).
pub const NAME: &str = "written here";
/// The score at which a protocol's reading is shown (Python's `_upper.SHOWN`).
pub const SHOWN: f64 = 0.3;
/// The request's and answer's format.
pub const FORMAT: &str = "wireskein-tables/1";
/// The key of analyze's hints the protocol tables ride in, to the analysis job (taken out before the engine).
pub const HINTS_KEY: &str = "protocol_tables";
/// The key of analyze's hints the marker dialects ride in, as the tables do.
pub const DIALECTS_KEY: &str = "marker_dialects";
/// The key of analyze's hints the marker stream chosen rides in (`MarkerStream`), as the dialects do.
pub const STREAM_KEY: &str = "marker_stream";
/// The key of analyze's hints the one segment analysed rides in (its path, a glob as `analyze --segment` takes).
pub const SEGMENT_KEY: &str = "segment";

/// The marker stream chosen on the screen (`wireskein segments --markers '{"pin", "dialect"}'`): the UART line its
/// marker lines are on and the dialect they are read with, each None to be found (the one whose lines match most).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkerStream {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pin: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dialect: Option<String>,
}

impl MarkerStream {
    /// As `segments::find` takes it.
    pub fn hint(&self) -> Value {
        json!({"pin": self.pin, "dialect": self.dialect})
    }
}

/// The marker stream chosen, taken out of analyze's hints.
pub fn take_stream(hints: &mut Value) -> Option<MarkerStream> {
    hints
        .as_object_mut()
        .and_then(|m| m.remove(STREAM_KEY))
        .and_then(|v| serde_json::from_value(v).ok())
}

/// The segment analysed, taken out of analyze's hints.
pub fn take_segment(hints: &mut Value) -> Option<String> {
    hints
        .as_object_mut()
        .and_then(|m| m.remove(SEGMENT_KEY))
        .and_then(|v| v.as_str().map(String::from))
}
/// The actions of a marker dialect's lines (docs/markers.md §4).
pub const ACTIONS: [&str; 5] = ["heading", "begin", "end", "point", "attr"];
/// The buses a protocol table rides on (Python's `_declared`: byte streams, frames, a UART pair).
pub const OVER: [&str; 7] = ["uart", "spi", "i2c", "can", "lin", "dmx512", "uart_pair"];
/// The lowest layers of a bus a table reads (the analysis format's).
const LOW: [&str; 5] = ["bytes", "transfers", "transactions", "frames", "packets"];

/// What a draft is, as its path and text say.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum DraftKind {
    /// a device pack: its bus and its device's name
    Device { bus: String, name: String },
    /// a protocol of one's own: its name and the buses it rides on
    Protocol { name: String, over: Vec<String> },
    /// a marker dialect: its name
    Markers { name: String },
}

/// A protocol's or an addition's name: owner.name, each a lowercase letter then lowercase letters, digits and `_`
/// (Python's `plugins.NAME`).
pub fn owner_name(s: &str) -> bool {
    let word = |w: &str| {
        let mut c = w.chars();
        c.next().is_some_and(|x| x.is_ascii_lowercase())
            && c.all(|x| x.is_ascii_lowercase() || x.is_ascii_digit() || x == '_')
    };
    s.split_once('.').is_some_and(|(a, b)| word(a) && word(b))
}

/// A draft checked before it is kept: its path (a place in a definitions directory), its size, its text a table of
/// the kind its place holds. What only Python reads in a protocol table (its fields, checks, patterns) is checked
/// where it runs (its outcome).
pub fn check(path: &str, text: &str) -> Result<DraftKind, String> {
    let parts: Vec<&str> = path.split('/').collect();
    if path.contains('\\')
        || parts.iter().any(|p| p.is_empty() || *p == "." || *p == "..")
        || !path.ends_with(".toml")
        || path.len() > 200
    {
        return Err(format!(
            "{path}: a place in a definitions directory, as devices/<bus>/<name>.toml, protocols/<name>.toml or \
             markers/<name>.toml"
        ));
    }
    if text.len() > MAX_TEXT {
        return Err(format!("{path}: more than {} KiB", MAX_TEXT / 1024));
    }
    let doc: toml::Table = toml::from_str(text).map_err(|e| format!("{path}: {}", e.message()))?;
    let format = doc.get("format").and_then(|v| v.as_str()).unwrap_or("");
    let want = |f: &str| {
        if format == f {
            Ok(())
        } else {
            Err(format!("{path}: format must be {f:?}"))
        }
    };
    match parts[..] {
        ["devices", bus, .., _] if parts.len() >= 3 => {
            want("wireskein-device/1")?;
            let dev = doc
                .get("device")
                .and_then(|v| v.as_table())
                .ok_or_else(|| format!("{path}: no [device]"))?;
            let b = dev.get("bus").and_then(|v| v.as_str()).unwrap_or("");
            if b != bus {
                return Err(format!("{path}: [device] bus is {b:?}, its folder {bus:?}"));
            }
            if wireskein_core::devices::pack_bus(text).as_deref() != Some(bus) {
                return Err(format!("{path}: its [device] is not read (format and [device] first)"));
            }
            let name = dev
                .get("name")
                .and_then(|v| v.as_str())
                .ok_or_else(|| format!("{path}: [device] has no name"))?;
            Ok(DraftKind::Device {
                bus: bus.into(),
                name: name.into(),
            })
        }
        ["protocols", _] => {
            want("wireskein-protocol/1")?;
            let name = doc.get("name").and_then(|v| v.as_str()).unwrap_or("");
            if !owner_name(name) {
                return Err(format!(
                    "{path}: a protocol's name is its owner's namespace and its own, owner.name (lowercase letters, \
                     digits and _): {name:?}"
                ));
            }
            let over: Vec<String> = doc
                .get("over")
                .and_then(|v| v.as_array())
                .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                .unwrap_or_default();
            if over.is_empty() || over.iter().any(|b| !OVER.contains(&b.as_str())) {
                return Err(format!("{path}: over names buses among {}", OVER.join(", ")));
            }
            let (frame, lines) = (doc.contains_key("frame"), doc.contains_key("lines"));
            if frame == lines {
                return Err(format!("{path}: one of [frame] and [lines]"));
            }
            let pair = over.iter().any(|b| b == "uart_pair");
            if lines && over.iter().any(|b| b != "uart_pair") {
                return Err(format!("{path}: [lines] rides on uart_pair"));
            }
            if frame && pair {
                return Err(format!(
                    "{path}: [frame] rides on byte streams and frames, not uart_pair"
                ));
            }
            Ok(DraftKind::Protocol {
                name: name.into(),
                over,
            })
        }
        ["markers", _] => {
            want("wireskein-marker-dialect/1")?;
            let name = doc
                .get("dialect")
                .and_then(|v| v.get("name"))
                .and_then(|v| v.as_str())
                .ok_or_else(|| format!("{path}: [dialect] has no name"))?;
            if !owner_name(name) {
                return Err(format!(
                    "{path}: a marker dialect's name is its owner's namespace and its own, owner.name (lowercase \
                     letters, digits and _): {name:?}"
                ));
            }
            let markers = doc.get("marker").and_then(|v| v.as_array());
            if markers.is_none_or(|m| m.is_empty()) {
                return Err(format!("{path}: no [[marker]]"));
            }
            for m in markers.into_iter().flatten() {
                let a = m.get("action").and_then(|v| v.as_str()).unwrap_or("");
                if !ACTIONS.contains(&a) {
                    return Err(format!(
                        "{path}: a marker's action is one of {}: {a:?}",
                        ACTIONS.join(", ")
                    ));
                }
            }
            // its patterns as the segments read them (Rust's regex)
            dialect_json(&doc).map_err(|e| format!("{path}: {e}"))?;
            Ok(DraftKind::Markers { name: name.into() })
        }
        _ => Err(format!(
            "{path}: a definitions directory holds devices/<bus>/.../<name>.toml, protocols/<name>.toml and \
             markers/<name>.toml (a protocol on the wire itself is the analysis engine's: docs/protocols.md §5)"
        )),
    }
}

/// The drafts with one put in (in place of one at its path), checked: its kind, and no name twice among them.
pub fn put(drafts: &[DefinitionFile], path: &str, text: &str) -> Result<Vec<DefinitionFile>, String> {
    let path = path.trim().trim_start_matches("./");
    let kind = check(path, text)?;
    let mut out: Vec<DefinitionFile> = drafts.to_vec();
    match out.iter_mut().find(|d| d.path == path) {
        Some(d) => d.text = text.into(),
        None => {
            if out.len() >= MAX_DRAFTS {
                return Err(format!("{MAX_DRAFTS} drafts at most"));
            }
            out.push(DefinitionFile {
                path: path.into(),
                text: text.into(),
            });
        }
    }
    if let DraftKind::Protocol { name, .. } = &kind
        && let Some(o) = out.iter().find(|d| {
            d.path != path && matches!(check(&d.path, &d.text), Ok(DraftKind::Protocol { name: n, .. }) if n == *name)
        })
    {
        return Err(format!("{path}: {name} is declared in {} too", o.path));
    }
    Ok(out)
}

/// The drafts the analysis reads as a directory's device packs (`hints::definitions_from_files`).
pub fn definitions(drafts: &[DefinitionFile]) -> Option<crate::hints::Definitions> {
    let packs: Vec<DefinitionFile> = drafts
        .iter()
        .filter(|d| matches!(check(&d.path, &d.text), Ok(DraftKind::Device { .. })))
        .cloned()
        .collect();
    (!packs.is_empty()).then(|| crate::hints::definitions_from_files(NAME, &packs))
}

/// A table's place in its definitions directory (`protocols/x.toml`) from its path among the tables run (a
/// directory's `defs/protocols/x.toml`, `hints::protocol_tables`; a draft's is its place).
pub fn place(path: &str) -> &str {
    let mut it = path.rmatch_indices('/');
    match (it.next(), it.next()) {
        (Some(_), Some((i, _))) if path[i + 1..].starts_with("protocols/") || path[i + 1..].starts_with("markers/") => {
            &path[i + 1..]
        }
        _ => path,
    }
}

/// A marker dialect's table as the segments take it (`wireskein_analysis::segments::dialects`): its name and the
/// dialect ready to match, or why not (a pattern Rust's regex does not read).
fn dialect_json(doc: &toml::Table) -> Result<wireskein_analysis::segments::Dialect, String> {
    let name = doc
        .get("dialect")
        .and_then(|v| v.get("name"))
        .and_then(|v| v.as_str())
        .unwrap_or("?")
        .to_string();
    let v = serde_json::to_value(doc).map_err(|e| e.to_string())?;
    let mut m = Map::new();
    m.insert(name, v);
    wireskein_analysis::segments::dialects(&Value::Object(m))?
        .pop()
        .ok_or_else(|| "no dialect".to_string())
}

/// A marker dialect's text, a file `name` of a definitions directory's `markers/`, checked as one written here is
/// (`check`: its format, `owner.name`, its markers' actions, its patterns Rust's regex reads) -> its name and its
/// table as `wireskein_analysis::segments::dialects` takes it (the command line's `--definitions DIR`); else why not
/// (without the place).
pub fn dialect_value(name: &str, text: &str) -> Result<(String, Value), String> {
    let place = format!("markers/{name}");
    let strip = |e: String| e.strip_prefix(&format!("{place}: ")).map(String::from).unwrap_or(e);
    let n = match check(&place, text).map_err(strip)? {
        DraftKind::Markers { name } => name,
        _ => return Err("not a marker dialect".into()),
    };
    let doc: toml::Table = toml::from_str(text).map_err(|e| e.message().to_string())?;
    Ok((n, serde_json::to_value(&doc).map_err(|e| e.to_string())?))
}

/// The marker dialects among the drafts (those checked).
pub fn dialects(drafts: &[DefinitionFile]) -> Vec<DefinitionFile> {
    drafts
        .iter()
        .filter(|d| matches!(check(&d.path, &d.text), Ok(DraftKind::Markers { .. })))
        .cloned()
        .collect()
}

/// The marker dialects a job carries taken out of analyze's hints.
pub fn take_dialects(hints: &mut Value) -> Vec<DefinitionFile> {
    hints
        .as_object_mut()
        .and_then(|m| m.remove(DIALECTS_KEY))
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default()
}

/// What the marker dialects did on a part: each one read or not, and the marker stream found.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MarkersRun {
    pub dialects: Vec<DialectRead>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub found: Option<MarkersFound>,
}

/// A dialect given: its name, or why it was not used.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DialectRead {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// The marker stream found (`segments::find`): on which bus, read with which dialect, how much.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MarkersFound {
    /// the claim the stream is on, and it as said ("uart data=D0")
    pub claim: usize,
    pub bus: String,
    pub dialect: String,
    /// its lines of text, those that are markers
    pub lines: usize,
    pub markers: usize,
    pub segments: usize,
    /// the problems the segments have (not closed, an end of another's; docs/markers.md §1)
    pub problems: usize,
    /// the segments in order, each before its children (the list the screen offers to analyse one of)
    #[serde(default)]
    pub list: Vec<SegmentRow>,
    /// the stream as asked for (`MarkerStream`; None: found as the lines match most)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asked: Option<MarkerStream>,
}

/// A segment of the stream found, as listed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SegmentRow {
    /// its path (`analyze --segment PATH`)
    pub path: String,
    /// how deep (1: at the top)
    pub depth: usize,
    /// ticks from the end of its marker line to the start of the one closing it
    pub s: i64,
    pub e: i64,
    /// its problems (not closed, an end of another's)
    pub problems: usize,
}

/// The marker dialects given read as the segments take them: WireSkein's `heading` first, then these in their order
/// (one whose name came before refused), with what became of each.
pub fn dialects_read(dialects: &[DefinitionFile]) -> (Vec<wireskein_analysis::segments::Dialect>, Vec<DialectRead>) {
    use wireskein_analysis::segments;
    let mut ds = segments::dialects(&segments::heading()).unwrap_or_default();
    let mut said = vec![];
    for f in dialects {
        let got = check(place(&f.path), &f.text).and_then(|_| {
            let doc: toml::Table = toml::from_str(&f.text).map_err(|e| e.message().to_string())?;
            let d = dialect_json(&doc)?;
            match ds.iter().any(|x| x.name == d.name) {
                true => Err(format!("{}: {} is declared twice", f.path, d.name)),
                false => Ok(d),
            }
        });
        said.push(match got {
            Ok(d) => {
                let r = DialectRead {
                    path: f.path.clone(),
                    name: Some(d.name.clone()),
                    error: None,
                };
                ds.push(d);
                r
            }
            Err(e) => DialectRead {
                path: f.path.clone(),
                name: None,
                error: Some(e),
            },
        });
    }
    (ds, said)
}

/// The marker dialects run on an analysis document's first part (in place): WireSkein's `heading` and these (in
/// their order; one whose name came before refused) given to `segments::find` over the part's UART buses (their
/// `bytes` and `baud`, as `wireskein segments` reads them); the segments of the stream found put on its bus as layers,
/// one a level (`"<dialect> <level>"`, each segment a message from the end of its marker line to the start of the one
/// that closes it, its path as its text, `warn` with its problems); what was done kept as the part's `"segments"`.
/// Nothing is done without a dialect given (`markers_with` for a stream chosen).
pub fn markers_on(doc: &mut Value, dialects: &[DefinitionFile], tick_hz: f64, n_ticks: i64) {
    markers_with(doc, dialects, None, tick_hz, n_ticks);
}

/// `markers_on` with the marker stream chosen on the screen (`MarkerStream`: its line, its dialect; WireSkein's
/// `heading` read then even with no dialect given) -> the stream found (its tree), for a segment of it.
pub fn markers_with(
    doc: &mut Value,
    dialects: &[DefinitionFile],
    stream: Option<&MarkerStream>,
    tick_hz: f64,
    n_ticks: i64,
) -> Option<wireskein_analysis::segments::Found> {
    use wireskein_analysis::segments;
    if dialects.is_empty() && stream.is_none() {
        return None;
    }
    let part = doc
        .get_mut("parts")
        .and_then(|p| p.as_array_mut())
        .and_then(|a| a.first_mut())?;
    let (ds, said) = dialects_read(dialects);
    let mut run = MarkersRun {
        dialects: said,
        found: None,
    };
    let claims = part["claims"].as_array().cloned().unwrap_or_default();
    let empty = Map::new();
    let at: Vec<usize> = (0..claims.len())
        .filter(|&i| {
            let c = &claims[i];
            c["protocol"] == "uart"
                && c.get("bus").is_none_or(|b| b.is_null())
                && c["roles"]["data"].is_string()
                && c["layers"].is_object()
        })
        .collect();
    let us: Vec<segments::Uart> = at
        .iter()
        .map(|&i| segments::Uart {
            pin: claims[i]["roles"]["data"].as_str().unwrap_or(""),
            layers: claims[i]["layers"].clone(),
            params: claims[i]["params"].as_object().unwrap_or(&empty),
        })
        .collect();
    let hint = stream.map(|s| s.hint());
    let found = segments::find(&us, &ds, tick_hz, n_ticks, hint.as_ref());
    if let Some(f) = &found
        && let Some(k) = us.iter().position(|u| u.pin == f.pin).map(|j| at[j])
    {
        let d = &ds[f.dialect];
        let t = &f.tree;
        let mut levels: Vec<(String, Vec<Value>)> = vec![];
        let mut list = vec![];
        for i in t.walk().into_iter().filter(|&i| t.segs[i].kind != "root") {
            let g = &t.segs[i];
            let level = match &g.level {
                Value::String(s) => s.clone(),
                v => v.to_string(),
            };
            let name = format!("{} {level}", d.name);
            let path = t.path(i);
            let mut text = path.clone();
            if !g.attrs.is_empty() {
                text += &format!(" {}", Value::Object(g.attrs.clone()));
            }
            let end = g.end.unwrap_or(n_ticks);
            let mut m = json!({"s": g.begin, "e": (end - 1).max(g.begin), "path": path, "text": text});
            if !g.issues.is_empty() {
                let kinds: Vec<&str> = g.issues.iter().filter_map(|x| x["kind"].as_str()).collect();
                m["text"] = json!(format!("{text} ({})", kinds.join(", ")));
                m["level"] = json!("warn");
                m["issues"] = json!(g.issues);
            }
            let mut depth = 0;
            let mut up = g.parent;
            while let Some(u) = up {
                depth += 1;
                up = t.segs[u].parent;
            }
            list.push(SegmentRow {
                path: path.clone(),
                depth,
                s: g.begin,
                e: end,
                problems: g.issues.len(),
            });
            match levels.iter_mut().find(|(n, _)| *n == name) {
                Some((_, v)) => v.push(m),
                None => levels.push((name, vec![m])),
            }
        }
        if let Some(l) = part["claims"].get_mut(k).and_then(|c| c["layers"].as_object_mut()) {
            for (name, msgs) in levels {
                l.insert(name, json!({ "messages": msgs }));
            }
        }
        run.found = Some(MarkersFound {
            claim: k,
            bus: bus_text(&claims[k]),
            dialect: d.name.clone(),
            lines: f.lines,
            markers: f.markers,
            segments: t.segs.len() - 1,
            problems: t.segs.iter().map(|s| s.issues.len()).sum(),
            list,
            asked: stream.cloned(),
        });
    }
    part["segments"] = serde_json::to_value(&run).unwrap_or(Value::Null);
    found
}

/// The analysis of one segment of the stream found (`analyze --segment PATH`, its first match): the part's claims
/// made again over its ticks only (`claims`: the core's, shaped in "all" mode with that window), each keeping what
/// was put on the whole one (its score, margin and verdict as the tables raised them, the tables' and the segments'
/// layers); the part's `window` and `segment` as the command line gives them. -> why not, when no segment matches.
pub fn segment_on(
    doc: &mut Value,
    found: Option<&wireskein_analysis::segments::Found>,
    path: &str,
    windowed: &dyn Fn((i64, i64)) -> Vec<Value>,
    n_ticks: i64,
) -> Result<(), String> {
    let f = found.ok_or("no marker stream found (give --markers)")?;
    let Some(&h) = f.tree.select(path).first() else {
        return Err(format!(
            "no segment matches {}; see: wireskein segments CAPTURE",
            wireskein_io::j::py_str_repr(path)
        ));
    };
    let s = &f.tree.segs[h];
    let w = (s.begin, s.end.unwrap_or(n_ticks));
    let mut cs = windowed(w);
    let Some(part) = doc
        .get_mut("parts")
        .and_then(|p| p.as_array_mut())
        .and_then(|a| a.first_mut())
    else {
        return Ok(());
    };
    for (c, whole) in cs.iter_mut().zip(part["claims"].as_array().into_iter().flatten()) {
        for k in ["score", "margin", "verdict"] {
            if let Some(v) = whole.get(k) {
                c[k] = v.clone();
            }
        }
        if let (Some(lay), Some(all)) = (c["layers"].as_object_mut(), whole["layers"].as_object()) {
            for (k, v) in all {
                if !lay.contains_key(k) {
                    lay.insert(k.clone(), v.clone());
                }
            }
        }
    }
    part["claims"] = Value::Array(cs);
    part["window"] = json!([w.0, w.1]);
    part["segment"] = json!({"path": f.tree.path(h), "raw": s.raw, "issues": s.issues});
    Ok(())
}

/// The dialects given as `wireskein_analysis::segments::dialects` takes them (WireSkein's `heading` first; one whose
/// name came before left out, as `markers_on` refuses it).
pub fn dialects_value(dialects: &[DefinitionFile]) -> Value {
    let mut m = wireskein_analysis::segments::heading();
    for f in dialects {
        let name = f.path.rsplit('/').next().unwrap_or(&f.path);
        if let (Ok((n, v)), Some(o)) = (dialect_value(name, &f.text), m.as_object_mut())
            && !o.contains_key(&n)
        {
            o.insert(n, v);
        }
    }
    m
}

/// What a dialect did on a part, as its row says it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum DialectOutcome {
    /// not used: why
    Error { error: String },
    /// the marker stream here is read with it
    Chosen { found: MarkersFound },
    /// the marker stream here is read with another dialect
    Other { dialect: String },
    /// no marker stream here
    Nothing,
}

fn dialect_outcome(run: &MarkersRun, path: &str) -> Option<DialectOutcome> {
    let r = run.dialects.iter().find(|d| d.path == path)?;
    Some(match (&r.error, &r.name, &run.found) {
        (Some(e), _, _) => DialectOutcome::Error { error: e.clone() },
        (None, Some(n), Some(f)) if f.dialect == *n => DialectOutcome::Chosen { found: f.clone() },
        (None, _, Some(f)) => DialectOutcome::Other {
            dialect: f.dialect.clone(),
        },
        _ => DialectOutcome::Nothing,
    })
}

/// The protocol tables of a definitions directory as the settings list them under it: each its place, what it is
/// (or why it is not read) and what it did on this analysis (its outcome found by its path among the tables run).
pub fn table_rows(d: &crate::hints::Definitions, analysis: Option<&crate::analysis::Analysis>) -> Vec<DraftRow> {
    let one = std::slice::from_ref(d);
    let tables = d
        .tables
        .iter()
        .zip(crate::hints::protocol_tables(one))
        .map(|(t, r)| DraftRow {
            path: t.path.clone(),
            kind: check(&t.path, &t.text),
            run: analysis.and_then(|a| a.tables.iter().find(|x| x.path == r.path).cloned()),
            found_on: vec![],
            dialect: None,
        });
    let dialects = d
        .dialects
        .iter()
        .zip(crate::hints::marker_dialects(one))
        .map(|(t, r)| DraftRow {
            path: t.path.clone(),
            kind: check(&t.path, &t.text),
            run: None,
            found_on: vec![],
            dialect: analysis
                .and_then(|a| a.segments.as_ref())
                .and_then(|s| dialect_outcome(s, &r.path)),
        });
    tables.chain(dialects).collect()
}

/// The protocol tables among the drafts (those checked).
pub fn tables(drafts: &[DefinitionFile]) -> Vec<DefinitionFile> {
    drafts
        .iter()
        .filter(|d| matches!(check(&d.path, &d.text), Ok(DraftKind::Protocol { .. })))
        .cloned()
        .collect()
}

/// The drafts written into a directory as their places in it (a definitions directory for `wireskein
/// --definitions DIR`): each one checked again, its folders made, a file there written over; the files written.
#[cfg(feature = "native")]
pub fn write_dir(drafts: &[DefinitionFile], dir: &std::path::Path) -> Result<usize, String> {
    if drafts.is_empty() {
        return Err("no definitions written here".into());
    }
    for d in drafts {
        check(&d.path, &d.text)?;
    }
    for d in drafts {
        let p = dir.join(&d.path);
        if let Some(parent) = p.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        std::fs::write(&p, &d.text).map_err(|e| format!("{}: {e}", p.display()))?;
    }
    Ok(drafts.len())
}

/// Runs protocol tables on the buses of an analysis (the module doc's request, its answer).
pub trait TablesProvider: Send + Sync {
    fn run(&self, request: &Value) -> Result<Value, String>;
    /// What it keeps running stopped (the app ends).
    fn stop(&self) {}
}

static PROVIDER: Mutex<Option<Arc<dyn TablesProvider>>> = Mutex::new(None);

/// The provider the analysis jobs run protocol tables with from now on in place of the core (None: the core's).
pub fn set_provider(p: Option<Arc<dyn TablesProvider>>) {
    let mut g = PROVIDER.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(old) = g.take() {
        old.stop();
    }
    *g = p;
}

/// The provider in use.
pub fn provider() -> Option<Arc<dyn TablesProvider>> {
    PROVIDER.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// What the provider in use keeps running stopped (an app, as it ends).
pub fn stop() {
    if let Some(p) = provider() {
        p.stop();
    }
}

/// A table's outcome on a part: read or not, and what it found on each bus it rides on.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TableRun {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// why it did not run (not read, no provider here, the provider failed)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default)]
    pub on: Vec<TableOn>,
}

/// What a table found on a bus (or a UART pair).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct TableOn {
    /// the claim (an index of the part's claims); None: a UART pair (a relation)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim: Option<usize>,
    /// the bus as said: its protocol and its lines ("uart rx=D0")
    pub bus: String,
    pub messages: usize,
    pub passed: u64,
    pub failed: u64,
    pub score: f64,
    /// a layer of the bus now (its score at SHOWN or more)
    pub shown: bool,
    /// the bus's score before the tables and after (where they raised it)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raised: Option<[f64; 2]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// A verdict's rank: ambiguous, likely, confirmed.
fn rank(v: &str) -> u8 {
    match v {
        "confirmed" => 2,
        "likely" => 1,
        _ => 0,
    }
}

/// A claim of an analysis document raised to the score its tables gave it, as Python's upper stage raises a reading
/// (`_upper.finish`, the pairs' support; docs/protocols.md §1): its score, its margin by as much, its verdict made
/// again by the engine's rule (`wireskein_core::verdict`; the document keeps no rival, so a verdict never falls).
/// -> (before, after) where it rose.
pub fn raise(claim: &mut Value, score: f64) -> Option<[f64; 2]> {
    let before = claim["score"].as_f64()?;
    let after = (score * 1e4).round() / 1e4;
    if after <= before {
        return None;
    }
    let margin = claim["margin"].as_f64().unwrap_or(before) + (score - before);
    let margin = (margin * 1e4).round() / 1e4;
    let was = claim["verdict"].as_str().unwrap_or("ambiguous").to_string();
    let now = wireskein_core::verdict(score, margin, false);
    claim["score"] = json!(after);
    claim["margin"] = json!(margin);
    claim["verdict"] = json!(if rank(now) > rank(&was) { now } else { was.as_str() });
    Some([before, after])
}

/// The protocol tables a job carries taken out of analyze's hints (the engine never sees them).
pub fn take_tables(hints: &mut Value) -> Vec<DefinitionFile> {
    hints
        .as_object_mut()
        .and_then(|m| m.remove(HINTS_KEY))
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default()
}

fn bus_text(c: &Value) -> String {
    let roles = c["roles"]
        .as_object()
        .map(|o| {
            o.iter()
                .map(|(k, v)| format!("{k}={}", v.as_str().map(String::from).unwrap_or(v.to_string())))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .unwrap_or_default();
    format!("{} {roles}", c["protocol"].as_str().unwrap_or("?"))
        .trim()
        .to_string()
}

/// The protocol tables run on an analysis document's first part (in place): the buses they ride on given to the
/// core's `declared` (or to a provider in its place), each table's layer added where it shows, every table's outcome
/// kept as the part's `"tables"`.
pub fn run_on(doc: &mut Value, tables: &[DefinitionFile], tick_hz: f64, provider: Option<&dyn TablesProvider>) {
    if tables.is_empty() {
        return;
    }
    let Some(part) = doc
        .get_mut("parts")
        .and_then(|p| p.as_array_mut())
        .and_then(|a| a.first_mut())
    else {
        return;
    };
    let mut runs: Vec<TableRun> = tables
        .iter()
        .map(|t| TableRun {
            path: t.path.clone(),
            name: match check(place(&t.path), &t.text) {
                Ok(DraftKind::Protocol { name, .. }) => Some(name),
                _ => None,
            },
            ..Default::default()
        })
        .collect();
    let overs: Vec<String> = tables
        .iter()
        .filter_map(|t| match check(place(&t.path), &t.text) {
            Ok(DraftKind::Protocol { over, .. }) => Some(over),
            _ => None,
        })
        .flatten()
        .collect();
    let pair = overs.iter().any(|b| b == "uart_pair");
    let claims = part["claims"].as_array().cloned().unwrap_or_default();
    // the buses given: those a table rides on (a UART for a pair), not a target's (it shares another's bus)
    let given: Vec<usize> = (0..claims.len())
        .filter(|&i| {
            let c = &claims[i];
            let p = c["protocol"].as_str().unwrap_or("");
            c.get("bus").is_none_or(|b| b.is_null())
                && c["layers"].is_object()
                && (overs.iter().any(|b| b == p) || (pair && p == "uart"))
        })
        .collect();
    let sent: Vec<Value> = given
        .iter()
        .map(|&i| {
            let c = &claims[i];
            let mut low = Map::new();
            for k in LOW {
                if let Some(v) = c["layers"].get(k) {
                    low.insert(k.into(), v.clone());
                }
            }
            json!({"protocol": c["protocol"], "roles": c["roles"], "params": c["params"],
                   "score": c["score"], "layers": low})
        })
        .collect();
    let req = json!({"format": FORMAT, "tables": tables, "tick_hz": tick_hz, "claims": sent});
    let answer = match provider {
        Some(pr) => pr.run(&req),
        None => Ok(wireskein_core::declared::run(&req)),
    }
    .and_then(|a| match a.get("error").and_then(|e| e.as_str()) {
        Some(e) => Err(e.to_string()),
        None => Ok(a),
    });
    match answer {
        Err(e) => {
            for r in runs.iter_mut() {
                r.error = Some(e.clone());
            }
        }
        Ok(a) => {
            for (r, t) in runs.iter_mut().zip(a["tables"].as_array().into_iter().flatten()) {
                if let Some(e) = t.get("error").and_then(|e| e.as_str()) {
                    r.error = Some(e.into());
                }
                if let Some(n) = t.get("name").and_then(|e| e.as_str()) {
                    r.name = Some(n.into());
                }
            }
            let by_name =
                |runs: &mut Vec<TableRun>, name: &str| runs.iter().position(|r| r.name.as_deref() == Some(name));
            let found: Vec<Value> = a["claims"].as_array().cloned().unwrap_or_default();
            let mut layers_added: Vec<(usize, String, Value)> = vec![];
            for (k, users) in found.iter().enumerate() {
                let Some(&i) = given.get(k) else { break };
                for (name, m) in users.as_object().into_iter().flatten() {
                    let score = m["score"].as_f64().unwrap_or(0.0);
                    let msgs = m["messages"].as_array().cloned().unwrap_or_default();
                    let on = TableOn {
                        claim: Some(i),
                        bus: bus_text(&claims[i]),
                        messages: msgs.len(),
                        passed: m["checks_passed"].as_u64().unwrap_or(0),
                        failed: m["checks_failed"].as_u64().unwrap_or(0),
                        score,
                        shown: score >= SHOWN,
                        error: m.get("error").and_then(|e| e.as_str()).map(String::from),
                        raised: None,
                    };
                    if on.shown {
                        layers_added.push((
                            i,
                            name.clone(),
                            json!({"messages": msgs, "checks_passed": on.passed, "checks_failed": on.failed}),
                        ));
                    }
                    if let Some(j) = by_name(&mut runs, name) {
                        runs[j].on.push(on);
                    }
                }
            }
            if let Some(cs) = part["claims"].as_array_mut() {
                for (i, name, layer) in layers_added {
                    if let Some(l) = cs.get_mut(i).and_then(|c| c["layers"].as_object_mut()) {
                        l.insert(name, layer);
                    }
                }
                // the buses raised by the tables that held on them (the answer's scores, a bus given each; a
                // provider's answer without them raises none)
                for (k, &i) in given.iter().enumerate() {
                    let Some(s) = a["scores"].get(k).and_then(|v| v.as_f64()) else {
                        continue;
                    };
                    if let Some(r) = cs.get_mut(i).and_then(|c| raise(c, s)) {
                        for o in runs.iter_mut().flat_map(|r| r.on.iter_mut()) {
                            if o.claim == Some(i) {
                                o.raised = Some(r);
                            }
                        }
                    }
                }
            }
            let rels: Vec<Value> = a["relations"].as_array().cloned().unwrap_or_default();
            for r in &rels {
                let name = r["protocol"].as_str().unwrap_or("");
                let score = r["score"].as_f64().unwrap_or(0.0);
                if let Some(j) = by_name(&mut runs, name) {
                    runs[j].on.push(TableOn {
                        claim: None,
                        bus: bus_text(&json!({"protocol": "uart_pair", "roles": r["roles"]})),
                        messages: r["messages"].as_array().map(|m| m.len()).unwrap_or(0),
                        passed: r["checks_passed"].as_u64().unwrap_or(0),
                        failed: r["checks_failed"].as_u64().unwrap_or(0),
                        score,
                        shown: score >= SHOWN,
                        error: None,
                        raised: None,
                    });
                }
            }
            let shown: Vec<Value> = rels
                .into_iter()
                .filter(|r| r["score"].as_f64().unwrap_or(0.0) >= SHOWN)
                .collect();
            if !shown.is_empty() {
                match part["relations"].as_array_mut() {
                    Some(a) => a.extend(shown),
                    None => part["relations"] = Value::Array(shown),
                }
            }
        }
    }
    part["tables"] = serde_json::to_value(&runs).unwrap_or(Value::Null);
}

/// A draft as the settings list it: its place, what it is (or why it is not read), and what it did on the
/// recording open.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct DraftRow {
    pub path: String,
    /// what it is; Err: why it is not read
    pub kind: Result<DraftKind, String>,
    /// a protocol table's outcome on the part analysed (None: not analysed with it yet)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub run: Option<TableRun>,
    /// a device pack's device found on these buses (the claims' titles)
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub found_on: Vec<String>,
    /// a marker dialect's outcome on the part analysed (None: not analysed with it yet)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dialect: Option<DialectOutcome>,
}

/// The drafts as the settings list them, with what they did on this analysis.
pub fn rows(drafts: &[DefinitionFile], analysis: Option<&crate::analysis::Analysis>) -> Vec<DraftRow> {
    drafts
        .iter()
        .map(|d| {
            let kind = check(&d.path, &d.text);
            let run = analysis.and_then(|a| a.tables.iter().find(|r| r.path == d.path).cloned());
            let found_on = match (&kind, analysis) {
                (Ok(DraftKind::Device { name, .. }), Some(a)) => a
                    .claims
                    .iter()
                    .filter(|c| c.layers.iter().any(|l| l.name == *name))
                    .map(|c| c.title())
                    .collect(),
                _ => vec![],
            };
            let dialect = match (&kind, analysis.and_then(|a| a.segments.as_ref())) {
                (Ok(DraftKind::Markers { .. }), Some(s)) => dialect_outcome(s, &d.path),
                _ => None,
            };
            DraftRow {
                path: d.path.clone(),
                kind,
                run,
                found_on,
                dialect,
            }
        })
        .collect()
}

/// How a line of a draft's row reads.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Tone {
    Pass,
    Dim,
    Warn,
    Fail,
}

impl DraftRow {
    /// Its row's lines as both apps show them: what it is, then what it did (each bus a line) or why not.
    pub fn lines(&self, lang: crate::text::Lang) -> Vec<(Tone, String)> {
        let tr = |k: &str| crate::text::tr(k, lang).to_string();
        let mut out = vec![];
        match &self.kind {
            Err(e) => out.push((Tone::Fail, e.clone())),
            Ok(DraftKind::Markers { name }) => {
                out.push((Tone::Dim, format!("{} {name}", tr("ui.draft_dialect"))));
                match &self.dialect {
                    None => out.push((Tone::Dim, tr("ui.draft_waiting"))),
                    Some(DialectOutcome::Error { error }) => out.push((Tone::Fail, error.clone())),
                    Some(DialectOutcome::Nothing) => out.push((Tone::Dim, tr("ui.segments_none"))),
                    Some(DialectOutcome::Other { dialect }) => {
                        out.push((Tone::Dim, format!("{} ({dialect})", tr("ui.segments_other"))))
                    }
                    Some(DialectOutcome::Chosen { found: f }) => {
                        out.push((
                            Tone::Pass,
                            format!(
                                "{}: {}: {} {}, {} / {} {}",
                                tr("ui.draft_found"),
                                f.bus,
                                f.segments,
                                tr("ui.segments"),
                                f.markers,
                                f.lines,
                                tr("ui.marker_lines")
                            ),
                        ));
                        if f.problems > 0 {
                            out.push((Tone::Warn, format!("{}: {}", tr("ui.segment_problems"), f.problems)));
                        }
                    }
                }
            }
            Ok(DraftKind::Device { bus, name }) => {
                out.push((Tone::Dim, format!("{} {name} ({bus})", tr("ui.draft_device"))));
                if self.found_on.is_empty() {
                    out.push((Tone::Dim, tr("ui.draft_nothing")));
                } else {
                    out.push((
                        Tone::Pass,
                        format!("{}: {}", tr("ui.draft_found"), self.found_on.join(", ")),
                    ));
                }
            }
            Ok(DraftKind::Protocol { name, over }) => {
                out.push((Tone::Dim, format!("{name} ({})", over.join(", "))));
                match &self.run {
                    None => out.push((Tone::Dim, tr("ui.draft_waiting"))),
                    Some(r) => {
                        if let Some(e) = &r.error {
                            out.push((Tone::Fail, e.clone()));
                        } else if r.on.is_empty() {
                            out.push((Tone::Dim, tr("ui.draft_nothing")));
                        }
                        for o in &r.on {
                            let mut t = format!(
                                "{}: {} ✓ {} ×, {} msg, {:.2}",
                                o.bus, o.passed, o.failed, o.messages, o.score
                            );
                            if !o.shown {
                                t += &format!(" ({})", tr("ui.draft_hidden"));
                            }
                            if let Some([a, b]) = o.raised {
                                t += &format!("; {} {a:.2} → {b:.2}", tr("ui.draft_raised"));
                            }
                            if let Some(e) = &o.error {
                                t += &format!(": {e}");
                            }
                            let tone = if o.error.is_some() {
                                Tone::Fail
                            } else if o.shown {
                                Tone::Pass
                            } else {
                                Tone::Warn
                            };
                            out.push((tone, t));
                        }
                    }
                }
            }
        }
        out
    }
}

/// A starting point for a draft: its key (`ui.draft_*`), its path and text.
pub const TEMPLATES: [(&str, &str, &str); 4] = [
    (
        "ui.draft_frame",
        "protocols/link.toml",
        r#"# Frames on a UART, SPI or I2C byte stream, or in CAN / LIN / DMX512 frames (docs/protocols.md §2)
format = "wireskein-protocol/1"
name = "my.link"
over = ["uart", "spi"]

[frame]
fields = [
    { name = "sof", equals = 0xA5 },
    { name = "len", max = 32 },
    { name = "cmd" },
    { name = "payload", size = "len", as = "hex" },
    { name = "crc", check = { kind = "crc8", over = ["len", "cmd", "payload"] } },
]
show = ["cmd", "payload"]
text = "cmd {cmd:#x} {payload|-}"
"#,
    ),
    (
        "ui.draft_lines",
        "protocols/cmd.toml",
        r#"# Text commands on one UART line and their answers on another (docs/protocols.md §3)
format = "wireskein-protocol/1"
name = "my.cmd"
over = ["uart_pair"]

[lines]
command = '^(?P<verb>[A-Z]+)(?P<args>(?: \S+)*)$'
answer = '^(?P<status>OK|ERR)(?P<values>(?: \S+)*)$'
words = ["args", "values"]
warn = { status = "ERR" }
answered = "{command} -> {status}{values}"
"#,
    ),
    (
        "ui.draft_device",
        "devices/i2c/my/sensor.toml",
        r#"# The registers of a device on I2C (src/wireskein/decl/devices/README.md)
format = "wireskein-device/1"

[device]
name = "MySensor"
bus = "i2c"
kind = "register_map"
addresses = [0x40]
pointer_bytes = 1

[[identify]]
register = 0x0F
value = 0x42

[[register]]
address = 0x0F
name = "WHO_AM_I"

[[register]]
address = 0x10
name = "DATA"
"#,
    ),
    (
        "ui.draft_dialect",
        "markers/cases.toml",
        r#"# Marker lines sent on a UART read as segments (docs/markers.md §4)
format = "wireskein-marker-dialect/1"

[dialect]
name = "my.cases"
levels = ["case", "phase"]

[[marker]]
pattern = '^CASE_BEGIN (?P<name>.+)$'
action = "begin"
level = "case"

[[marker]]
pattern = '^CASE_END (?P<name>.+)$'
action = "end"
level = "case"

[[marker]]
pattern = '^PHASE (?P<name>\S+)'
action = "point"
level = "phase"

[[marker]]
pattern = '^RESULT (?P<value>.+)$'
action = "attr"
key = "result"
"#,
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates_are_read_as_their_kind() {
        let kinds: Vec<DraftKind> = TEMPLATES.iter().map(|(_, p, t)| check(p, t).unwrap()).collect();
        assert!(matches!(&kinds[0], DraftKind::Protocol { name, over } if name == "my.link" && over.len() == 2));
        assert!(matches!(&kinds[1], DraftKind::Protocol { over, .. } if over == &["uart_pair"]));
        assert!(matches!(&kinds[2], DraftKind::Device { bus, name } if bus == "i2c" && name == "MySensor"));
    }

    #[test]
    fn places_and_tables_refused() {
        let frame = TEMPLATES[0].2;
        for (p, t, why) in [
            ("link.toml", frame, "holds devices/"),
            ("protocols/../x.toml", frame, "a place in"),
            ("/protocols/x.toml", frame, "a place in"),
            ("protocols/x.txt", frame, "a place in"),
            ("protocols/a/x.toml", frame, "holds devices/"),
            ("protocols/x.toml", "format = ", "x.toml"),
            ("protocols/x.toml", &frame.replace("my.link", "link"), "owner.name"),
            ("protocols/x.toml", &frame.replace("\"spi\"", "\"usb\""), "over names"),
            (
                "protocols/x.toml",
                &frame.replace("[frame]", "[lines]\n[frame]"),
                "one of",
            ),
            ("devices/spi/x.toml", TEMPLATES[2].2, "its folder"),
            ("devices/x.toml", TEMPLATES[2].2, "holds devices/"),
            ("markers/x.toml", frame, "format must be"),
        ] {
            let e = check(p, t).unwrap_err();
            assert!(e.contains(why), "{p}: {e} / {why}");
        }
        assert!(
            check("protocols/x.toml", &"#".repeat(MAX_TEXT + 1))
                .unwrap_err()
                .contains("KiB")
        );
    }

    #[test]
    fn put_replaces_and_refuses_a_name_twice() {
        let (p, t) = (TEMPLATES[0].1, TEMPLATES[0].2);
        let d = put(&[], p, t).unwrap();
        let d = put(&d, p, &t.replace("max = 32", "max = 16")).unwrap();
        assert_eq!(d.len(), 1);
        assert!(d[0].text.contains("max = 16"));
        let e = put(&d, "protocols/other.toml", t).unwrap_err();
        assert!(e.contains("declared in protocols/link.toml"), "{e}");
        let d = put(&d, TEMPLATES[2].1, TEMPLATES[2].2).unwrap();
        assert_eq!(tables(&d).len(), 1);
        let defs = definitions(&d).unwrap();
        assert_eq!(defs.packs.len(), 1);
        assert_eq!(defs.packs[0].0, "i2c/my/sensor.toml");
    }

    struct Fake;
    impl TablesProvider for Fake {
        fn run(&self, r: &Value) -> Result<Value, String> {
            assert_eq!(r["format"], FORMAT);
            let n = r["claims"].as_array().unwrap().len();
            assert_eq!(
                r["claims"][0]["layers"].as_object().unwrap().keys().collect::<Vec<_>>(),
                ["bytes"]
            );
            Ok(json!({"tables": [{"path": "protocols/link.toml", "name": "my.link"}],
                      "claims": (0..n).map(|_| json!({"my.link": {"messages": [{"s": 5, "text": "hi"}],
                          "checks_passed": 3, "checks_failed": 0, "score": 0.8}})).collect::<Vec<_>>(),
                      "relations": [], "scores": (0..n).map(|_| 0.95).collect::<Vec<_>>()}))
        }
    }

    #[test]
    fn run_on_adds_a_layer_and_keeps_the_outcome() {
        let mut doc = json!({"parts": [{"part": 0, "claims": [
            {"protocol": "uart", "roles": {"rx": "D0"}, "score": 0.6, "margin": 0.15, "verdict": "likely",
             "layers": {"bytes": {"hex": "a5", "s": [5]},
             "bits": [{"s": 1, "bit": 1}]}},
            {"protocol": "i2c", "roles": {"scl": "D1", "sda": "D2"}, "score": 0.9, "layers": {}}]}]});
        let t = put(&[], TEMPLATES[0].1, TEMPLATES[0].2).unwrap();
        let mut core = doc.clone();
        run_on(&mut core, &t, 1e6, None);
        let runs: Vec<TableRun> = serde_json::from_value(core["parts"][0]["tables"].clone()).unwrap();
        assert!(
            runs[0].error.is_none() && runs[0].on.len() == 1 && !runs[0].on[0].shown,
            "{runs:?}"
        );
        run_on(&mut doc, &t, 1e6, Some(&Fake));
        let p = &doc["parts"][0];
        assert_eq!(p["claims"][0]["layers"]["my.link"]["messages"][0]["text"], "hi");
        assert!(p["claims"][1]["layers"].get("my.link").is_none());
        let runs: Vec<TableRun> = serde_json::from_value(p["tables"].clone()).unwrap();
        assert_eq!(runs[0].on.len(), 1);
        assert_eq!(runs[0].on[0].bus, "uart rx=D0");
        assert!(runs[0].on[0].shown);
        // the bus raised, its margin as much, its verdict made again; the other left
        assert_eq!(runs[0].on[0].raised, Some([0.6, 0.95]));
        let c = &p["claims"][0];
        assert_eq!(
            (c["score"].as_f64(), c["margin"].as_f64(), c["verdict"].as_str()),
            (Some(0.95), Some(0.5), Some("confirmed"))
        );
        assert_eq!(p["claims"][1]["score"], 0.9);
        assert!(
            DraftRow {
                path: "protocols/link.toml".into(),
                kind: check(TEMPLATES[0].1, TEMPLATES[0].2),
                run: Some(runs[0].clone()),
                found_on: vec![],
                dialect: None,
            }
            .lines(crate::text::Lang::En)[1]
                .1
                .ends_with("bus's score 0.60 → 0.95")
        );
        let mut lower = json!({"score": 0.7, "margin": 0.1, "verdict": "likely"});
        assert_eq!(raise(&mut lower, 0.6), None);
        assert_eq!(raise(&mut lower, 0.75), Some([0.7, 0.75]));
        assert_eq!(
            (lower["margin"].as_f64(), lower["verdict"].as_str()),
            (Some(0.15), Some("likely"))
        );
        let a = crate::analysis::from_document(doc.clone(), 0, &["D0".into(), "D1".into(), "D2".into()]);
        assert_eq!(a.tables.len(), 1);
        let l = a.claims[0].layers.iter().find(|l| l.name == "my.link").unwrap();
        assert_eq!(l.track.item(0).s, 5);
        assert_eq!(crate::analysis::item_text(&l.value(0)).0, "hi");
    }
}
