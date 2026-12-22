//! What the screen's "Results" shows, top to bottom (one place for it, where there were two: the summary and the
//! buses found): a line that says how it went, the verdict only where something judges the recording, the buses
//! found, how well they read, the recording's state, and, with nothing to judge it, the way to set conditions.
//! The words and their order are here, so the desktop app and the web say the same; the document the command line
//! and MCP give is `summary`'s.

use crate::Session;
use crate::analysis::{Claim, Verdict as Sure};
use crate::lane_info::{layer_name, protocol_name, speed_of};
use crate::plan::fill;
use crate::summary::{Level, Row, Section, Summary};
use crate::text::{Lang, tr};
use serde::Serialize;

/// A bus found, as a line of the list.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct BusRow {
    /// its index in the analysis's claims
    pub claim: usize,
    pub level: Level,
    /// "SPI"
    pub name: String,
    /// its lines and speed: "D3 D4 D5 D6 · 100 kHz"
    pub lines: String,
    /// what stands at the row's end: how many it read ("20 transfers"), or how sure the reading is when it is not
    pub value: String,
    /// what is to be looked at: errors, stretches not read (None: nothing)
    pub warn: Option<String>,
}

/// The "Results" side, top to bottom.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Results {
    /// how it went, in a line
    pub level: Level,
    pub headline: String,
    /// the verdict's rows (empty: nothing judges the recording)
    pub verdict: Vec<Row>,
    pub buses: Vec<BusRow>,
    /// in the buses' place, why there are none (being analyzed, none found, the analysis failed)
    pub no_buses: Option<Row>,
    pub quality: Vec<Row>,
    pub recording: Vec<Row>,
    /// the capture just taken lost data: what to take it at instead (its link gone: said among the rows)
    pub advice: Option<String>,
    /// nothing judges the recording: the way to set conditions is offered
    pub offer_conditions: bool,
}

/// "20 transfers", "転送 20".
pub fn count_text(n: usize, layer: &str, lang: Lang) -> String {
    fill(
        tr("results.count", lang),
        &[("n", n.to_string()), ("what", layer_name(layer, lang))],
    )
}

fn sure(c: &Claim) -> bool {
    matches!(c.verdict, Sure::Confirmed | Sure::Declared)
}

/// Claim `i` as a line of the buses found; `tick_hz` the recording's tick rate.
pub fn bus_row(i: usize, c: &Claim, tick_hz: Option<f64>, lang: Lang) -> BusRow {
    let k = c.confidence();
    let mut on: Vec<&str> = vec![];
    for (_, l) in crate::lane_info::roles_in_order(c) {
        if !on.contains(&l) {
            on.push(l);
        }
    }
    let mut lines = on.join(" ");
    if let Some(s) = speed_of(c, tick_hz) {
        lines += &format!(" · {s}");
    }
    let value = if sure(c) {
        c.layers
            .first()
            .map(|l| count_text(c.items.get(&l.name).copied().unwrap_or(l.len()), &l.name, lang))
            .unwrap_or_default()
    } else {
        tr(c.verdict.text_key(), lang).to_string()
    };
    let mut warn = vec![];
    for (n, key) in [(k.errors, "summary.errors"), (k.unread, "summary.unread")] {
        if n > 0 {
            warn.push(fill(tr(key, lang), &[("n", n.to_string())]));
        }
    }
    BusRow {
        claim: i,
        level: if k.errors > 0 {
            Level::Fail
        } else if sure(c) {
            Level::Ok
        } else {
            Level::Warn
        },
        name: protocol_name(&c.protocol),
        lines,
        value,
        warn: (!warn.is_empty()).then(|| warn.join(" · ")),
    }
}

