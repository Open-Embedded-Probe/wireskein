//! What the screen's "Results" shows, top to bottom (one place for it, where there were two: the summary and the
//! buses found): a line that says how it went, the verdict only where something judges the recording, the buses
//! found, how well they read, the recording's state, and, with nothing to judge it, the way to set conditions.
//! The words and their order are here, so the desktop app and the web say the same; the document the command line
//! and MCP give is `summary`'s.

use crate::Session;
use crate::analysis::{Claim, Verdict as Sure};
use crate::lane_info::{layer_name, protocol_name, speed_and_format};
use crate::plan::fill;
use crate::summary::{Level, Row, Section, Summary};
use crate::text::{Lang, tr};
use serde::Serialize;

/// The room at the right of the ribbon's tabs (px) from which the line of results stands there; with less it has a row
/// of its own under the ribbon.
pub const LINE_BESIDE_TABS: f32 = 640.0;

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
    /// what a pointer held over it shows: its lines and speed, and for a reading not confirmed why it is not
    /// (`lane_info::why_unsure`)
    pub tip: String,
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
    /// under the buses, what the lines in none of them do
    pub lines: Vec<Row>,
    pub quality: Vec<Row>,
    pub recording: Vec<Row>,
    /// the capture just taken lost data: what to take it at instead (its link gone: said among the rows)
    pub advice: Option<String>,
    /// nothing judges the recording: the way to set conditions is offered
    pub offer_conditions: bool,
}

/// A capture running, as the line of results says it in the results' place.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Live {
    /// "Capturing", "Waiting for the trigger", "Reading back"
    pub state: String,
    /// "1.25 s"
    pub elapsed: String,
    /// "100 MS/s"
    pub rate: String,
    /// "12.4 MB" (of a known total: "12.4 MB / 64 MB")
    pub taken: String,
    /// what waits to be written, of what may: "0.5 MB / 256 MB"
    pub backlog: String,
    /// the same as a share, 0 to 1
    pub backlog_fraction: f64,
    /// how far, 0 to 1, when it can be told
    pub fraction: Option<f64>,
    pub losses: usize,
    /// it waits for its trigger and can be told to take it now (`CaptureCmd::ForceTrigger`)
    pub can_force: bool,
    /// told to stop, not yet stopped
    pub stopping: bool,
}

/// The one line of results over the waveform (docs/design.md §6): quiet when all is well, the problems standing
/// out. While a capture runs, `live` is shown in its place.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ResultLine {
    pub level: Level,
    pub headline: String,
    /// the buses found, a chip each
    pub buses: Vec<BusRow>,
    /// what is to be looked at (empty: nothing): the reading's quality, data lost; where a click leads in `go`
    pub problems: Vec<Row>,
    /// the recording in a few words: "5.686 ms · 100 MS/s · 7 channels" (empty: none open); a view narrowed: the
    /// length of the range shown (`notes` says of how much)
    pub facts: String,
    /// what is always said in words, each with its button (`range::LineNote`): the view narrowed and the way
    /// back, the analysis of a range only, the active part offered, markers hidden. Never left out for room
    pub notes: Vec<crate::range::LineNote>,
    pub live: Option<Live>,
    /// the recording is being read (its analysis queued or running): the headline says so, and a frontend draws
    /// its moving mark beside it, so the time between a capture's end and its results is never a still screen
    pub working: bool,
}

/// The widths of the line's parts, as the frontend that draws it measured them (each with what is around it).
#[derive(Clone, Debug, Default, PartialEq, serde::Deserialize)]
#[serde(default)]
pub struct LineRoom {
    /// the whole line
    pub total: f32,
    /// the mark and the headline
    pub head: f32,
    /// what is always there after the headline: "Add a bus", "Analyze again", and the count of what is left out
    pub fixed: f32,
    /// the recording's facts at the right (0: there are none)
    pub facts: f32,
    /// each problem's chip, each bus's
    pub problems: Vec<f32>,
    pub buses: Vec<f32>,
}

