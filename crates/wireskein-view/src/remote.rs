//! The automation API's requests (provisional): what another program or an AI agent reads of a session and the
//! commands it gives it, as JSON. A frontend serves them (the desktop app: `wireskein-gui --listen`, on 127.0.0.1
//! with a token; docs/interface.md §7); this module only answers a request already let in, so the same answers are
//! tested without a network.
//!
//! - `GET /api/state`: the recording (file, part, lines, rate), the view (its window in ticks and seconds, the time
//!   base), the cursors, the selection, the markers, the item chosen, the search's and the pattern's hits, the jobs,
//!   a question waiting (`confirm`), the last error;
//! - `GET /api/summary`: the summary of the results (`summary`: `wireskein-summary/1`, the recording, the buses
//!   found, the reading's quality, the verdict), as the Summary panel shows it;
//! - `GET /api/claims`: the analysis's claims (protocol, verdict, roles, layers with their rows and columns);
//! - `GET /api/rows?claim=C&layer=L&t0=&t1=&first=&count=` a layer's rows over ticks [t0, t1) (or `from` / `to` as
//!   times typed on the time base: `1ms`), each with its ticks, seconds, status, text and fields; `?list=ID` a
//!   results list's rows as filtered and sorted;
//! - `GET /api/measure?scope=view|selection|whole` (or `t0` / `t1`, `from` / `to`; `lines=a,b`): the measurements
//!   of a range, in SI units, with the limits set checked and their failures;
//! - `GET /api/periods`, `/api/delays`, `/api/pattern`: what those panels show now;
//! - `GET /api/commands`: the catalogue (ids, labels, keys);
//! - `GET /api/export?table=measures|limit_fails|periods|delays|pattern|terminal&format=csv|json` (`term=ID` for a
//!   terminal): a tool's table as text (`tables`);
//! - `GET /api/buses`: the buses whose value a pattern or a limit can read (`busval`);
//! - `POST /api/command` with a `Command` as JSON (`"ZoomIn"`, `{"ShowRange": {"t0": 0, "t1": 1000}}`), or
//!   `{"command": C, "wait": true, "save_to": PATH}` (answered once the jobs it started are done; an export or a
//!   file it made written to PATH, feature `native`), or a list of commands applied in turn: the outcome.
//!
//! Times: ticks of the part (`t`, integers) and seconds from the part's start (`s`); `label` is the time as the
//! screen writes it on the time base chosen.

use crate::command::{Command, UiAction};
use crate::limits::Quantity;
use crate::session::{Delivery, Outcome};
use crate::stats::{LineStats, Scope, Stat};
use crate::{Session, Tick};
use serde_json::{Map, Value, json};

/// The API's version (its answers' `api`).
pub const API: u32 = 1;
/// The rows a request gives at most.
pub const MAX_ROWS: usize = 100_000;
/// The rows a request gives when it does not say.
pub const DEFAULT_ROWS: usize = 1000;

/// A request let in: its method, its path (`/api/...`), its query (`a=1&b=2`, without `?`), its body.
#[derive(Clone, Copy, Debug)]
pub struct Request<'a> {
    pub method: &'a str,
    pub path: &'a str,
    pub query: &'a str,
    pub body: &'a [u8],
}

/// The answer: an HTTP status and its JSON. `wait`: the frontend holds it until the session's jobs are done
/// (`finish_wait`); `ui`: what only the frontend does (a panel brought forward, ...), done by it.
#[derive(Clone, Debug, PartialEq)]
pub struct Reply {
    pub status: u16,
    pub body: Value,
    pub wait: bool,
    pub ui: Vec<UiAction>,
    /// where the outcomes delivered while it waited are written (`save_to`)
    pub save_to: Option<String>,
}

impl Reply {
    pub fn ok(body: Value) -> Reply {
        Reply {
            status: 200,
            body,
            wait: false,
            ui: vec![],
            save_to: None,
        }
    }
    pub fn error(status: u16, e: impl Into<String>) -> Reply {
        Reply::ok(json!({"ok": false, "error": e.into()})).with_status(status)
    }
    fn with_status(mut self, status: u16) -> Reply {
        self.status = status;
        self
    }
}

