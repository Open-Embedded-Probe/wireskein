//! What leaves the screen as a file: a results list as CSV or JSON (its rows as filtered and sorted, its columns
//! as shown), and a range of the part as a recording of its own (wireskein-io's writers; the markers and
//! annotations kept as `convert` keeps them, wireskein-format §5.4). Images are the frontends'.

use crate::Tick;
use crate::analysis::Analysis;
use crate::document::Document;
use crate::layout::Radix;
use crate::list::{ListModel, cell};
use crate::time::TimeAxis;
use serde_json::{Map, Value, json};

fn csv_field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// A list's rows as CSV: a header of its columns shown, then a line a row (time and duration in seconds under the
/// time base, values in the radix).
pub fn table_csv(a: &Analysis, list: &ListModel, rows: &[usize], axis: &TimeAxis, radix: Radix) -> String {
    let Some(l) = list.layer(a) else { return String::new() };
    let radix = list.radix.unwrap_or(radix);
    let cols: Vec<String> = list.columns(a);
    let mut out = String::new();
    let head: Vec<String> = cols
        .iter()
        .map(|c| if c == "#" { "index".into() } else { csv_field(c) })
        .collect();
    out += &head.join(",");
    out += "\n";
    for &r in rows {
        let it = l.track.item(r);
        let v = l.value(r);
        let mut f = vec![
            r.to_string(),
            format!("{:.12}", axis.secs(it.s as f64)),
            format!("{:.12}", (it.e - it.s) as f64 / axis.tick_hz),
        ];
        f.extend(cols[3..].iter().map(|c| csv_field(&cell(&v, c, radix))));
        out += &f.join(",");
        out += "\n";
    }
    out
}

/// A list's rows as JSON: {"protocol", "layer", "tick_hz", "rows": [the document's items, with "row" and "t" (seconds
/// under the time base)]}; the columns hidden left out.
pub fn table_json(a: &Analysis, list: &ListModel, rows: &[usize], axis: &TimeAxis) -> String {
    let Some(l) = list.layer(a) else { return "{}".into() };
    let c = &a.claims[list.claim];
    let items: Vec<Value> = rows
        .iter()
        .map(|&r| {
            let it = l.track.item(r);
            let mut o = Map::new();
            o.insert("row".into(), json!(r));
            o.insert("t".into(), json!(axis.secs(it.s as f64)));
            if let Value::Object(m) = l.value(r).into_owned() {
                for (k, v) in m {
                    if !list.hidden.contains(&k) {
                        o.insert(k, v);
                    }
                }
            }
            Value::Object(o)
        })
        .collect();
    let doc = json!({"protocol": c.protocol, "layer": l.name, "tick_hz": axis.tick_hz, "rows": items});
    serde_json::to_string_pretty(&doc).unwrap_or_default()
}

/// The part's ticks [a, b] as a capture of one part (its lines cut, moved to start at 0; analog channels left
/// out). None for a made-up recording.
pub fn range_capture(doc: &Document, a: Tick, b: Tick) -> Option<wireskein_io::Capture> {
    if doc.io_lines.is_empty() && !doc.lines.is_empty() {
        return None;
    }
    let (a, b) = (a.clamp(0, doc.n_ticks), b.clamp(0, doc.n_ticks));
    let (a, b) = (a.min(b), a.max(b));
    let lines = doc
        .io_lines
        .iter()
        .map(|l| {
            let lvl = l.initial ^ (l.edges.partition_point(|&e| e <= a) & 1) as u8;
            let edges: Vec<i64> = l
                .edges
                .iter()
                .copied()
                .filter(|&e| e > a && e < b)
                .map(|e| e - a)
                .collect();
            wireskein_io::Line {
                name: l.name.clone(),
                initial: lvl,
                edges,
                step: 1,
                phase: 0,
                reduction: None,
                acquisition: l.acquisition.clone(),
            }
        })
        .collect();
    let mut meta = doc.meta.clone();
    if let Some(t) = meta.get("trigger_tick").and_then(|v| v.as_i64()) {
        if (a..=b).contains(&t) {
            meta.insert("trigger_tick".into(), json!(t - a));
        } else {
            meta.remove("trigger_tick");
        }
    }
    let part = wireskein_io::Part {
        part: 0,
        parts: None,
        ticks: b - a,
        tick0: Some(0),
        meta: meta.clone(),
        lines,
        events: vec![],
        analog: vec![],
        skipped: vec![],
    };
    Some(wireskein_io::Capture {
        kind: wireskein_io::Kind::WireSkein,
        tick_hz: doc.tick_hz_exact,
        id: None,
        complete: true,
        lost: vec![],
        layout: "timeline".into(),
        n_parts: 1,
        meta: Map::new(),
        parts: vec![part],
    })
}