/// What of the line is shown in its room.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct LineFit {
    /// the recording's facts
    pub facts: bool,
    /// the headline cut short to this width (None: whole)
    pub head_cut: Option<f32>,
    /// the problems and the buses shown, by their indices; how many of both are left out (counted on the line)
    pub problems: Vec<usize>,
    pub buses: Vec<usize>,
    pub hidden: usize,
}

/// The least a headline cut short keeps.
const HEAD_MIN: f32 = 60.0;

/// The chips that fit `left`: the problems first (they are what is to be seen), then the buses, each in its
/// order; what does not fit is counted.
pub fn fit_chips(mut left: f32, problems: &[f32], buses: &[f32]) -> (Vec<usize>, Vec<usize>, usize) {
    let mut hidden = 0;
    let mut take = |ws: &[f32]| {
        let mut shown = vec![];
        for (i, w) in ws.iter().enumerate() {
            if left >= *w {
                left -= *w;
                shown.push(i);
            } else {
                hidden += 1;
            }
        }
        shown
    };
    let p = take(problems);
    let b = take(buses);
    (p, b, hidden)
}

/// What the line shows in its room, and what it leaves out first: the recording's facts, then the buses, then the
/// problems; the headline alone is cut short, and only when the line cannot hold it with the two actions.
pub fn fit_line(r: &LineRoom) -> LineFit {
    let facts = r.facts > 0.0 && r.total >= r.head + r.fixed + r.facts;
    let room = r.total - if facts { r.facts } else { 0.0 };
    let head_room = (room - r.fixed).max(HEAD_MIN);
    let head_cut = (r.head > head_room).then_some(head_room);
    let left = room - r.head.min(head_room) - r.fixed;
    let (problems, buses, hidden) = fit_chips(left, &r.problems, &r.buses);
    LineFit {
        facts,
        head_cut,
        problems,
        buses,
        hidden,
    }
}

impl BusRow {
    /// As a chip of the line: "SPI 7.69 MHz · 8 transfers".
    pub fn chip(&self) -> String {
        match self.lines.rsplit_once(" · ").map(|(_, s)| s) {
            Some(s) => format!("{} {s} · {}", self.name, self.value),
            None => format!("{} {}", self.name, self.value),
        }
    }
}

fn bytes_text(n: u64) -> String {
    const K: f64 = 1024.0;
    let v = n as f64;
    if v >= K * K * K {
        format!("{:.2} GB", v / (K * K * K))
    } else if v >= K * K {
        format!("{:.1} MB", v / (K * K))
    } else if v >= K {
        format!("{:.1} kB", v / K)
    } else {
        format!("{n} B")
    }
}

impl Session {
    /// What stands in the middle of the waveform while there is nothing to draw there yet: a capture started whose
    /// recording has no sample so far (a device that gives its samples at the end, a trigger waited for) says that
    /// it runs, with its device's name. None once a sample is there, or with no capture running.
    pub fn wave_note(&self) -> Option<String> {
        let m = &self.capture;
        let run = m.run.as_ref().filter(|_| m.capturing())?;
        // (its growing recording is as long as what was asked from the start: what it took so far is the build's)
        if m.live.as_ref().is_some_and(|l| l.run == run.id && l.build.n_ticks > 0) {
            return None;
        }
        let lang = self.lang;
        let device = crate::start::device_rows(self)
            .into_iter()
            .find(|d| d.source == run.settings.source)
            .map(|d| d.label)
            .unwrap_or_else(|| run.settings.source.clone());
        let k = if m.can_force() {
            "wave.note_waiting"
        } else {
            "wave.note_capturing"
        };
        Some(fill(tr(k, lang), &[("device", device)]))
    }