/// The query's value of `key` (percent-decoded), if any.
pub fn query_value(query: &str, key: &str) -> Option<String> {
    query.split('&').find_map(|kv| {
        let (k, v) = kv.split_once('=').unwrap_or((kv, ""));
        (decode(k) == key).then(|| decode(v))
    })
}

/// `%XX` and `+` decoded.
fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                match u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz"), 16) {
                    Ok(x) => {
                        out.push(x);
                        i += 2;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A request answered.
pub fn handle(s: &mut Session, req: &Request) -> Reply {
    let q = req.query;
    match (req.method, req.path) {
        ("GET", "/api/state") => Reply::ok(state(s)),
        ("GET", "/api/claims") => Reply::ok(claims(s)),
        ("GET", "/api/summary") => Reply::ok(crate::summary::Summary::of_session(s).to_json()),
        ("GET", "/api/rows") => match rows(s, q) {
            Ok(v) => Reply::ok(v),
            Err(e) => Reply::error(400, e),
        },
        ("GET", "/api/measure") => match measure(s, q) {
            Ok(v) => Reply::ok(v),
            Err(e) => Reply::error(400, e),
        },
        ("GET", "/api/periods") => Reply::ok(json!({
            "line": s.periods.line, "scope": s.periods.scope, "busy": s.periods.job.is_some(),
            "tick_hz": tick_hz(s),
            "view": s.period_view(),
            "table": s.periods.table.as_ref().map(|t| json!({
                "line": t.line, "range": t.range, "stats": t.stats, "rows": t.rows.len(), "truncated": t.truncated,
            })),
        })),
        ("GET", "/api/delays") => Reply::ok(json!({
            "from": s.delays.from, "from_edge": s.delays.from_edge, "to": s.delays.to, "to_edge": s.delays.to_edge,
            "scope": s.delays.scope, "limit": s.delays.limit, "busy": s.delays.job.is_some(),
            "tick_hz": tick_hz(s),
            "view": s.delay_view(),
            "rows": s.delays.table.as_ref().map(|t| {
                let first = query_value(q, "first").and_then(|x| x.parse().ok()).unwrap_or(0usize);
                let count = query_value(q, "count").and_then(|x| x.parse().ok()).unwrap_or(DEFAULT_ROWS).min(MAX_ROWS);
                t.rows.iter().skip(first).take(count).map(|r| json!([r.from, r.to])).collect::<Vec<_>>()
            }),
        })),
        ("GET", "/api/pattern") => Reply::ok(pattern(s)),
        ("GET", "/api/commands") => Reply::ok(json!(
            crate::command::CATALOGUE
                .iter()
                .map(|c| json!({"id": c.id, "en": c.en, "ja": c.ja, "keys": s.keymap.keys_of(c.id).iter().map(|k| k.to_string()).collect::<Vec<_>>()}))
                .collect::<Vec<_>>()
        )),
        ("GET", "/api/export") => match export(s, q) {
            Ok(v) => Reply::ok(v),
            Err(e) => Reply::error(400, e),
        },
        ("GET", "/api/buses") => Reply::ok(json!(
            s.bus_sources()
                .into_iter()
                .map(|(src, label)| json!({"source": src, "label": label}))
                .collect::<Vec<_>>()
        )),
        ("POST", "/api/command") => command(s, req.body),
        (_, p) if p.starts_with("/api/") => Reply::error(404, format!("no {} {p}", req.method)),
        _ => Reply::error(404, "not found"),
    }
}

fn tick_hz(s: &Session) -> Option<f64> {
    s.doc.as_ref().map(|d| d.tick_hz)
}

/// A tick as `{t, s, label}`.
fn at(s: &Session, t: Tick) -> Value {
    let hz = tick_hz(s).unwrap_or(1.0);
    json!({"t": t, "s": t as f64 / hz, "label": s.axis().label(t as f64)})
}

/// The session's state as the API gives it.
pub fn state(s: &Session) -> Value {
    let recording = s.doc.as_ref().map(|d| {
        let file: Option<String> = match &d.source {
            #[cfg(feature = "native")]
            crate::document::Source::Path(p) => Some(p.to_string_lossy().to_string()),
            _ => None,
        };
        json!({
            "title": d.title,
            "file": file,
            "part": d.part_number(),
            "parts": d.parts.iter().map(|p| p.number).collect::<Vec<_>>(),
            "ticks": d.n_ticks,
            "tick_hz": d.tick_hz,
            "seconds": d.n_ticks as f64 / d.tick_hz,
            "lines": d.lines.iter().map(|l| l.name.clone()).collect::<Vec<_>>(),
            "analog": d.analog.iter().map(|a| json!({"name": a.name, "unit": a.unit})).collect::<Vec<_>>(),
            "complete": d.complete,
            "markers_unsaved": d.markers.dirty,
        })
    });
    let markers: Vec<Value> = s
        .doc
        .as_ref()
        .map(|d| {
            d.markers
                .iter()
                .map(|m| {
                    json!({
                        "id": m.id, "name": m.name, "note": m.note, "color": m.color.map(|c| c.hex()),
                        "at": at(s, m.t), "end": m.end.map(|e| at(s, e)), "hidden": m.hidden, "line": m.line,
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    let view = |v: &crate::session::WaveView| {
        json!({
            "id": v.id.0,
            "focus": v.id == s.focus,
            "from": at(s, v.vp.t0.floor() as Tick),
            "to": at(s, v.vp.t1().ceil() as Tick),
            "linked": v.linked,
            "scroll": v.scroll_y,
        })
    };
    let item = s.item.map(|it| {
        let span = s.item_span();
        let text = s.analysis().and_then(|a| a.layer(it.claim, it.layer)).map(|l| {
            if it.row < l.track.len() {
                l.track.text(it.row).to_string()
            } else {
                String::new()
            }
        });
        json!({
            "claim": it.claim, "layer": it.layer, "row": it.row, "text": text,
            "from": span.map(|x| at(s, x.0)), "to": span.map(|x| at(s, x.1)),
        })
    });
    let cursor = |c: Option<Tick>| c.map(|t| at(s, t));
    json!({
        "api": API,
        "recording": recording,
        "time_base": s.time_base,
        "view": {
            "text": s.doc.as_ref().map(|_| s.view_time_text()),
            "focused": view(s.view()),
            "views": s.views.iter().map(view).collect::<Vec<_>>(),
        },
        "cursors": {
            "a": cursor(s.cursors[0]),
            "b": cursor(s.cursors[1]),
            "delta_s": match (s.cursors, tick_hz(s)) {
                ([Some(a), Some(b)], Some(hz)) => Some((b - a) as f64 / hz),
                _ => None,
            },
        },
        "selection": s.selection.map(|(a, b)| json!({"from": at(s, a), "to": at(s, b)})),
        "markers": markers,
        // a view narrowed to a range (null: the whole recording), and whether every marker is hidden
        "shown": s.doc.as_ref().and_then(|d| d.shown).map(|(a, b)| json!({"from": at(s, a), "to": at(s, b)})),
        "markers_hidden": s.markers_hidden,
        "item": item,
        "search": {"query": s.search.query, "count": s.search.count, "cur": s.search.cur},
        "pattern": {
            "searched": s.pattern.found.is_some(),
            "count": s.pattern.found.as_ref().map(|f| f.count),
            "cur": s.pattern.cur,
            "busy": s.pattern.job.is_some(),
            "stages": 1 + s.pattern.stages.len(),
        },
        "bands": s.bands,
        "measures": {
            "on": s.measures.on,
            "scope": s.measures.scope,
            "setup": s.measures.setup,
            "fails": s.measures.table.as_ref().map(|t| t.fails_total),
        },
        "analysis": s.analysis().map(|a| json!({
            "claims": a.claims.len(),
            "origin": format!("{:?}", a.origin).to_lowercase(),
            "error": a.error,
        })),
        "hints": s.hints,
        "lists": s.lists.iter().map(|l| json!({"id": l.id.0, "claim": l.claim, "layer": l.layer})).collect::<Vec<_>>(),
        "jobs": s.jobs().iter().map(|j| json!({
            "id": j.id.0, "kind": format!("{:?}", j.kind).to_lowercase(), "label": j.label,
            "state": format!("{:?}", j.state), "progress": j.progress,
        })).collect::<Vec<_>>(),
        "busy": s.busy(),
        "unsaved": s.unsaved().map(|u| json!({
            "capture": u.capture, "markers": u.markers, "notes": u.notes, "settings": u.settings,
            "moved": u.moved,
            // a save makes a file of its own: `{"Save": {"path": FILE}}` (or the command `{"Capture": {"Save": ...}}`)
            "new_file": u.new_file,
        })),
        "confirm": s.confirm().map(|c| json!({
            "reason": match c.reason {
                crate::session::Reason::Unsaved => "unsaved",
                crate::session::Reason::Changed => "changed",
                crate::session::Reason::Capturing => "capturing",
            },
            "title": c.unsaved.title,
            "cancel": c.can_cancel(),
            "answer_with": "{\"Unsaved\": \"Discard\"} / {\"Unsaved\": {\"Save\": {\"path\": null}}} / {\"Unsaved\": \"Cancel\"}",
        })),
        "error": s.last_error,
    })
}

/// The analysis's claims.
pub fn claims(s: &Session) -> Value {
    let Some(a) = s.analysis() else {
        return json!({"analysis": null, "claims": []});
    };
    json!({
        "analysis": {"origin": format!("{:?}", a.origin).to_lowercase(), "error": a.error},
        "claims": a.claims.iter().enumerate().map(|(i, c)| {
            let k = c.confidence();
            json!({
                "index": i,
                "title": c.title(),
                "protocol": c.protocol,
                "verdict": match &c.verdict {
                    crate::analysis::Verdict::Confirmed => "confirmed".to_string(),
                    crate::analysis::Verdict::Likely => "likely".to_string(),
                    crate::analysis::Verdict::Ambiguous => "ambiguous".to_string(),
                    crate::analysis::Verdict::Declared => "declared".to_string(),
                    crate::analysis::Verdict::Named => "named".to_string(),
                    crate::analysis::Verdict::Other(x) => x.clone(),
                },
                "score": c.score,
                "roles": c.roles.iter().map(|(r, l)| json!({"role": r, "line": l})).collect::<Vec<_>>(),
                "bus": c.bus,
                "params": c.params,
                "hidden": s.layout.hidden_claims.contains(&i),
                "confidence": {
                    "unread": k.unread, "restored": k.restored, "repaired": k.repaired,
                    "incomplete": k.incomplete, "errors": k.errors,
                },
                "layers": c.layers.iter().enumerate().map(|(j, l)| json!({
                    "index": j, "name": l.name, "rows": l.len(), "columns": l.columns,
                })).collect::<Vec<_>>(),
            })
        }).collect::<Vec<_>>(),
        "relations": a.relations,
    })
}

/// A time of the query: `t0` / `t1` as ticks, else `from` / `to` as times typed on the session's time base.
pub fn query_range(s: &Session, q: &str) -> Result<Option<(Tick, Tick)>, String> {
    let n = s.doc.as_ref().ok_or("no recording open")?.n_ticks;
    let ax = s.axis();
    let wall = s.time_base == crate::time::TimeBase::Wall;
    let tick = |k: &str, tk: &str| -> Result<Option<Tick>, String> {
        if let Some(v) = query_value(q, k) {
            return v
                .parse::<f64>()
                .map(|x| Some(x.round() as Tick))
                .map_err(|_| format!("{k}: a tick"));
        }
        if let Some(v) = query_value(q, tk) {
            let secs = crate::time::parse_secs(&v, wall).ok_or(format!("{tk}: not a time: {v}"))?;
            return Ok(Some(ax.tick(secs).round() as Tick));
        }
        Ok(None)
    };
    let (a, b) = (tick("t0", "from")?, tick("t1", "to")?);
    if a.is_none() && b.is_none() {
        return Ok(None);
    }
    let (a, b) = (a.unwrap_or(0).clamp(0, n), b.unwrap_or(n).clamp(0, n));
    if b <= a {
        return Err("an empty range".into());
    }
    Ok(Some((a, b)))
}

fn rows(s: &mut Session, q: &str) -> Result<Value, String> {
    let first = query_value(q, "first").and_then(|x| x.parse().ok()).unwrap_or(0usize);
    let count = query_value(q, "count")
        .and_then(|x| x.parse().ok())
        .unwrap_or(DEFAULT_ROWS)
        .min(MAX_ROWS);
    if let Some(l) = query_value(q, "list") {
        let id = crate::list::ListId(l.parse().map_err(|_| "list: a number")?);
        if s.list(id).is_none() {
            return Err(format!("no list {l}"));
        }
        let total = s.list_len(id);
        let columns = s.list_columns(id);
        let rows: Vec<Value> = s
            .list_rows(id, first, count)
            .into_iter()
            .map(|r| json!({"row": r.row, "cells": &r.cells[..], "status": status(r.status), "hit": r.hit, "selected": r.selected}))
            .collect();
        return Ok(json!({"list": id.0, "columns": columns, "total": total, "first": first, "rows": rows}));
    }
    let range = query_range(s, q)?;
    let claim: usize = query_value(q, "claim")
        .ok_or("claim=C (or list=ID)")?
        .parse()
        .map_err(|_| "claim: a number")?;
    let layer: usize = query_value(q, "layer").and_then(|x| x.parse().ok()).unwrap_or(0);
    let hz = tick_hz(s).unwrap_or(1.0);
    let a = s.analysis().ok_or("no analysis yet")?;
    let l = a
        .layer(claim, layer)
        .ok_or(format!("no layer {layer} of claim {claim}"))?;
    let idx = match range {
        Some((t0, t1)) => l.track.range(t0, t1),
        None => 0..l.track.len(),
    };
    let total = idx.len();
    let ax = s.axis();
    let rows: Vec<Value> = idx
        .skip(first)
        .take(count)
        .map(|i| {
            let it = l.track.item(i);
            json!({
                "row": i,
                "t0": it.s, "t1": it.e,
                "s0": it.s as f64 / hz, "s1": it.e as f64 / hz,
                "label": ax.label(it.s as f64),
                "status": status(it.status),
                "text": l.track.text(i),
                "fields": l.value(i).into_owned(),
            })
        })
        .collect();
    Ok(json!({
        "claim": claim, "layer": layer, "name": l.name, "columns": l.columns,
        "range": range, "total": total, "first": first, "rows": rows,
    }))
}

fn status(st: crate::ann::Status) -> &'static str {
    use crate::ann::Status as S;
    match st {
        S::Ok => "ok",
        S::Note => "note",
        S::Warn => "warn",
        S::Error => "error",
        S::Unread => "unread",
    }
}

/// A statistic in seconds (per: its units a second; 1 for a share).
fn stat_json(st: &Stat, per: f64) -> Value {
    if st.n == 0 {
        return json!({"n": 0});
    }
    json!({"n": st.n, "min": st.min / per, "mean": st.mean / per, "max": st.max / per, "sd": st.sd / per})
}

/// A line's measurements by quantity, in SI units (seconds, hertz, shares 0 to 1, the line's unit).
pub fn quantities(st: &LineStats, tick_hz: f64) -> Value {
    let sec = tick_hz;
    let mut m = Map::new();
    let put = |m: &mut Map<String, Value>, q: Quantity, v: Value| {
        m.insert(q.key().into(), v);
    };
    match st {
        LineStats::Digital(d) => {
            put(&mut m, Quantity::Edges, json!(d.edges));
            put(&mut m, Quantity::Frequency, json!(d.frequency(tick_hz)));
            put(&mut m, Quantity::HighShare, json!(d.high_share()));
            put(&mut m, Quantity::Period, stat_json(&d.period, sec));
            put(&mut m, Quantity::High, stat_json(&d.high, sec));
            put(&mut m, Quantity::Low, stat_json(&d.low, sec));
            put(&mut m, Quantity::Duty, stat_json(&d.duty, 1.0));
            m.insert("rising".into(), json!(d.rising));
            m.insert("falling".into(), json!(d.falling));
        }
        LineStats::Bus(b) => {
            m.insert(if b.words { "words" } else { "stretches" }.into(), json!(b.value.n));
            put(&mut m, Quantity::Value, stat_json(&b.value, 1.0));
        }
        LineStats::Analog(a) => {
            m.insert("samples".into(), json!(a.n));
            if a.n > 0 {
                put(&mut m, Quantity::Min, json!(a.min));
                put(&mut m, Quantity::Max, json!(a.max));
                put(&mut m, Quantity::Mean, json!(a.mean));
                put(&mut m, Quantity::Rms, json!(a.rms));
                put(&mut m, Quantity::Pp, json!(a.pp()));
                put(&mut m, Quantity::AcRms, json!(a.ac_rms));
                put(&mut m, Quantity::Top, json!(a.top));
                put(&mut m, Quantity::Base, json!(a.base));
                put(&mut m, Quantity::Amplitude, json!(a.amplitude()));
                m.insert("levels".into(), json!([a.lo_level, a.hi_level]));
            }
            put(&mut m, Quantity::Frequency, json!(a.frequency(tick_hz)));
            put(&mut m, Quantity::Period, stat_json(&a.period, sec));
            put(&mut m, Quantity::High, stat_json(&a.high, sec));
            put(&mut m, Quantity::Low, stat_json(&a.low, sec));
            put(&mut m, Quantity::Duty, stat_json(&a.duty, 1.0));
            put(&mut m, Quantity::Rise, stat_json(&a.rise, sec));
            put(&mut m, Quantity::Fall, stat_json(&a.fall, sec));
            put(&mut m, Quantity::Overshoot, stat_json(&a.overshoot, 1.0));
            put(&mut m, Quantity::Undershoot, stat_json(&a.undershoot, 1.0));
        }
        LineStats::Custom(c) => {
            // once over the range: its value; on each cycle: min / mean / max / σ of them
            if c.each {
                put(&mut m, Quantity::Custom, stat_json(&c.value, 1.0));
                m.insert("cycles".into(), json!(c.windows));
            } else {
                put(&mut m, Quantity::Custom, json!((c.value.n > 0).then_some(c.value.mean)));
            }
            if let Some(e) = &c.error {
                m.insert("error".into(), json!(e));
            }
        }
    }
    Value::Object(m)
}

/// A measurements table's lines, each with its values.
pub fn lines_json(t: &crate::stats::MeasureTable, tick_hz: f64) -> Value {
    (t.lines.iter())
        .map(|(name, unit, st)| {
            let kind = match st {
                LineStats::Analog(_) => "analog",
                LineStats::Bus(_) => "bus",
                LineStats::Digital(_) => "digital",
                LineStats::Custom(_) => "custom",
            };
            json!({"name": name, "kind": kind, "unit": unit, "values": quantities(st, tick_hz)})
        })
        .collect()
}

/// A measurements table as the API gives it.
pub fn table_json(s: &Session, t: &crate::stats::MeasureTable) -> Value {
    let hz = tick_hz(s).unwrap_or(1.0);
    json!({
        "from": at(s, t.range.0),
        "to": at(s, t.range.1),
        "tick_hz": hz,
        "lines": lines_json(t, hz),
        "checks": t.checks.iter().map(|c| json!({
            "line": c.line, "quantity": c.quantity, "limit": c.limit,
            "checked": c.checked, "failed": c.failed, "pass": c.pass(),
        })).collect::<Vec<_>>(),
        "fails": t.fails.iter().map(|f| json!({
            "line": f.line, "quantity": f.quantity, "value": f.value,
            "at": at(s, f.at), "t0": f.t0, "t1": f.t1,
        })).collect::<Vec<_>>(),
        "fails_total": t.fails_total,
    })
}

fn measure(s: &mut Session, q: &str) -> Result<Value, String> {
    let range = match query_range(s, q)? {
        Some(r) => r,
        None => {
            let scope = match query_value(q, "scope").as_deref() {
                None | Some("view") => Scope::View,
                Some("selection") => Scope::Selection,
                Some("whole") => Scope::Whole,
                Some(x) => return Err(format!("scope: view, selection or whole, not {x}")),
            };
            crate::stats::scope_range(s, scope).ok_or("no range (nothing selected?)")?
        }
    };
    let lines = query_value(q, "lines").map(|v| v.split(',').map(|x| x.trim().to_string()).collect());
    let t = s.measure_once(range, lines)?;
    Ok(table_json(s, &t))
}

/// A tool's table as text.
fn export(s: &mut Session, q: &str) -> Result<Value, String> {
    use crate::tables::ToolTable as T;
    let table = match query_value(q, "table").as_deref() {
        Some("measures") => T::Measures,
        Some("limit_fails") => T::LimitFails,
        Some("periods") => T::Periods,
        Some("delays") => T::Delays,
        Some("pattern") => T::PatternHits,
        Some("terminal") => T::Terminal(crate::terminal::TermId(
            query_value(q, "term").and_then(|x| x.parse().ok()).ok_or("term=ID")?,
        )),
        x => {
            return Err(format!(
                "table: measures, limit_fails, periods, delays, pattern or terminal, not {}",
                x.unwrap_or("none")
            ));
        }
    };
    let format = match query_value(q, "format").as_deref() {
        None | Some("csv") => crate::command::TableFormat::Csv,
        Some("json") => crate::command::TableFormat::Json,
        Some(x) => return Err(format!("format: csv or json, not {x}")),
    };
    match s.apply(Command::ExportTool { table, format })? {
        Outcome::Text { name, mime, text } => Ok(json!({"name": name, "mime": mime, "text": text})),
        _ => Err("nothing written".into()),
    }
}

fn pattern(s: &Session) -> Value {
    let p = &s.pattern;
    let first = p.cur.unwrap_or(0).saturating_sub(50);
    json!({
        "pattern": p.pattern,
        "stages": p.stages,
        "scope": p.scope,
        "busy": p.job.is_some(),
        "searched": p.found.is_some(),
        "count": p.found.as_ref().map(|f| f.count),
        "cur": p.cur,
        // up to 1000 hits from about the one gone to
        "hits": p.found.as_ref().map(|f| {
            f.hits.iter().enumerate().skip(first).take(DEFAULT_ROWS).map(|(i, h)| json!({
                "index": i, "t0": h.t0, "t1": h.t1, "at": h.at, "end": f.ends.get(i),
            })).collect::<Vec<_>>()
        }),
    })
}

/// An outcome as JSON (an export's text inline; a file's name and size), written to `save_to` when given.
pub fn outcome_json(o: &Outcome, save_to: Option<&str>) -> Result<Value, String> {
    let saved = |data: &[u8]| -> Result<Option<String>, String> {
        let Some(p) = save_to else { return Ok(None) };
        write_file(p, data)?;
        Ok(Some(p.to_string()))
    };
    Ok(match o {
        Outcome::None => json!({"kind": "none"}),
        Outcome::Text { name, mime, text } => {
            json!({"kind": "text", "name": name, "mime": mime, "text": text, "saved": saved(text.as_bytes())?})
        }
        Outcome::Copy { text, said } => json!({"kind": "copy", "text": text, "said": said}),
        Outcome::File { name, mime, bytes, .. } => {
            json!({"kind": "file", "name": name, "mime": mime, "size": bytes.len(), "saved": saved(&bytes[..])?})
        }
        Outcome::Ui(a) => json!({"kind": "ui", "action": a}),
    })
}

#[cfg(feature = "native")]
fn write_file(p: &str, data: &[u8]) -> Result<(), String> {
    std::fs::write(p, data).map_err(|e| format!("{p}: {e}"))
}

#[cfg(not(feature = "native"))]
fn write_file(p: &str, _data: &[u8]) -> Result<(), String> {
    Err(format!("{p}: no files here"))
}

fn command(s: &mut Session, body: &[u8]) -> Reply {
    let v: Value = match serde_json::from_slice(body) {
        Ok(v) => v,
        Err(e) => return Reply::error(400, format!("not JSON: {e}")),
    };
    let (cmds, wait, save_to) = match v {
        Value::Array(list) => (list, false, None),
        Value::Object(ref o) if o.contains_key("command") => {
            let c = o["command"].clone();
            let cmds = match c {
                Value::Array(l) => l,
                c => vec![c],
            };
            let wait = o.get("wait").and_then(Value::as_bool).unwrap_or(false);
            let save_to = o.get("save_to").and_then(Value::as_str).map(str::to_string);
            (cmds, wait, save_to)
        }
        c => (vec![c], false, None),
    };
    let mut outcomes = vec![];
    let mut ui = vec![];
    for c in cmds {
        let cmd: Command = match serde_json::from_value(c.clone()) {
            Ok(c) => c,
            Err(e) => {
                return Reply::error(400, format!("not a command: {c}: {e}"));
            }
        };
        // a rule that runs a program is the user's own, put in place or turned on in the app only
        if let Command::Auto(a) = &cmd
            && s.brings_program(a)
        {
            let mut r = Reply::error(403, crate::text::tr("auto.program_by_api", s.lang));
            r.body["done"] = json!(outcomes);
            r.ui = ui;
            return r;
        }
        match s.apply(cmd) {
            Ok(o) => {
                if let Outcome::Ui(a) = &o {
                    ui.push(*a);
                }
                match outcome_json(&o, save_to.as_deref()) {
                    Ok(j) => outcomes.push(j),
                    Err(e) => return Reply::error(500, e),
                }
            }
            Err(e) => {
                let mut r = Reply::error(422, e);
                r.body["done"] = json!(outcomes);
                r.ui = ui;
                return r;
            }
        }
    }
    let mut r = Reply::ok(json!({"ok": true, "outcomes": outcomes}));
    r.ui = ui;
    r.wait = wait;
    r.save_to = save_to;
    if !wait {
        r.body["busy"] = json!(s.busy());
    }
    r
}

/// A reply that waited for the jobs: what they delivered (written to its `save_to` when given), the jobs' end.
pub fn finish_wait(s: &Session, r: &mut Reply, deliveries: Vec<Delivery>) {
    let mut out = vec![];
    for d in deliveries {
        out.push(match d {
            Delivery::Outcome(o) => {
                outcome_json(&o, r.save_to.as_deref()).unwrap_or_else(|e| json!({"kind": "failed", "error": e}))
            }
            Delivery::Notice(k) => json!({"kind": "notice", "text": crate::text::tr(k, s.lang)}),
            Delivery::Note(t) => json!({"kind": "notice", "text": t}),
            Delivery::Sound => json!({"kind": "sound"}),
            Delivery::Failed(e) => json!({"kind": "failed", "error": e}),
        });
    }
    r.body["deliveries"] = json!(out);
    r.body["busy"] = json!(s.busy());
    r.body["error"] = json!(s.last_error);
    r.body["jobs_failed"] = json!(
        s.jobs()
            .iter()
            .filter_map(|j| match &j.state {
                crate::job::JobState::Failed(e) => Some(json!({"label": j.label, "error": e})),
                _ => None,
            })
            .collect::<Vec<_>>()
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queries() {
        assert_eq!(query_value("a=1&b=x%20y+z", "b").as_deref(), Some("x y z"));
        assert_eq!(query_value("a=1&b=2", "c"), None);
        assert_eq!(query_value("flag&a=1", "flag").as_deref(), Some(""));
        assert_eq!(query_value("from=1%C2%B5s", "from").as_deref(), Some("1µs"));
        assert_eq!(query_value("x=%", "x").as_deref(), Some("%"));
    }
}
