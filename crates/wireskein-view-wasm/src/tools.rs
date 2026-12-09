//! The waveform tools' state as JSON for the web's panels (the core's own views of them, as the desktop app draws
//! them): the measurements table (`Session::measure_view`), every period (`period_view`, the rows asked apart:
//! `period_rows`), the pattern search's form and hits, each view's time span as text.

use serde_json::{Value, json};
use wireskein_view::Session;
use wireskein_view::spectrum::SpectrumView;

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
        "spectrum": spectrum(s),
        "xy": xy(s),
        "persist": persist(s),
        "auto": auto(s),
        // the buses whose value a pattern or a limit can read (`busval`), with what the screen calls them
        "buses": s.bus_sources().into_iter().map(|(src, label)| json!({"source": src, "label": label})).collect::<Vec<_>>(),
        // the tools' findings drawn as bands on the waveform (`bands`)
        "bands": s.bands,
        "pattern": {
            "pattern": p.pattern,
            "stages": p.stages,
            // each stage's analog crossing as its fields show it (`AnalogCond::texts`; null: none)
            "analog_texts": std::iter::once(&p.pattern)
                .chain(p.stages.iter().map(|st| &st.pattern))
                .map(|pat| pat.analog_texts(s.doc.as_ref()))
                .collect::<Vec<_>>(),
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

/// The rules of automated actions: each with its texts and what it did, the events and the commands a rule can
/// take (`automation`).
fn auto(s: &Session) -> Value {
    json!({
        "rules": s.auto.rules.iter().zip(&s.auto.states).map(|(r, st)| json!({
            "rule": r, "texts": s.rule_texts(r), "state": st,
        })).collect::<Vec<_>>(),
        "events": wireskein_view::automation::Event::ALL.iter().map(|e| json!({
            "key": e.key(), "label": wireskein_view::text::tr(e.text_key(), s.lang), "places": e.has_places(),
        })).collect::<Vec<_>>(),
        "commands": s.auto_commands().into_iter().map(|(id, label)| json!({"id": id, "label": label})).collect::<Vec<_>>(),
    })
}

/// Every period's rows `first..first + count` (as text).
pub fn period_rows(s: &Session, first: usize, count: usize) -> Value {
    json!(s.period_rows(first, count))
}

/// The XY panel's square, in its own units (the SVG's view box).
const XY_SIDE: f64 = 1000.0;

/// The pieces the points are drawn in when coloured by their time (each one path in its colour).
const XY_PIECES: usize = 24;

/// The XY panel's state: its settings, the analog lines, and the points as an SVG path on a `XY_SIDE` square (Y
/// upward; coloured by time: `XY_PIECES` paths each in its colour, the first and last point's times), with their
/// count and each line's range as text, and the cursors where they are on the square (None: not put, or outside it)
/// and read; worked out only while the panel is shown (`on`).
fn xy(s: &Session) -> Value {
    use std::fmt::Write;
    let set = &s.xy;
    let lines: Vec<&str> = s
        .doc
        .as_ref()
        .map(|d| d.analog.iter().map(|a| a.name.as_str()).collect())
        .unwrap_or_default();
    let (x, y) = s.xy_lines();
    let tick_hz = s.doc.as_ref().map_or(1.0, |d| d.tick_hz);
    let view = set.on.then(|| s.xy_view()).flatten().map(|v| {
        let at: Vec<(f64, f64)> = v
            .unit_points()
            .map(|(u, w)| (u * XY_SIDE, (1.0 - w) * XY_SIDE))
            .collect();
        let path_of = |pts: &[(f64, f64)]| {
            let mut path = String::new();
            for (i, (a, b)) in pts.iter().enumerate() {
                let c = if i == 0 { 'M' } else { 'L' };
                let _ = write!(path, "{c}{a:.0} {b:.0}");
            }
            path
        };
        // by time: pieces of the points, each sharing its last point with the next one's first, in the colour of its
        // middle's time
        let pieces: Vec<Value> = if set.time_color && at.len() > 1 {
            let n = at.len() - 1;
            let k = XY_PIECES.min(n);
            (0..k)
                .map(|p| {
                    let (a, b) = (p * n / k, (p + 1) * n / k);
                    let [r, g, bl] = wireskein_view::xy::time_color((a + b) as f64 / 2.0 / n as f64);
                    json!({"d": path_of(&at[a..=b]), "color": format!("#{r:02x}{g:02x}{bl:02x}")})
                })
                .collect()
        } else {
            vec![]
        };
        let cursors: Vec<Value> = set
            .cursors
            .iter()
            .map(|c| {
                c.map(|[cx, cy]| v.unit_of((cx, cy)))
                    .filter(|(u, w)| (0.0..=1.0).contains(u) && (0.0..=1.0).contains(w))
                    .map_or(Value::Null, |(u, w)| json!([u * XY_SIDE, (1.0 - w) * XY_SIDE]))
            })
            .collect();
        json!({
            "n": v.n,
            "points": v.points.len(),
            "step": v.step,
            "path": path_of(&at),
            "pieces": pieces,
            "times": v.time_texts(tick_hz),
            "ranges": v.range_texts(),
            "cursors": cursors,
            "read": v.cursor_texts(&set.cursors),
        })
    });
    json!({
        "x": x.map(|a| a.name.clone()),
        "y": y.map(|a| a.name.clone()),
        "scope": set.scope,
        "time_color": set.time_color,
        "cursors": set.cursors,
        "colors": wireskein_view::xy::TIME_COLORS.map(|[r, g, b]| format!("#{r:02x}{g:02x}{b:02x}")),
        "on": set.on,
        "lines": lines,
        "view": view,
    })
}

/// The persistence panel's state: its settings, the analog lines, and the sweeps counted: the grid's size, each
/// cell's brightness (`PersistView::shades`, row by row from the top) as base64, and the counts, period, range and
/// the times under the grid as text; worked out only while the panel is shown (`on`).
fn persist(s: &Session) -> Value {
    let set = &s.persist;
    let lines: Vec<&str> = s
        .doc
        .as_ref()
        .map(|d| d.analog.iter().map(|a| a.name.as_str()).collect())
        .unwrap_or_default();
    let tick_hz = s.doc.as_ref().map_or(1.0, |d| d.tick_hz);
    let view = set.on.then(|| s.persist_view()).flatten().map(|v| {
        json!({
            "cols": v.cols,
            "rows": v.rows,
            "shades": base64(&v.shades()),
            "sweeps": v.sweeps,
            "crossings": v.crossings,
            "period": v.period_text(tick_hz),
            "range": v.range_text(),
            "ends": v.ends_texts(tick_hz),
            "truncated": v.truncated,
            "slope": v.slope,
            "level": v.level_text(),
            // the grid's top and bottom as shown (a click on it as a value)
            "lo": v.lo,
            "hi": v.hi,
            "held": v.held,
            "holdoff": (v.holdoff > 0.0).then(|| wireskein_view::time::fmt_time(v.holdoff / tick_hz)),
            // the level's place down the grid, 0 at its top (None: outside it)
            "level_y": Some(v.y_of(v.level)).filter(|y| (0.0..=1.0).contains(y)),
            "mask": v.mask.as_ref().map(|m| {
                // the band's edges as an SVG path on the grid's columns across and 1000 down
                use std::fmt::Write;
                let mut band = String::new();
                for edge in [&m.band.lo, &m.band.hi] {
                    for (c, &e) in edge.iter().enumerate() {
                        let y = (v.y_of(e).clamp(-0.02, 1.02) * 1000.0).round();
                        let _ = write!(band, "{}{:.1} {y}", if c == 0 { 'M' } else { 'L' }, c as f64 + 0.5);
                    }
                }
                // the polygons as SVG paths on the same grid (closed)
                let polygons: Vec<String> = set
                    .mask
                    .polygons
                    .iter()
                    .map(|p| {
                        let mut d = String::new();
                        for (i, &[x, y]) in p.0.iter().enumerate() {
                            let y = (v.y_of(y).clamp(-0.02, 1.02) * 1000.0).round();
                            let _ = write!(d, "{}{:.1} {y}", if i == 0 { 'M' } else { 'L' }, x * v.cols as f64);
                        }
                        d.push('Z');
                        d
                    })
                    .collect();
                // each polygon's corners on the grid (0 to 1 across, 0 at the top down), to move and remove them
                let corners: Vec<Vec<[f64; 2]>> = set
                    .mask
                    .polygons
                    .iter()
                    .map(|p| p.0.iter().map(|&[x, y]| [x, v.y_of(y)]).collect())
                    .collect();
                json!({
                    "count": m.count_text(),
                    "polygons": polygons,
                    "corners": corners,
                    "band_on": set.mask.band,
                    "tested": m.tested,
                    "failed": m.failed,
                    "kept": m.kept,
                    "other_span": m.other_span,
                    "band": band,
                    "fails": (m.failed > 0).then(|| base64(&m.fail_shades())),
                })
            }),
        })
    });
    json!({
        "line": s.persist_line().map(|a| a.name.clone()),
        "scope": set.scope,
        "periods": set.periods,
        "slope": set.slope,
        "level": set.level,
        "holdoff": set.holdoff.map(|h| wireskein_view::time::fmt_time(h).replace(' ', "")),
        "y": set.y,
        "mask": {
            "on": set.mask.on,
            "y_tol": set.mask.y_tol,
            "x_tol": set.mask.x_tol.map(|x| wireskein_view::time::fmt_time(x).replace(' ', "")),
            "kept": set.mask.kept.is_some(),
            "band": set.mask.band,
            "polygons": set.mask.polygons.len(),
            "undo": s.edits.count(wireskein_view::undo::Tool::Mask).0,
            "redo": s.edits.count(wireskein_view::undo::Tool::Mask).1,
        },
        "on": set.on,
        "lines": lines,
        "view": view,
    })
}

/// Bytes as base64 (the standard alphabet, padded).
fn base64(b: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            out.push(if i <= c.len() {
                A[(n >> (18 - 6 * i) & 63) as usize] as char
            } else {
                '='
            });
        }
    }
    out
}