    /// The line of results as it stands.
    pub fn result_line(&self) -> ResultLine {
        let lang = self.lang;
        let t = |k: &'static str| tr(k, lang);
        let r = Results::of(self);
        let mut problems: Vec<Row> = r
            .recording
            .iter()
            .filter(|x| x.level == Level::Fail)
            .chain(
                r.quality
                    .iter()
                    .filter(|x| matches!(x.level, Level::Fail | Level::Warn)),
            )
            .cloned()
            .collect();
        for b in &r.buses {
            if let Some(w) = &b.warn {
                problems.push(Row {
                    section: Section::Buses,
                    level: b.level,
                    text: format!("{} {w}", b.name),
                    go: Some(crate::summary::Target::Bus { claim: b.claim }),
                    rate_hz: None,
                });
            }
            // what the analysis found on it, unless its warning says it already
            if let (Some(a), Some(d)) = (self.analysis(), &self.doc)
                && let Some((level, said)) = a.findings_said(b.claim, d.tick_hz, &self.layout, lang)
            {
                use crate::ann::Status;
                problems.push(Row {
                    section: Section::Buses,
                    level: match level {
                        Status::Error => Level::Fail,
                        Status::Warn => Level::Warn,
                        _ => Level::Note,
                    },
                    text: format!("{} {said}", b.name),
                    go: Some(crate::summary::Target::Findings { claim: b.claim }),
                    rate_hz: None,
                });
            }
        }
        let facts = match &self.doc {
            Some(d) => {
                let n = d.n_own_lines() + d.analog.len();
                [
                    crate::range::brief(&self.axis().duration((d.bounds().1 - d.bounds().0) as f64)),
                    crate::summary::fmt_rate(d.tick_hz),
                    fill(t("rl.channels"), &[("n", n.to_string())]),
                ]
                .join(" · ")
            }
            None => String::new(),
        };
        let m = &self.capture;
        let live = m.progress().filter(|_| m.capturing()).map(|p| {
            use crate::capture::RunState;
            use wireskein_capture::driver::Stage;
            let state = match (&p.state, p.stage) {
                (RunState::Queued, _) => t("cap.state_queued"),
                (_, Some(Stage::Reading)) => t("cap.stage_reading"),
                _ if m.can_force() => t("rl.waiting"),
                _ => t("cap.state_running"),
            };
            Live {
                state: state.to_string(),
                elapsed: format!("{:.2} s", p.elapsed_s),
                rate: crate::summary::fmt_rate(m.settings.rate_hz as f64),
                taken: match p.of_bytes {
                    Some(o) => format!("{} / {}", bytes_text(p.bytes), bytes_text(o)),
                    None => bytes_text(p.bytes),
                },
                backlog: format!("{} / {}", bytes_text(p.backlog), bytes_text(p.budget)),
                backlog_fraction: p.backlog_fraction(),
                fraction: p.fraction,
                losses: p.losses,
                can_force: m.can_force(),
                stopping: m.run.as_ref().is_some_and(|r| r.stopping),
            }
        });
        ResultLine {
            level: r.level,
            headline: r.headline,
            buses: r.buses,
            problems,
            facts,
            notes: self.line_notes(),
            working: live.is_none() && self.analysing(),
            live,
        }
    }
}

/// "20 transfers", "転送 20"; of what a part was told, by its name: "SHT30 ×20".
pub fn count_text(n: usize, layer: &str, lang: Lang) -> String {
    if layer.starts_with(|c: char| c.is_uppercase() || c.is_ascii_digit()) {
        return format!("{} ×{n}", layer_name(layer, lang));
    }
    fill(
        tr("results.count", lang),
        &[("n", n.to_string()), ("what", layer_name(layer, lang))],
    )
}

fn sure(c: &Claim) -> bool {
    matches!(c.verdict, Sure::Confirmed | Sure::Declared)
}

