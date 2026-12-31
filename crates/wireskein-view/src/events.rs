//! What changed in a session, told as events (the automation API's `GET /api/events`, docs/interface.md §7.1): a
//! frontend keeps a `Watch` per session and asks it each frame what changed since; the events are JSON objects with
//! a `kind`. The core keeps no clock: the frontend gives the time (seconds of its own), which throttles the ones
//! that come often (a job's progress, a capture's, the view moved).
//!
//! Kinds: `opened` / `closed` (a recording), `analysis` (an analysis put in place), `jobs` (their progress, at most
//! every `EVERY` seconds) and `jobs_done`, `capture` (its progress, throttled the same) and `capture_end`, `marker`
//! (added) and `marker_removed`, `view` (the focused view moved: its last place once it has been still or at most
//! every `EVERY` seconds), `confirm` (a question waits), `error` (a command refused).

use crate::capture::RunState;
use crate::{Session, Tick};
use serde_json::{Value, json};
use std::collections::BTreeSet;

/// The least time between two events of a kind that comes often (seconds).
pub const EVERY: f64 = 0.25;

/// What a session was last seen as.
#[derive(Clone, Debug, Default)]
pub struct Watch {
    seen: bool,
    doc: Option<(u64, String)>,
    analysis_gen: u64,
    busy: bool,
    jobs_at: f64,
    jobs_sent: Vec<(u64, u32)>,
    capture: Option<(u64, String)>,
    capture_at: f64,
    capture_sent: Option<(u64, u64)>,
    markers: (u64, BTreeSet<u32>),
    view_sent: Option<(u32, f64, f64)>,
    view_at: f64,
    confirm: bool,
    error: Option<String>,
}

fn at(s: &Session, t: Tick) -> Value {
    let hz = s.doc.as_ref().map(|d| d.tick_hz).filter(|h| *h > 0.0).unwrap_or(1.0);
    json!({"t": t, "s": t as f64 / hz, "label": s.axis().label(t as f64)})
}

fn state_name(st: &RunState) -> String {
    match st {
        RunState::Queued => "queued".into(),
        RunState::Running => "running".into(),
        RunState::Done { .. } => "done".into(),
        RunState::Failed(_) => "failed".into(),
    }
}

impl Watch {
    pub fn new() -> Watch {
        Watch::default()
    }

