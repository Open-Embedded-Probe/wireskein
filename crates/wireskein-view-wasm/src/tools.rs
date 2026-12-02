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
            "levels": s.measures.levels,
            "view": s.measure_view(),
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
        "pattern": {
            "pattern": p.pattern,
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