/// Claim `i` as a line of the buses found; `tick_hz` the recording's tick rate.
pub fn bus_row(i: usize, c: &Claim, tick_hz: Option<f64>, layout: &crate::layout::Layout, lang: Lang) -> BusRow {
    let k = c.confidence();
    let mut on: Vec<&str> = vec![];
    for (_, l) in crate::lane_info::roles_in_order(c) {
        // (a digital line made of a voltage by the voltage's name)
        let l = layout.made_of(l).unwrap_or(l);
        if !on.contains(&l) {
            on.push(l);
        }
    }
    let lines = on.join(" ") + &speed_and_format(c, tick_hz, lang);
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
    warn.extend(c.unanswered.as_ref().map(|u| u.text(lang)));
    // (a UART's rate near a usual one, off it by more than a receiver set to that one takes)
    let off = crate::lane_info::off_text(c, tick_hz, lang);
    warn.extend(off.clone());
    // (a flash's lines whose order nothing in the recording tells: its bytes are read in the order assumed)
    let unordered: Vec<&str> = c.params["unordered"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| c.roles.iter().find(|(x, _)| Some(x.as_str()) == r.as_str()))
        .map(|(_, l)| l.as_str())
        .collect();
    if !unordered.is_empty() {
        warn.push(fill(tr("results.unordered", lang), &[("lines", unordered.join(", "))]));
    }
    BusRow {
        claim: i,
        level: if k.errors > 0 {
            Level::Fail
        } else if sure(c) && c.unanswered.is_none() && unordered.is_empty() && off.is_none() {
            Level::Ok
        } else {
            Level::Warn
        },
        name: protocol_name(&c.protocol),
        tip: match crate::lane_info::why_unsure(c, lang) {
            Some(w) => format!("{lines}\n{}: {w}", tr(c.verdict.text_key(), lang)),
            None => lines.clone(),
        },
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
    if sum.nothing_moves() {
        return (Level::Warn, t("results.still").into());
    }
    if let Some(d) = sum.other_lines.iter().find(|d| n_buses == 0 && d["does"] == "fast") {
        let line = d["line"].as_str().unwrap_or("").to_string();
        return (Level::Warn, said("results.too_slow", "clock", line));
    }
    if sum.buses.is_none() {
        return (Level::Dim, t("summary.not_analysed").into());
    }
    if let Some(n) = sum.lines_known() {
        return (Level::Ok, said("results.lines", "n", n.to_string()));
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
                rows.map(|(i, c)| bus_row(i, c, hz, &s.layout, lang)).collect()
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
            lines: vec![],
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
                // (the buses have rows of their own)
                Section::Buses if row.go.is_none() => r.lines.push(row),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_leaves_out_the_facts_then_the_buses_then_the_problems() {
        let room = |total: f32| LineRoom {
            total,
            head: 200.0,
            fixed: 150.0,
            facts: 180.0,
            problems: vec![90.0, 90.0],
            buses: vec![100.0, 100.0, 100.0],
        };
        // room for all
        let f = fit_line(&room(1100.0));
        assert!(f.facts && f.head_cut.is_none());
        assert_eq!((f.problems.len(), f.buses.len(), f.hidden), (2, 3, 0));
        // less: the buses from the last, the problems kept
        let f = fit_line(&room(830.0));
        assert!(f.facts);
        assert_eq!(
            (f.problems.clone(), f.buses.clone(), f.hidden),
            (vec![0, 1], vec![0], 2)
        );
        // the facts stay while the headline and the actions fit with them; the chips go first
        let f = fit_line(&room(540.0));
        assert!(f.facts);
        assert_eq!((f.problems.len(), f.buses.len(), f.hidden), (0, 0, 5));
        // no room for the facts: they go, and what they took is the chips'
        let f = fit_line(&room(520.0));
        assert!(!f.facts && f.head_cut.is_none());
        assert_eq!((f.problems.clone(), f.buses.len(), f.hidden), (vec![0], 0, 4));
        // the headline is cut only when it cannot stand with the actions, never under a least
        let f = fit_line(&room(300.0));
        assert_eq!(f.head_cut, Some(150.0));
        assert_eq!(fit_line(&room(100.0)).head_cut, Some(HEAD_MIN));
        // a chip too wide is passed over, a narrower one after it still shown
        assert_eq!(fit_chips(100.0, &[120.0, 60.0], &[50.0]), (vec![1], vec![], 2));
        // no recording: no facts whatever the room
        let mut r = room(2000.0);
        r.facts = 0.0;
        assert!(!fit_line(&r).facts);
    }
}