/// The part's ticks [a, b] written as a recording (.wireskein, .sr or .vcd by the path's extension); a WireSkein
/// file's markers and annotations of that range carried as `convert` carries them.
#[cfg(feature = "native")]
pub fn write_range(doc: &Document, a: Tick, b: Tick, path: &std::path::Path) -> Result<(), String> {
    let cap = range_capture(doc, a, b).ok_or("a made-up recording is not written")?;
    let (a, b) = (a.min(b).max(0), a.max(b).min(doc.n_ticks));
    let extras = match &doc.source {
        crate::document::Source::Path(src) if doc.kind == Some(wireskein_io::Kind::WireSkein) => {
            use wireskein_io::j::J;
            use wireskein_io::markers::{MARKERS, MARKERS_FORMAT, dumps_indent};
            // the markers as they are in the session (edited, maybe not kept yet)
            let part = (doc.n_file_parts() > 1).then(|| doc.part_number());
            let mk = J::Dict(vec![
                ("format".into(), J::from(MARKERS_FORMAT)),
                (
                    "markers".into(),
                    J::List(doc.markers.to_file(part.or(Some(doc.part_number())))),
                ),
            ]);
            let mut ex: Vec<(String, Vec<u8>)> = wireskein_io::markers::extras(src)?
                .into_iter()
                .filter(|(n, _)| n != MARKERS)
                .collect();
            ex.push((MARKERS.into(), dumps_indent(&mk).into_bytes()));
            wireskein_io::markers::cut_extras(&ex, doc.part_number() as i64, a, b, None)?
        }
        _ => vec![],
    };
    wireskein_io::write::write(path, &cap, &extras)
}

/// The part's ticks [a, b] as the bytes of a WireSkein file (the web: no disk, the frontend offers it as a
/// download), with the session's markers of that range kept as `convert` keeps them. `id`: the new capture's id (32
/// lowercase hex digits; None makes one from the clock, which wasm32-unknown-unknown lacks).
pub fn range_bytes(doc: &Document, a: Tick, b: Tick, id: Option<String>) -> Result<Vec<u8>, String> {
    use wireskein_io::j::J;
    use wireskein_io::markers::{MARKERS, MARKERS_FORMAT, dumps_indent};
    let mut cap = range_capture(doc, a, b).ok_or("a made-up recording is not written")?;
    cap.id = id;
    let (a, b) = (a.min(b).max(0), a.max(b).min(doc.n_ticks));
    let extras = if doc.markers.is_empty() {
        vec![]
    } else {
        let part = doc.part_number();
        let mk = J::Dict(vec![
            ("format".into(), J::from(MARKERS_FORMAT)),
            ("markers".into(), J::List(doc.markers.to_file(Some(part)))),
        ]);
        let ex = vec![(MARKERS.to_string(), dumps_indent(&mk).into_bytes())];
        wireskein_io::markers::cut_extras(&ex, part as i64, a, b, None)?
    };
    let mut out = std::io::Cursor::new(Vec::new());
    wireskein_io::write::write_wireskein_to(&mut out, &cap, &extras)?;
    Ok(out.into_inner())
}