/// How it went in a line: the worst first (data lost, a verdict failed, the analysis failed), then what is to be
/// looked at, else that every bus was read.
fn headline(s: &Session, sum: &Summary, n_buses: usize) -> (Level, String) {
    let lang = s.lang;
    let t = |k: &'static str| tr(k, lang);
    let said = |k: &'static str, name: &str, v: String| fill(t(k), &[(name, v)]);
    let judged = |v: &crate::summary::Verdict| {
        if v.ng > 0 {
            Some((Level::Fail, said("results.failed", "n", v.ng.to_string())))
        } else if v.unchecked > 0 {
            Some((Level::Warn, said("results.unchecked", "n", v.unchecked.to_string())))
        } else {
            None
        }
    };
    let verdict = sum.verdict.as_ref().and_then(judged);
    let Some(rec) = &sum.recording else {
        return match (&sum.verdict, verdict) {
            (_, Some(v)) => v,
            (Some(_), None) => (Level::Ok, t("results.passed").into()),
            (None, None) => (Level::Dim, t("summary.no_recording").into()),
        };
    };
    if !rec.complete {
        return (Level::Fail, t("results.lost").into());
    }
    if let Some(v) = verdict.clone().filter(|v| v.0 == Level::Fail) {
        return v;
    }
    if sum.analysing {
        return (Level::Dim, t("summary.analysing").into());
    }
    if sum.analysis_error.is_some() {
        return (Level::Fail, t("results.analysis_failed").into());
    }
    if sum.buses.is_none() {
        return (Level::Dim, t("summary.not_analysed").into());
    }
    if n_buses == 0 {
        return (Level::Warn, t("summary.no_buses").into());
    }
    if let Some(u) = sum.quality.as_ref().and_then(|q| q.undersampled.first()) {
        return (Level::Warn, said("results.too_slow", "clock", u.clock.clone()));
    }
    let bad: usize = sum.buses.iter().flatten().map(|b| b.errors).sum();
    if bad > 0 {
        return (Level::Warn, said("results.errors", "n", bad.to_string()));
    }
    if let Some(v) = verdict {
        return v;
    }
    // a reading not certain: which line to look at (a bus of several lines by its protocol)
    let unsure: Vec<String> = s
        .analysis()
        .map(|a| &a.claims[..])
        .unwrap_or(&[])
        .iter()
        .filter(|c| !sure(c))
        .map(|c| match &c.roles[..] {
            [(_, l)] => s.layout.shown_name(l).to_string(),
            _ => protocol_name(&c.protocol),
        })
        .collect();
    if !unsure.is_empty() {
        return (
            Level::Warn,
            said("results.unsure", "what", unsure.join(t("results.and"))),
        );
    }
    let k = if sum.verdict.is_some() {
        "results.passed_read"
    } else {
        "results.read"
    };
    (Level::Ok, said(k, "n", n_buses.to_string()))
}

/// What to take the recording open at instead, when it is the capture just taken and lost data.
fn advice(s: &Session) -> Option<String> {
    let run = s.capture.run.as_ref().filter(|r| !r.link_lost)?;
    let taken = s.doc.as_ref().is_some_and(|d| d.title == run.name);
    taken.then(|| s.capture.loss_advice(s.lang)).flatten()
}

impl Results {
    /// Of what a session has open.
    pub fn of(s: &Session) -> Results {
        let lang = s.lang;
        let sum = Summary::of_session(s);
        let hz = s.doc.as_ref().map(|d| d.tick_hz);
        let buses: Vec<BusRow> = s
            .analysis()
            .filter(|a| a.error.is_none())
            .map(|a| {
                let rows = a.claims.iter().enumerate();
                rows.map(|(i, c)| bus_row(i, c, hz, lang)).collect()
            })
            .unwrap_or_default();
        let (level, headline) = headline(s, &sum, buses.len());
        let judged = sum.verdict.is_some();
        let mut r = Results {
            level,
            headline,
            verdict: vec![],
            buses,
            no_buses: None,
            quality: vec![],
            recording: vec![],
            advice: advice(s),
            offer_conditions: !judged && sum.recording.is_some(),
        };
        for row in sum.rows(lang) {
            match row.section {
                Section::Verdict if judged => r.verdict.push(row),
                Section::Verdict => {}
                Section::Buses if r.buses.is_empty() && r.no_buses.is_none() => r.no_buses = Some(row),
                Section::Buses => {}
                // while it is being analyzed, said once (in the buses' place)
                Section::Quality if row.level == Level::Dim => {}
                Section::Quality => r.quality.push(row),
                Section::Recording => r.recording.push(row),
            }
        }
        r
    }
}
