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
    wireskein_io::csv::field(s)
}

/// The most rows of a lines' CSV (`changes_csv`): a range with more changes and samples is refused.
pub const CSV_ROWS_MAX: usize = wireskein_io::csv::ROWS_MAX;

/// The lines' levels and values over ticks [a, b) as CSV (`wireskein_io::csv::lines_csv`, as `convert OUT.csv`
/// writes a file's), a row where any digital line changes or an analog line has a sample (as Logic 2's and DSView's
/// exports): `time_s,tick,<line>,...,<analog line (unit)>,...`, the first row at `a` with the levels and values there,
/// then each tick of a change or a sample (the time under the time base, the tick of the part; an analog sample at the
/// first tick at or after it, its value held until the next). `names`: the digital lines (by index) and the names to
/// head them with; `analog`: the analog lines so. Refused past `CSV_ROWS_MAX` rows. With `every`: a row every so many
/// ticks instead (`wireskein_io::csv::lines_csv_every`: each line's level and value at the row's tick).
pub fn changes_csv(
    doc: &Document,
    names: &[(usize, String)],
    analog: &[(usize, String)],
    a: Tick,
    b: Tick,
    every: Option<Tick>,
    axis: &TimeAxis,
) -> Result<String, String> {
    use wireskein_io::csv::{AnalogCol, DigitalCol, analog_head, lines_csv, lines_csv_every};
    if names.is_empty() && analog.is_empty() {
        return Err("no line to write".into());
    }
    let (a, b) = (a.max(0), b.min(doc.n_ticks));
    if b <= a {
        return Err("an empty range".into());
    }
    let mut edges: Vec<Vec<Tick>> = vec![];
    let mut total = 0;
    for (i, _) in names {
        let mut buf = vec![];
        let l = &doc.lines[*i];
        if !l.src.edges_in(a + 1, b, CSV_ROWS_MAX, &mut buf) {
            return Err(format!(
                "{} changes {CSV_ROWS_MAX} times or more in the range: choose a shorter one",
                l.name
            ));
        }
        total += buf.len();
        if total > CSV_ROWS_MAX {
            return Err(format!(
                "more than {CSV_ROWS_MAX} changes in the range: choose a shorter one"
            ));
        }
        edges.push(buf);
    }
    let digital: Vec<DigitalCol> = names
        .iter()
        .zip(&edges)
        .map(|((i, n), e)| DigitalCol {
            name: n,
            level: crate::measure::level_before(&doc.lines[*i], a + 1),
            edges: e,
        })
        .collect();
    let mut cols = vec![];
    for (i, n) in analog {
        let x = &doc.analog[*i];
        // sample k at the first tick at or after t0 + k dt
        let tick = |k: usize| (x.t0 + k as f64 * x.dt - 1e-9).ceil() as Tick;
        let first = (((a as f64 - x.t0) / x.dt).floor() as i64 - 1).max(0) as usize;
        let (mut before, mut samples) = (None, vec![]);
        for (k, &v) in x.values.iter().enumerate().skip(first) {
            let t = tick(k);
            if t >= b {
                break;
            }
            let v = x.map(v) as f64;
            if t <= a {
                before = Some(v);
            } else {
                samples.push((t, v));
                if total + samples.len() > CSV_ROWS_MAX {
                    return Err(format!(
                        "more than {CSV_ROWS_MAX} changes and samples in the range: choose a shorter one"
                    ));
                }
            }
        }
        total += samples.len();
        cols.push(AnalogCol {
            head: analog_head(n, &x.unit),
            before,
            samples,
        });
    }
    match every {
        Some(step) => lines_csv_every(&digital, &cols, a, b, step, |t| axis.secs(t as f64)),
        None => lines_csv(&digital, &cols, a, |t| axis.secs(t as f64)),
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

/// The part's ticks [a, b] as a capture of one part (its lines cut, moved to start at 0; analog channels and the
/// derived lines left out). None for a made-up recording.
pub fn range_capture(doc: &Document, a: Tick, b: Tick) -> Option<wireskein_io::Capture> {
    if doc.io_lines.is_empty() && !doc.lines.is_empty() {
        return None;
    }
    let (a, b) = (a.clamp(0, doc.n_ticks), b.clamp(0, doc.n_ticks));
    let (a, b) = (a.min(b), a.max(b));
    // the derived lines left out: not part of the recording (their definitions go with the layout)
    let own = doc.io_lines.len().saturating_sub(doc.derived.len());
    let lines = doc
        .io_lines
        .iter()
        .take(own)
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

/// What a recording of the part's ticks [a, b] carries besides its capture, as `convert` carries it (wireskein-format
/// §5.4): the session's markers (edited, maybe not kept yet) and the source's annotation rows of that range, from a;
/// its notes and attachments (an alignment moved to the new start); the hints and measurements as the session has
/// them, else as the source holds them.
pub fn carried_range(doc: &Document, a: Tick, b: Tick) -> Result<Vec<(String, Vec<u8>)>, String> {
    carried_range_of(doc, doc.extras()?, a, b)
}

/// `carried_range` over the entries given for the source's (`extras`: none, the session's own only).
fn carried_range_of(
    doc: &Document,
    extras: Vec<(String, Vec<u8>)>,
    a: Tick,
    b: Tick,
) -> Result<Vec<(String, Vec<u8>)>, String> {
    use wireskein_io::j::J;
    use wireskein_io::markers::{
        self as mk, MARKERS, MARKERS_FORMAT, VIEW_ANALYSIS, VIEW_CALLOUTS, VIEW_HINTS, VIEW_MEASURES, dumps_indent,
    };
    let (a, b) = (a.min(b).max(0), a.max(b).min(doc.n_ticks));
    let part = doc.part_number();
    let mut ex: Vec<(String, Vec<u8>)> = extras
        .into_iter()
        .filter(|(n, _)| {
            n != MARKERS
                && n != VIEW_CALLOUTS
                && !(n == VIEW_HINTS && doc.view_hints.is_some())
                && !(n == VIEW_MEASURES && doc.view_measures.is_some())
                && !(n == VIEW_ANALYSIS && doc.view_analysis.is_some())
        })
        .collect();
    if !doc.markers.is_empty() {
        let m = J::Dict(vec![
            ("format".into(), J::from(MARKERS_FORMAT)),
            ("markers".into(), J::List(doc.markers.to_file(Some(part)))),
        ]);
        ex.push((MARKERS.into(), dumps_indent(&m).into_bytes()));
    }
    if let Some(h) = &doc.view_hints {
        ex.push((
            VIEW_HINTS.into(),
            mk::view_hints_entry(&J::parse(&h.to_string())?).into_bytes(),
        ));
    }
    if let Some(m) = &doc.view_measures {
        ex.push((
            VIEW_MEASURES.into(),
            mk::view_measures_entry(&J::parse(&m.to_string())?).into_bytes(),
        ));
    }
    // the ranges analyzed alone as the session has them (cut to the range with the markers)
    if let Some(r) = &doc.view_analysis {
        ex.push((
            VIEW_ANALYSIS.into(),
            mk::view_analysis_entry(&J::parse(&r.to_string())?).into_bytes(),
        ));
    }
    // the callouts as the session has them (cut to the range as markers' points)
    if doc.callouts.to_write() {
        ex.push((
            VIEW_CALLOUTS.into(),
            mk::view_callouts_entry(doc.callouts.to_file(Some(part))).into_bytes(),
        ));
    }
    mk::cut_extras(&ex, part as i64, a, b, None)
}

/// The part's ticks [a, b] written as a recording (.wireskein, .sr or .vcd by the path's extension), with what it
/// carries of that range (`carried_range`).
#[cfg(feature = "native")]
pub fn write_range(doc: &Document, a: Tick, b: Tick, path: &std::path::Path) -> Result<(), String> {
    let cap = range_capture(doc, a, b).ok_or("a made-up recording is not written")?;
    wireskein_io::write::write(path, &cap, &carried_range(doc, a, b)?)
}

/// The part's ticks [a, b] as the bytes of a WireSkein file (the web: no disk, the frontend offers it as a
/// download), with what it carries of that range (`carried_range`). `id`: the new capture's id (32 lowercase hex
/// digits; None makes one from the clock, which wasm32-unknown-unknown lacks).
pub fn range_bytes(doc: &Document, a: Tick, b: Tick, id: Option<String>) -> Result<Vec<u8>, String> {
    range_bytes_of(doc, a, b, id, doc.extras()?)
}

/// `range_bytes` with the session's own entries only (markers, hints, measurements): none of its source's, which may
/// hold another recording now.
pub fn range_bytes_own(doc: &Document, a: Tick, b: Tick, id: Option<String>) -> Result<Vec<u8>, String> {
    range_bytes_of(doc, a, b, id, vec![])
}

fn range_bytes_of(
    doc: &Document,
    a: Tick,
    b: Tick,
    id: Option<String>,
    extras: Vec<(String, Vec<u8>)>,
) -> Result<Vec<u8>, String> {
    let mut cap = range_capture(doc, a, b).ok_or("a made-up recording is not written")?;
    cap.id = id;
    let extras = carried_range_of(doc, extras, a, b)?;
    let mut out = std::io::Cursor::new(Vec::new());
    wireskein_io::write::write_wireskein_to(&mut out, &cap, &extras)?;
    Ok(out.into_inner())
}