/// The columns of the spectrum's plot (the panel stretches them to its width).
const SPECTRUM_COLS: usize = 512;

/// The spectrum panel's state: its settings, the analog lines, and the spectrum as the plot draws it (the most of
/// each of `SPECTRUM_COLS` columns' bins, the range to draw them in, the levels of its grid as text, the
/// frequencies under it) with its peak and sizes as text; worked out only while the panel is shown (`on`).
fn spectrum(s: &Session) -> Value {
    let set = &s.spectrum;
    let lines: Vec<&str> = s
        .doc
        .as_ref()
        .map(|d| d.analog.iter().map(|a| a.name.as_str()).collect())
        .unwrap_or_default();
    let view = set.on.then(|| s.spectrum_view()).flatten().map(|v| {
        let (cols, [lo, hi]) = v.plot(SPECTRUM_COLS, set.db, set.log_freq, set.phase);
        let axis = v.axis(set.log_freq);
        let value_text = |x: f64| {
            if set.phase {
                SpectrumView::phase_text(Some(x))
            } else {
                v.level_text(x, set.db)
            }
        };
        let steps: Vec<f64> = if set.phase {
            (0..=4).map(|k| -180.0 + 90.0 * k as f64).collect()
        } else if set.db {
            (0..=6).map(|k| hi - 20.0 * k as f64).collect()
        } else {
            (0..=4).map(|k| lo + (hi - lo) * k as f64 / 4.0).collect()
        };
        let fmt = wireskein_view::time::fmt_freq;
        let m = v.markers(set.markers, set.db);
        json!({
            "n": v.n,
            "nfft": v.nfft,
            "truncated": v.truncated,
            "bin": fmt(v.df),
            "peak": v.peak_text(set.db),
            "fine": v.fine_text(set.db),
            "segments": v.segments,
            "held": v.held,
            "markers": [v.marker_text(m.a, set.db), v.marker_text(m.b, set.db)],
            "marker_phase": m.phase.map(SpectrumView::phase_text),
            "peak_phase": SpectrumView::phase_text(v.peak.and_then(|(f, _)| v.phase_at(f))),
            "overlap": v.overlap,
            "marker_set": [m.a.is_some(), m.b.is_some()],
            "delta": v.delta_text(m.delta, set.db),
            "cols": cols,
            "range": [lo, hi],
            "grid": steps.iter().map(|&x| json!({"at": x, "text": value_text(x)})).collect::<Vec<_>>(),
            "freqs": axis.ticks().iter().map(|&(u, f)| json!({"u": u, "text": fmt(f)})).collect::<Vec<_>>(),
            "nyquist": v.fs / 2.0,
            "axis": {"lo": axis.lo, "hi": axis.hi, "log": axis.log},
            "unit": if set.phase { "°".to_string() } else { v.level_unit(set.db) },
        })
    });
    json!({
        "line": s.spectrum_line().map(|a| a.name.clone()),
        "window": set.window,
        "scope": set.scope,
        "db": set.db,
        "on": set.on,
        "segments": set.segments,
        "max_hold": set.max_hold,
        "hold": set.hold,
        "overlap": set.overlap,
        "log_freq": set.log_freq,
        "phase": set.phase,
        "marker_at": set.markers,
        "lines": lines,
        "view": view,
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn base64_as_the_standard_s() {
        assert_eq!(super::base64(b""), "");
        assert_eq!(super::base64(b"f"), "Zg==");
        assert_eq!(super::base64(b"fo"), "Zm8=");
        assert_eq!(super::base64(b"foo"), "Zm9v");
        assert_eq!(super::base64(&[0xff, 0x00, 0x80, 0x7f]), "/wCAfw==");
    }
}
