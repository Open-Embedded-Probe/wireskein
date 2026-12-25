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
/// then each tick of a change or a sample, and the range's last tick (the time under the time base, the tick of the
/// part; an analog sample at the first tick at or after it, its value held until the next). `names`: the digital lines
/// (by index) and the names to head them with; `analog`: the analog lines so. Refused past `CSV_ROWS_MAX` rows. With
/// `every`: a row every so many ticks instead (`wireskein_io::csv::lines_csv_every`: each line's level and value at
/// the row's tick). The values
/// are the command line's (`convert OUT.csv`) to the bit: the recording's in f64 as shown, the math lines made
/// again from them in f64 by `math` (the layout's, on the values as shown, each then shown as its own row says),
/// and the lines made by a threshold (`derived`, the layout's, in the unit shown) made again from those f64 values
/// at the ticks the CSV writes their samples at (`wireskein_io::csv::threshold_edges`).
#[allow(clippy::too_many_arguments)]
pub fn changes_csv(
    doc: &Document,
    names: &[(usize, String)],
    analog: &[(usize, String)],
    math: &[crate::math::Math],
    derived: &[crate::derived::Derived],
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
    let own = doc.n_own_analog();
    let own_lines = doc.n_own_lines();
    let tick_hz = doc.tick_hz_exact;
    // the lines made by a threshold that are written, by their definitions as shown
    let made_th: Vec<(usize, &crate::derived::Derived)> = names
        .iter()
        .filter(|(i, _)| *i >= own_lines)
        .filter_map(|(i, _)| derived.iter().find(|d| d.name == doc.lines[*i].name).map(|d| (*i, d)))
        .collect();
    let of_recording = |n: &str| doc.analog[..own].iter().any(|x| x.name == n);
    // the values written: in f64 as the command line's CSV writes them (`AnalogLine::values_f64`, as shown), the
    // math lines worked out again in f64 from them (`wireskein_io::csv::make_math`; the app's own are f32)
    let any_math = !math.is_empty()
        && (analog.iter().any(|(i, _)| *i >= own) || made_th.iter().any(|(_, d)| !of_recording(&d.from)));
    let vals: Vec<Option<Vec<f64>>> = (0..own)
        .map(|i| {
            let x = &doc.analog[i];
            (any_math || analog.iter().any(|(k, _)| *k == i) || made_th.iter().any(|(_, d)| d.from == x.name))
                .then(|| x.values_f64(true))
        })
        .collect();
    let made = if any_math {
        let units: Vec<String> = doc.analog[..own].iter().map(|x| x.unit.clone()).collect();
        let src: Vec<wireskein_io::csv::MathSource> = (0..own)
            .map(|i| {
                let x = &doc.analog[i];
                let (t0, dt, dt_s) = x.timing(tick_hz);
                wireskein_io::csv::MathSource {
                    name: &x.name,
                    values: vals[i].as_deref().unwrap_or(&[]),
                    unit: &units[i],
                    base: i,
                    t0,
                    dt,
                    dt_s,
                }
            })
            .collect();
        let defs: Vec<wireskein_io::csv::MathLine> = math
            .iter()
            .map(|m| wireskein_io::csv::MathLine {
                name: m.name.clone(),
                expr: m.expr.clone(),
            })
            .collect();
        // each math line shown as its own row says (its probe, offset and unit), as the waveform shows it
        let shown: Vec<(String, wireskein_io::csv::Shown)> = doc.analog[own..]
            .iter()
            .map(|x| {
                (
                    x.name.clone(),
                    wireskein_io::csv::Shown {
                        gain: x.map64.0,
                        offset: x.map64.1,
                        unit: (x.unit != x.own_unit).then(|| x.unit.clone()),
                    },
                )
            })
            .collect();
        let taken = |n: &str| doc.lines[..own_lines].iter().any(|l| l.name == n) || src.iter().any(|s| s.name == n);
        wireskein_io::csv::make_math(&defs, &src, &shown, &taken)
    } else {
        vec![]
    };
    // a line's values written and the line its samples are timed by
    type Written<'a> = (std::borrow::Cow<'a, [f64]>, &'a crate::analog::AnalogLine);
    let values_of = |x: &crate::analog::AnalogLine| -> Option<Written> {
        if let Some(i) = doc.analog[..own].iter().position(|y| y.name == x.name) {
            return Some((vals[i].as_deref().unwrap_or(&[]).into(), &doc.analog[i]));
        }
        made.iter()
            .find(|m| m.name == x.name)
            .map(|m| (m.values.as_slice().into(), &doc.analog[m.base]))
    };
    let mut edges: Vec<Vec<Tick>> = vec![];
    let mut levels: Vec<u8> = vec![];
    let mut total = 0;
    for (i, _) in names {
        let mut buf = vec![];
        let l = &doc.lines[*i];
        // a threshold's line made again from the values in f64, as the command line makes it
        let th = made_th.iter().find(|(k, _)| k == i).and_then(|(_, d)| {
            let x = doc.analog.iter().find(|x| x.name == d.from)?;
            let (v, timer) = values_of(x)?;
            let t = wireskein_io::csv::Threshold {
                name: d.name.clone(),
                from: d.from.clone(),
                low: d.low,
                high: d.high,
            };
            Some(wireskein_io::csv::threshold_edges(
                &t,
                &v,
                |k| timer.sample_tick(k, tick_hz),
                doc.n_ticks,
            ))
        });
        let level = match th {
            Some((initial, e)) => {
                let at = e.partition_point(|&t| t <= a);
                buf.extend(e[at..].iter().copied().take_while(|&t| t < b));
                if buf.len() >= CSV_ROWS_MAX {
                    return Err(format!(
                        "{} changes {CSV_ROWS_MAX} times or more in the range: choose a shorter one",
                        l.name
                    ));
                }
                initial ^ (at & 1) as u8
            }
            None => {
                if !l.src.edges_in(a + 1, b, CSV_ROWS_MAX, &mut buf) {
                    return Err(format!(
                        "{} changes {CSV_ROWS_MAX} times or more in the range: choose a shorter one",
                        l.name
                    ));
                }
                crate::measure::level_before(l, a + 1)
            }
        };
        total += buf.len();
        if total > CSV_ROWS_MAX {
            return Err(format!(
                "more than {CSV_ROWS_MAX} changes in the range: choose a shorter one"
            ));
        }
        edges.push(buf);
        levels.push(level);
    }
    let digital: Vec<DigitalCol> = names
        .iter()
        .zip(&edges)
        .zip(&levels)
        .map(|(((_, n), e), &level)| DigitalCol {
            name: n,
            level,
            edges: e,
        })
        .collect();
    let mut cols = vec![];
    for (i, n) in analog {
        let x = &doc.analog[*i];
        // a math line: its values made again, at its first line's samples (as shown as its own row says)
        let (values, timer) = values_of(x).unwrap_or_else(|| {
            let v: Vec<f64> = x.values.iter().map(|&v| x.map(v) as f64).collect();
            (v.into(), x)
        });
        // sample k at the first tick at or after t0 + k dt
        let first = (((a as f64 - timer.t0) / timer.dt).floor() as i64 - 1).max(0) as usize;
        let (mut before, mut samples) = (None, vec![]);
        for (k, &v) in values.iter().enumerate().skip(first) {
            let t = timer.sample_tick(k, tick_hz);
            if t >= b {
                break;
            }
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
        None => lines_csv(&digital, &cols, a, b, |t| axis.secs(t as f64)),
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

/// The most changes a range of a made-up recording is made into lines in memory (its lines are made on the fly,
/// up to 1e9 changes with none kept: a range of them is a recording like any other, the whole is not).
pub const MADE_UP_CUT_MAX: u64 = 8_000_000;

/// Whether the recording's lines are made on the fly (a made-up recording: `Document::synth`), none in memory.
fn made_up(doc: &Document) -> bool {
    doc.io_lines.is_empty() && !doc.lines.is_empty()
}

/// Why the part's ticks [a, b] cannot be made a recording of their own, as a text key, before it is tried (what
/// offers the cut says so, and is not pressed for an error): a range of a made-up recording with about more
/// changes than are held in memory. None: it can.
pub fn cut_refused(doc: &Document, a: Tick, b: Tick) -> Option<&'static str> {
    if !made_up(doc) {
        return None;
    }
    let span = (a.max(b).min(doc.n_ticks) - a.min(b).max(0)).max(0) as f64 / doc.n_ticks.max(1) as f64;
    let about: f64 = doc.lines.iter().map(|l| l.src.approx_edges() as f64 * span).sum();
    (about > MADE_UP_CUT_MAX as f64).then_some("msg.cut_made_up_many")
}

/// The lines of a made-up recording over [a, b), made into changes in memory (moved to start at 0). Err: a text
/// key (too many changes; its summary not built up to the range yet: the level at its start is read from it).
fn made_up_lines(doc: &Document, a: Tick, b: Tick) -> Result<Vec<wireskein_io::Line>, &'static str> {
    let mut left = MADE_UP_CUT_MAX as usize;
    let mut out = vec![];
    for l in &doc.lines {
        if l.src.level_before(a + 1).is_none() && l.lod().built_until < (a + 1).min(doc.n_ticks) {
            return Err("msg.cut_made_up_wait");
        }
        let initial = crate::measure::level_before(l, a + 1);
        let mut edges = vec![];
        if !l.src.edges_in(a + 1, b, left, &mut edges) {
            return Err("msg.cut_made_up_many");
        }
        left -= edges.len();
        for e in &mut edges {
            *e -= a;
        }
        out.push(wireskein_io::Line {
            name: l.name.clone(),
            initial,
            edges,
            step: 1,
            phase: 0,
            reduction: None,
            acquisition: Default::default(),
        });
    }
    Ok(out)
}

/// The part's ticks [a, b] as a capture of one part (its lines cut, moved to start at 0; analog channels and the
/// derived lines left out). A made-up recording's lines are made into changes for the range (`made_up_lines`).
/// Err: why not, as a text key (`cut_refused` says it beforehand where it can be told without the work).
pub fn range_capture(doc: &Document, a: Tick, b: Tick) -> Result<wireskein_io::Capture, &'static str> {
    let (a, b) = (a.clamp(0, doc.n_ticks), b.clamp(0, doc.n_ticks));
    let (a, b) = (a.min(b), a.max(b));
    if let Some(why) = cut_refused(doc, a, b) {
        return Err(why);
    }
    // the derived lines left out: not part of the recording (their definitions go with the layout)
    let own = doc.io_lines.len().saturating_sub(doc.derived.len());
    let lines = if made_up(doc) {
        made_up_lines(doc, a, b)?
    } else {
        doc.io_lines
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
            .collect()
    };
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
    Ok(wireskein_io::Capture {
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
        self as mk, MARKERS, MARKERS_FORMAT, VIEW_ANALYSIS, VIEW_CALLOUTS, VIEW_HINTS, VIEW_MASK, VIEW_MEASURES,
        dumps_indent,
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
                && !(n == VIEW_MASK && doc.view_mask.is_some())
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
    // the mask as the session has it (a sweep's, not the range's: as it is)
    if let Some(m) = &doc.view_mask {
        ex.push((
            VIEW_MASK.into(),
            mk::view_mask_entry(&J::parse(&m.to_string())?).into_bytes(),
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
    let cap = range_capture(doc, a, b).map_err(|k| crate::text::tr(k, crate::text::Lang::En))?;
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
    let mut cap = range_capture(doc, a, b).map_err(|k| crate::text::tr(k, crate::text::Lang::En))?;
    cap.id = id;
    let extras = carried_range_of(doc, extras, a, b)?;
    let mut out = std::io::Cursor::new(Vec::new());
    wireskein_io::write::write_wireskein_to(&mut out, &cap, &extras)?;
    Ok(out.into_inner())
}
