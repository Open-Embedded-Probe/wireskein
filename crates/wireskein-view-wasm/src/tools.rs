//! The waveform tools' state as JSON for the web's panels (the core's own views of them, as the desktop app draws
//! them): the measurements table (`Session::measure_view`), every period (`period_view`, the rows asked apart:
//! `period_rows`), the pattern search's form and hits, each view's time span as text.

use serde_json::{Value, json};
use wireskein_view::Session;

/// The tools' part of the state (`state.rs` puts it under "tools").
pub fn state(s: &Session) -> Value {
    let ax = s.axis();
    let p = &s.pattern;
    json!({
        "measures": {
            "on": s.measures.on,
            "scope": s.measures.scope,
            "lines": s.measures.lines,
            "levels": s.measures.setup.levels.unwrap_or_default(),
            // the quantities shown and the limits (the view has them as text too)
            "setup": s.measures.setup,
            "view": s.measure_view(),
        },
        // the delay between two lines (the rows asked apart: `delay_rows`)
        "delays": {
            "from": s.delays.from,
            "from_edge": s.delays.from_edge,
            "to": s.delays.to,
            "to_edge": s.delays.to_edge,
            "scope": s.delays.scope,
            "bins": s.delays.bins,
            "limit": s.delays.limit,
            "busy": s.delays.job.is_some(),
            "shown": s.delays.shown,
            "view": s.delay_view(),
        },
        "periods": {
            "line": s.periods.line,
            "scope": s.periods.scope,
            "bins": s.periods.bins,
            "width": s.periods.width,
            "busy": s.periods.job.is_some(),
            "shown": s.periods.shown,
            "view": s.period_view(),
        },
        // the buses whose value a pattern or a limit can read (`busval`), with what the screen calls them
        "buses": s.bus_sources().into_iter().map(|(src, label)| json!({"source": src, "label": label})).collect::<Vec<_>>(),
        // the tools' findings drawn as bands on the waveform (`bands`)
        "bands": s.bands,
        "pattern": {
            "pattern": p.pattern,
            "stages": p.stages,
            "scope": p.scope,
            "busy": p.job.is_some(),
            "searched": p.found.is_some(),
            "count": p.found.as_ref().map(|f| f.count),
            "cur": p.cur,
        },
        // each view's window as the span field shows it (`Command::ViewTimeText` takes it back)
        "spans": s.views.iter().map(|v| json!({
            "view": v.id.0,
            "text": format!("{}..{}", ax.label(v.vp.t0), ax.label(v.vp.t1())),
        })).collect::<Vec<_>>(),
    })
}

/// Every period's rows `first..first + count` (as text).
pub fn period_rows(s: &Session, first: usize, count: usize) -> Value {
    json!(s.period_rows(first, count))
}