    /// What changed since the last call, at time `now` (seconds, the frontend's clock). The first call only looks:
    /// it tells nothing.
    pub fn poll(&mut self, s: &Session, now: f64) -> Vec<Value> {
        let mut out = vec![];
        let first = !self.seen;
        self.seen = true;
        // the recording
        let doc = s.doc.as_ref().map(|d| (d.generation, d.title.clone()));
        if doc.as_ref().map(|d| d.0) != self.doc.as_ref().map(|d| d.0) {
            if !first {
                if let Some((_, title)) = &self.doc
                    && doc.is_none()
                {
                    out.push(json!({"kind": "closed", "recording": title}));
                }
                if let Some(d) = &s.doc {
                    let file: Option<String> = match &d.source {
                        #[cfg(feature = "native")]
                        crate::document::Source::Path(p) => Some(p.to_string_lossy().to_string()),
                        _ => None,
                    };
                    out.push(json!({
                        "kind": "opened", "recording": d.title, "file": file, "ticks": d.n_ticks,
                        "tick_hz": d.tick_hz, "part": d.part_number(), "complete": d.complete,
                    }));
                }
            }
            self.doc = doc;
            // markers of another recording: not "added"
            self.markers = (self.doc.as_ref().map(|d| d.0).unwrap_or(0), marker_ids(s));
            self.view_sent = None;
        }
        // the analysis
        if s.analysis_gen != self.analysis_gen {
            self.analysis_gen = s.analysis_gen;
            if !first && let Some(a) = s.analysis() {
                out.push(json!({
                    "kind": "analysis", "claims": a.claims.len(),
                    "origin": format!("{:?}", a.origin).to_lowercase(), "error": a.error,
                }));
            }
        }
        // the jobs: their progress throttled, then when all are done
        let busy = s.busy();
        if busy {
            let jobs = s.jobs();
            let now_p: Vec<(u64, u32)> = jobs.iter().map(|j| (j.id.0, (j.progress * 1000.0) as u32)).collect();
            if !first && now_p != self.jobs_sent && now - self.jobs_at >= EVERY {
                self.jobs_at = now;
                self.jobs_sent = now_p;
                out.push(json!({
                    "kind": "jobs",
                    "jobs": jobs.iter().map(|j| json!({
                        "id": j.id.0, "kind": format!("{:?}", j.kind).to_lowercase(), "label": j.label,
                        "state": format!("{:?}", j.state), "progress": j.progress,
                    })).collect::<Vec<_>>(),
                }));
            }
        } else if self.busy && !first {
            self.jobs_sent.clear();
            out.push(json!({"kind": "jobs_done"}));
        }
        self.busy = busy;
        // the capture
        if let Some(r) = &s.capture.run {
            let st = state_name(&r.state);
            let was = self.capture.clone();
            let ended = matches!(r.state, RunState::Done { .. } | RunState::Failed(_));
            if was.as_ref() != Some(&(r.id, st.clone())) {
                self.capture = Some((r.id, st.clone()));
                if !first && ended {
                    let (lost, error) = match &r.state {
                        RunState::Done { lost } => (*lost, None),
                        RunState::Failed(e) => (0, Some(e.clone())),
                        _ => (0, None),
                    };
                    out.push(json!({
                        "kind": "capture_end", "id": r.id, "state": st, "lost": lost, "error": error,
                        "saved": r.saved,
                    }));
                } else if !first {
                    out.push(json!({"kind": "capture", "id": r.id, "state": st}));
                    self.capture_at = now;
                }
            } else if !ended
                && !first
                && now - self.capture_at >= EVERY
                && let Some(p) = s.capture.progress()
            {
                let key = (r.id, p.bytes ^ ((p.elapsed_s * 1000.0) as u64));
                if self.capture_sent != Some(key) {
                    self.capture_sent = Some(key);
                    self.capture_at = now;
                    out.push(json!({
                        "kind": "capture", "id": r.id, "state": st, "fraction": p.fraction,
                        "elapsed_s": p.elapsed_s, "bytes": p.bytes, "of_bytes": p.of_bytes, "losses": p.losses,
                    }));
                }
            }
        }
        // the markers of the same recording
        let ids = marker_ids(s);
        if ids != self.markers.1 {
            if !first && let Some(d) = &s.doc {
                for m in d.markers.iter().filter(|m| !self.markers.1.contains(&m.id.0)) {
                    out.push(json!({
                        "kind": "marker", "id": m.id.0, "name": m.name, "at": at(s, m.t),
                        "end": m.end.map(|e| at(s, e)),
                    }));
                }
                for id in self.markers.1.difference(&ids) {
                    out.push(json!({"kind": "marker_removed", "id": id}));
                }
            }
            self.markers.1 = ids;
        }
        // the focused view: told when it moved, at most every EVERY seconds (the last place once it is still: the
        // frontend asks again while `pending`)
        if s.doc.is_some() {
            let v = s.view();
            let cur = (v.id.0, v.vp.t0, v.vp.t1());
            if first || self.view_sent.is_none() {
                self.view_sent = Some(cur);
            } else if self.view_sent != Some(cur) && now - self.view_at >= EVERY {
                self.view_sent = Some(cur);
                self.view_at = now;
                out.push(json!({
                    "kind": "view", "view": cur.0, "from": at(s, cur.1.floor() as Tick),
                    "to": at(s, cur.2.ceil() as Tick), "text": s.view_time_text(),
                }));
            }
        }
        // a question, a refusal
        let confirm = s.confirm();
        if confirm.is_some() != self.confirm {
            self.confirm = confirm.is_some();
            if !first && let Some(c) = confirm {
                out.push(json!({
                    "kind": "confirm",
                    "reason": match c.reason {
                        crate::session::Reason::Unsaved => "unsaved",
                        crate::session::Reason::Changed => "changed",
                        crate::session::Reason::Capturing => "capturing",
                    },
                    "title": c.unsaved.title, "cancel": c.can_cancel(),
                }));
            }
        }
        if s.last_error != self.error {
            self.error = s.last_error.clone();
            if !first && let Some(e) = &s.last_error {
                out.push(json!({"kind": "error", "error": e}));
            }
        }
        out
    }

    /// Whether something is held back by the throttle (the frontend asks again after `EVERY`).
    pub fn pending(&self, s: &Session) -> bool {
        let moved = s.doc.is_some() && {
            let v = s.view();
            self.view_sent.is_some_and(|x| x != (v.id.0, v.vp.t0, v.vp.t1()))
        };
        moved || self.busy || s.capture.busy()
    }
}

fn marker_ids(s: &Session) -> BTreeSet<u32> {
    s.doc
        .as_ref()
        .map(|d| d.markers.iter().map(|m| m.id.0).collect())
        .unwrap_or_default()
}

/// The kinds of event there are (what `kinds=` may name).
pub const KINDS: &[&str] = &[
    "opened",
    "closed",
    "analysis",
    "jobs",
    "jobs_done",
    "capture",
    "capture_end",
    "marker",
    "marker_removed",
    "view",
    "confirm",
    "error",
    "tabs",
];
