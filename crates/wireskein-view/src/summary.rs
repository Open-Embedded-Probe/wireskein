//! The summary of a recording's results (`wireskein-summary/1`, docs/ai-guide.md §2.1): what the recording is, the
//! buses found, how well they read, and the verdict, on one page. The desktop app's and the web's "Summary" panel
//! draw it (`Summary::rows`), the automation API gives it (`GET /api/summary`), and the command line and MCP give
//! the same document (one model, serde JSON).
//!
//! Its size does not grow with the recording's length: a bus is a line whatever it carried, a line's noise or stop
//! one entry, the failures and losses listed up to a cap with the rest counted.
//!
//! - `recording`: its length, rate, parts and channels, `complete` and `lost` (the losses, where and how long);
//! - `buses[]`: each claim (`claim`: its index), its protocol, roles, verdict, score, settings, items a layer,
//!   `errors` (items whose checks did not hold), `unread` (stretches no item read), `restored`;
//! - `quality`: from each claim's `reading` and `undersampled` (docs/analysis-format.md §3.1): `undersampled`
//!   (the rate a clock needs), `noisy` (a line's share of glitches or ringing over 1 %), `stopped` (a line silent
//!   while the bus went on, or oscillating);
//! - `verdict`: null when nothing judges the recording; else the counts and the results that failed: a test run's
//!   results, the measurements' limits, the protocol tables' checks, and the pass conditions (`Verdict::add`:
//!   whatever judges adds its checks there).
//!
//! A test run's own summary (its directory, the command line) has the verdict alone (`Summary::of_run`). In the app,
//! a run open with one of its captures in view has both: the run's verdict and the capture's recording and buses.

use crate::Session;
use crate::analysis::{Analysis, Claim};
use crate::document::Document;
use crate::run::{RunStatus, RunView};
use crate::text::{Lang, tr};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

/// The document's format.
pub const FORMAT: &str = "wireskein-summary/1";
/// The losses and the failed results listed at most (the rest counted).
pub const MAX_LISTED: usize = 20;
/// A line's share of glitches or ringing over this is noisy (the analysis's own threshold).
pub const NOISY: f64 = wireskein_analysis::report::NOISY;

/// The summary.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Summary {
    pub format: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recording: Option<Recording>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buses: Option<Vec<Bus>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quality: Option<Quality>,
    pub verdict: Option<Verdict>,
    /// the analysis is still running (the buses and the quality come when it ends)
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub analysing: bool,
    /// the analysis failed: why
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub analysis_error: Option<String>,
}

/// The recording.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Recording {
    /// its file's name (its title when it has none: a capture in memory)
    pub file: String,
    /// the part in view's length
    pub seconds: f64,
    pub rate_hz: u64,
    pub parts: usize,
    /// the part in view's number (when there are several)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<usize>,
    pub channels: Vec<String>,
    pub complete: bool,
    pub lost: Vec<Lost>,
    /// the losses not listed in `lost`
    #[serde(default, skip_serializing_if = "is_zero")]
    pub lost_more: usize,
}

/// Data lost while capturing (wireskein-format §3.4).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Lost {
    /// after which part (-1: before the first)
    pub after_part: i64,
    /// how long, when known
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticks: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<f64>,
    pub reason: String,
    /// the capture stopped there
    pub stopped: bool,
}

/// A bus found.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bus {
    /// its index in the analysis's claims
    pub claim: usize,
    pub protocol: String,
    /// role → channel
    pub roles: BTreeMap<String, String>,
    /// "confirmed", "likely", "ambiguous", "declared"
    pub verdict: String,
    pub score: f64,
    pub params: Value,
    /// layer → its items
    pub items: BTreeMap<String, usize>,
    /// items whose checks did not hold
    pub errors: usize,
    /// stretches of activity no item read
    pub unread: usize,
    /// items read with a lost clock restored
    pub restored: usize,
}

/// How well the buses read.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Quality {
    pub undersampled: Vec<Undersampled>,
    pub noisy: Vec<Noisy>,
    pub stopped: Vec<Stopped>,
}

/// A clock too fast for the rate.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Undersampled {
    /// the claim
    pub bus: usize,
    /// the clock's channel
    pub clock: String,
    /// the rate it was captured at
    pub rate_hz: u64,
    /// none of its clocks lost
    pub least_rate_hz: u64,
    /// read surely (about 10 samples a period)
    pub best_rate_hz: u64,
}

/// A line with glitches or ringing.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Noisy {
    pub bus: usize,
    pub line: String,
    /// the share of its changes that are glitches or ringing, 0-1
    pub share: f64,
}

/// A line silent while its bus went on, or oscillating.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Stopped {
    pub bus: usize,
    pub line: String,
    /// its last change (oscillating: where it starts), ticks of the part
    pub tick: i64,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub oscillating: bool,
}

/// What judged the recording, counted, with what failed.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Verdict {
    pub ok: usize,
    pub ng: usize,
    pub unchecked: usize,
    pub measured: usize,
    pub notices: usize,
    pub failed: Vec<Failed>,
    /// the failures not listed in `failed`
    #[serde(default, skip_serializing_if = "is_zero")]
    pub failed_more: usize,
}

/// A check that failed.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Failed {
    /// what it is of: a run's section ("test/step"), "limits", a protocol table's path, "conditions"
    pub path: String,
    pub check: String,
    pub capture: Option<String>,
    pub reason: String,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

impl Verdict {
    /// A check's result added: counted by its status, listed when it failed (up to `MAX_LISTED`). The run's results,
    /// the limits, the tables, and the pass conditions (G5) each add theirs here.
    pub fn add(&mut self, status: RunStatus, path: &str, check: &str, capture: Option<&str>, reason: &str) {
        match status {
            RunStatus::Ok => self.ok += 1,
            RunStatus::Unchecked => self.unchecked += 1,
            RunStatus::Measured => self.measured += 1,
            RunStatus::None => {}
            RunStatus::Ng => {
                self.ng += 1;
                if self.failed.len() < MAX_LISTED {
                    self.failed.push(Failed {
                        path: path.into(),
                        check: check.into(),
                        capture: capture.map(String::from),
                        reason: reason.into(),
                    });
                } else {
                    self.failed_more += 1;
                }
            }
        }
    }
    /// Passed: nothing failed.
    pub fn pass(&self) -> bool {
        self.ng == 0
    }
    /// Checks judged in all.
    pub fn total(&self) -> usize {
        self.ok + self.ng + self.unchecked
    }
}

/// Where a row of the summary leads (`Command::ShowSummaryTarget`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Target {
    /// a bus: the waveform and the first results list to its first item
    Bus { claim: usize },
    /// a loss (an index of `Recording::lost`): the part after it, or the end of the part it ended
    Loss { index: usize },
    /// a tick of the part (a line stopped there: the cursor put there)
    Tick { tick: i64 },
}

/// A summary row's part.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Section {
    Recording,
    Buses,
    Quality,
    Verdict,
}

impl Section {
    pub const ALL: [Section; 4] = [Section::Recording, Section::Buses, Section::Quality, Section::Verdict];
    pub fn text_key(self) -> &'static str {
        match self {
            Section::Recording => "summary.recording",
            Section::Buses => "panel.claims",
            Section::Quality => "summary.quality",
            Section::Verdict => "summary.verdict",
        }
    }
}

/// How a row reads at a glance.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    Ok,
    Note,
    Warn,
    Fail,
    /// nothing to say yet, or nothing set
    Dim,
}

/// A row as the panel shows it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Row {
    pub section: Section,
    pub level: Level,
    pub text: String,
    /// where a click leads
    pub go: Option<Target>,
    /// "Capture again at this rate": the rate to put in the capture's settings
    pub rate_hz: Option<u64>,
}

/// A rate as text: "10 MS/s", "115.2 kS/s".
pub fn fmt_rate(hz: f64) -> String {
    let (v, u) = if hz >= 1e9 {
        (hz / 1e9, "GS/s")
    } else if hz >= 1e6 {
        (hz / 1e6, "MS/s")
    } else if hz >= 1e3 {
        (hz / 1e3, "kS/s")
    } else {
        (hz, "S/s")
    };
    format!("{} {u}", trim(v, 3))
}

/// Seconds as text, short: "0.1 s", "2.5 ms".
pub fn fmt_secs(s: f64) -> String {
    let a = s.abs();
    let (v, u) = if a == 0.0 || a >= 1.0 {
        (s, "s")
    } else if a >= 1e-3 {
        (s * 1e3, "ms")
    } else if a >= 1e-6 {
        (s * 1e6, "µs")
    } else {
        (s * 1e9, "ns")
    };
    format!("{} {u}", trim(v, 3))
}

fn trim(v: f64, digits: usize) -> String {
    let s = format!("{v:.digits$}");
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s
    }
}

fn fill(template: &str, args: &[(&str, String)]) -> String {
    let mut s = template.to_string();
    for (k, v) in args {
        s = s.replace(&format!("{{{k}}}"), v);
    }
    s
}

/// The recording open.
pub fn recording_of(d: &Document) -> Recording {
    let lost: Vec<Lost> = d
        .losses
        .iter()
        .map(|l| Lost {
            after_part: l.after_part,
            ticks: l.ticks,
            seconds: l.ticks.map(|t| t as f64 / d.tick_hz),
            reason: l.reason.clone(),
            stopped: l.stopped,
        })
        .collect();
    let lost_more = lost.len().saturating_sub(MAX_LISTED);
    Recording {
        file: d.title.clone(),
        seconds: d.n_ticks as f64 / d.tick_hz,
        rate_hz: d.tick_hz.round() as u64,
        parts: d.parts.len(),
        part: (d.parts.len() > 1).then(|| d.part_number()),
        channels: d.lines.iter().map(|l| l.name.clone()).collect(),
        complete: !d.failed(),
        lost: lost.into_iter().take(MAX_LISTED).collect(),
        lost_more,
    }
}

/// A claim as a bus of the summary.
pub fn bus_of(i: usize, c: &Claim) -> Bus {
    let k = c.confidence();
    Bus {
        claim: i,
        protocol: c.protocol.clone(),
        roles: c.roles.iter().cloned().collect(),
        verdict: c.verdict.name().to_string(),
        score: (c.score * 1e4).round() / 1e4,
        params: c.params.clone(),
        items: c.layers.iter().map(|l| (l.name.clone(), l.len())).collect(),
        errors: k.errors,
        unread: k.unread,
        restored: k.restored,
    }
}

fn line_of_role(c: &Claim, role: &str) -> Option<String> {
    c.roles.iter().find(|(r, _)| r == role).map(|(_, l)| l.clone())
}

/// How well the claims read: each one's `undersampled` and `reading`.
pub fn quality_of(a: &Analysis) -> Quality {
    let mut q = Quality::default();
    for (i, c) in a.claims.iter().enumerate() {
        let u = &c.undersampled;
        if u.is_object() {
            let hz = |k: &str| u[k].as_f64().unwrap_or(0.0).round() as u64;
            q.undersampled.push(Undersampled {
                bus: i,
                clock: u["clock"]
                    .as_str()
                    .map(String::from)
                    .or_else(|| line_of_role(c, "clk"))
                    .unwrap_or_default(),
                rate_hz: hz("rate_hz"),
                least_rate_hz: hz("least_rate_hz"),
                best_rate_hz: hz("best_rate_hz"),
            });
        }
        let r = &c.reading;
        let mut noisy: Vec<(String, f64)> = vec![];
        if let Some(g) = r["glitch_share"].as_f64().filter(|g| *g > NOISY)
            && let Some(clk) = line_of_role(c, "clk")
        {
            noisy.push((clk, g));
        }
        if let Some(m) = r["ringing_share"].as_object() {
            for (line, v) in m {
                if let Some(x) = v.as_f64().filter(|x| *x > NOISY) {
                    noisy.push((line.clone(), x));
                }
            }
        }
        for (line, share) in noisy {
            q.noisy.push(Noisy { bus: i, line, share });
        }
        // a line once: its stop, or the first stretch it oscillated in
        let mut seen: Vec<String> = vec![];
        for (key, tick_key, osc) in [("stopped", "tick", false), ("oscillating", "s", true)] {
            for x in r[key].as_array().map(|a| &a[..]).unwrap_or(&[]) {
                let Some(line) = x["line"].as_str() else { continue };
                if seen.iter().any(|l| l == line) {
                    continue;
                }
                seen.push(line.into());
                q.stopped.push(Stopped {
                    bus: i,
                    line: line.into(),
                    tick: x[tick_key].as_i64().unwrap_or(0),
                    oscillating: osc,
                });
            }
        }
    }
    q
}

/// The count of notices in verify's summary line ("..., 2 notices (...)").
fn notices_of(summary: &str) -> usize {
    summary
        .split(", ")
        .find_map(|p| {
            let (n, w) = p.split_once(' ')?;
            w.starts_with("notice").then(|| n.parse().ok()).flatten()
        })
        .unwrap_or(0)
}

/// A test run's results as a verdict (None while it is being verified, or when it failed to be).
pub fn run_verdict(r: &RunView) -> Option<Verdict> {
    if !r.verified || r.error.is_some() {
        return None;
    }
    let mut v = Verdict {
        notices: notices_of(&r.summary),
        ..Default::default()
    };
    for x in &r.results {
        v.add(x.status, &x.path, &x.check, x.capture.as_deref(), &x.reason);
    }
    Some(v)
}

/// What judges the session's recording: the run open, the measurements' limits, the protocol tables. None when
/// nothing does.
pub fn verdict_of(s: &Session, lang: Lang) -> Option<Verdict> {
    let mut v = s.run.as_ref().and_then(run_verdict);
    let mut judged = v.is_some();
    let mut v2 = v.take().unwrap_or_default();
    if let Some(t) = s.measures.table.as_ref().filter(|t| !t.checks.is_empty()) {
        judged = true;
        for c in &t.checks {
            let check = format!("{} {}", c.line, c.quantity.key());
            let reason = fill(
                tr("summary.limit_reason", lang),
                &[("failed", c.failed.to_string()), ("checked", c.checked.to_string())],
            );
            let st = if c.pass() { RunStatus::Ok } else { RunStatus::Ng };
            v2.add(st, "limits", &check, None, &reason);
        }
    }
    if let Some(a) = s.analysis() {
        for t in &a.tables {
            if t.error.is_some() {
                judged = true;
                v2.add(
                    RunStatus::Unchecked,
                    &t.path,
                    "",
                    None,
                    t.error.as_deref().unwrap_or(""),
                );
                continue;
            }
            for on in t.on.iter().filter(|o| o.passed + o.failed > 0) {
                judged = true;
                let reason = fill(
                    tr("summary.table_reason", lang),
                    &[
                        ("failed", on.failed.to_string()),
                        ("n", (on.passed + on.failed).to_string()),
                    ],
                );
                let st = if on.failed == 0 { RunStatus::Ok } else { RunStatus::Ng };
                v2.add(st, &t.path, &on.bus, None, &reason);
            }
        }
    }
    judged.then_some(v2)
}

impl Summary {
    /// The summary of what a session has open: its recording, its analysis, what judges it.
    pub fn of_session(s: &Session) -> Summary {
        let lang = s.lang;
        let a = s.analysis();
        let analysing = s.analysing();
        let analysed = a.filter(|a| a.error.is_none());
        Summary {
            format: FORMAT.into(),
            recording: s.doc.as_ref().map(recording_of),
            buses: analysed.map(|a| a.claims.iter().enumerate().map(|(i, c)| bus_of(i, c)).collect()),
            quality: analysed.map(quality_of),
            verdict: verdict_of(s, lang),
            analysing,
            analysis_error: a.and_then(|a| a.error.clone()),
        }
    }

    /// A test run's summary: its verdict alone.
    pub fn of_run(r: &RunView) -> Summary {
        Summary {
            format: FORMAT.into(),
            recording: None,
            buses: None,
            quality: None,
            verdict: run_verdict(r),
            analysing: !r.verified,
            analysis_error: r.error.clone(),
        }
    }

    /// As JSON.
    pub fn to_json(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }

    fn bus_name(&self, claim: usize) -> String {
        let Some(b) = self.buses.as_ref().and_then(|bs| bs.iter().find(|b| b.claim == claim)) else {
            return format!("#{claim}");
        };
        let roles: Vec<String> = b.roles.iter().map(|(r, l)| format!("{r}={l}")).collect();
        format!("{} ({})", b.protocol, roles.join(" "))
    }

    /// The rows the panel shows, section by section, in `lang`.
    pub fn rows(&self, lang: Lang) -> Vec<Row> {
        let t = |k: &'static str| tr(k, lang);
        let row = |section, level, text: String, go: Option<Target>| Row {
            section,
            level,
            text,
            go,
            rate_hz: None,
        };
        let mut out = vec![];
        use Section as S;
        // the recording
        let Some(r) = &self.recording else {
            if self.verdict.is_none() {
                out.push(row(S::Recording, Level::Dim, t("summary.no_recording").into(), None));
            }
            self.verdict_rows(lang, &mut out);
            return out;
        };
        let mut head = fill(
            t("summary.length"),
            &[
                ("len", fmt_secs(r.seconds)),
                ("rate", fmt_rate(r.rate_hz as f64)),
                ("n", r.channels.len().to_string()),
            ],
        );
        if r.parts > 1 {
            head += &fill(t("summary.parts"), &[("n", r.parts.to_string())]);
        }
        out.push(row(S::Recording, Level::Ok, format!("{}: {head}", r.file), None));
        if r.complete {
            out.push(row(S::Recording, Level::Ok, t("summary.complete").into(), None));
        } else if r.lost.is_empty() {
            out.push(row(S::Recording, Level::Fail, t("summary.incomplete").into(), None));
        }
        for (i, l) in r.lost.iter().enumerate() {
            let len = l.seconds.map(fmt_secs).unwrap_or_else(|| "?".into());
            let mut text = fill(
                t("summary.lost"),
                &[
                    ("part", l.after_part.to_string()),
                    ("len", len),
                    ("reason", l.reason.clone()),
                ],
            );
            if l.stopped {
                text += t("summary.lost_stopped");
            }
            out.push(row(S::Recording, Level::Fail, text, Some(Target::Loss { index: i })));
        }
        if r.lost_more > 0 {
            let text = fill(t("summary.lost_more"), &[("n", r.lost_more.to_string())]);
            out.push(row(S::Recording, Level::Fail, text, None));
        }
        // the buses
        match &self.buses {
            None if self.analysing => out.push(row(S::Buses, Level::Dim, t("summary.analysing").into(), None)),
            None => {
                let text = match &self.analysis_error {
                    Some(e) => fill(t("summary.analysis_error"), &[("e", e.clone())]),
                    None => t("summary.not_analysed").into(),
                };
                let level = if self.analysis_error.is_some() {
                    Level::Fail
                } else {
                    Level::Dim
                };
                out.push(row(S::Buses, level, text, None));
            }
            Some(bs) if bs.is_empty() => out.push(row(S::Buses, Level::Warn, t("summary.no_buses").into(), None)),
            Some(bs) => {
                for b in bs {
                    let verdict = match b.verdict.as_str() {
                        "confirmed" => t("verdict.confirmed"),
                        "likely" => t("verdict.likely"),
                        "ambiguous" => t("verdict.ambiguous"),
                        "declared" => t("verdict.declared"),
                        x => x,
                    };
                    let mut parts: Vec<String> = b.items.iter().map(|(l, n)| format!("{l} {n}")).collect();
                    parts.push(fill(t("summary.errors"), &[("n", b.errors.to_string())]));
                    if b.unread > 0 {
                        parts.push(fill(t("summary.unread"), &[("n", b.unread.to_string())]));
                    }
                    if b.restored > 0 {
                        parts.push(fill(t("summary.restored"), &[("n", b.restored.to_string())]));
                    }
                    let level = if b.errors > 0 {
                        Level::Fail
                    } else {
                        match b.verdict.as_str() {
                            "confirmed" | "declared" if b.unread == 0 => Level::Ok,
                            "confirmed" | "declared" | "likely" => Level::Note,
                            _ => Level::Warn,
                        }
                    };
                    let text = format!("{} · {verdict} · {}", self.bus_name(b.claim), parts.join(" · "));
                    out.push(row(S::Buses, level, text, Some(Target::Bus { claim: b.claim })));
                }
            }
        }
        // the reading's quality
        match &self.quality {
            None => {
                let k: &'static str = if self.analysing {
                    "summary.analysing"
                } else {
                    "summary.quality_none"
                };
                out.push(row(S::Quality, Level::Dim, t(k).into(), None));
            }
            Some(q) => {
                for u in &q.undersampled {
                    let text = fill(
                        t("summary.undersampled"),
                        &[
                            ("bus", self.bus_name(u.bus)),
                            ("clock", u.clock.clone()),
                            ("rate", fmt_rate(u.rate_hz as f64)),
                            ("least", fmt_rate(u.least_rate_hz as f64)),
                            ("best", fmt_rate(u.best_rate_hz as f64)),
                        ],
                    );
                    out.push(Row {
                        rate_hz: Some(u.best_rate_hz),
                        ..row(S::Quality, Level::Warn, text, Some(Target::Bus { claim: u.bus }))
                    });
                }
                for n in &q.noisy {
                    let text = fill(
                        t("summary.noisy"),
                        &[
                            ("bus", self.bus_name(n.bus)),
                            ("line", n.line.clone()),
                            ("share", format!("{} %", trim(n.share * 100.0, 1))),
                        ],
                    );
                    out.push(row(S::Quality, Level::Warn, text, Some(Target::Bus { claim: n.bus })));
                }
                for x in &q.stopped {
                    let k: &'static str = if x.oscillating {
                        "summary.oscillating"
                    } else {
                        "summary.stopped"
                    };
                    let text = fill(
                        t(k),
                        &[
                            ("bus", self.bus_name(x.bus)),
                            ("line", x.line.clone()),
                            ("time", fmt_secs(x.tick as f64 / r.rate_hz.max(1) as f64)),
                        ],
                    );
                    out.push(row(S::Quality, Level::Warn, text, Some(Target::Tick { tick: x.tick })));
                }
                if q.undersampled.is_empty() && q.noisy.is_empty() && q.stopped.is_empty() {
                    out.push(row(S::Quality, Level::Ok, t("summary.quality_ok").into(), None));
                }
            }
        }
        self.verdict_rows(lang, &mut out);
        out
    }

    fn verdict_rows(&self, lang: Lang, out: &mut Vec<Row>) {
        let t = |k: &'static str| tr(k, lang);
        let row = |level, text: String| Row {
            section: Section::Verdict,
            level,
            text,
            go: None,
            rate_hz: None,
        };
        let Some(v) = &self.verdict else {
            out.push(row(Level::Dim, t("summary.no_verdict").into()));
            return;
        };
        if v.pass() {
            out.push(row(Level::Ok, fill(t("summary.pass"), &[("ok", v.ok.to_string())])));
        } else {
            out.push(row(
                Level::Fail,
                fill(
                    t("summary.fail"),
                    &[("ng", v.ng.to_string()), ("n", v.total().to_string())],
                ),
            ));
        }
        if v.unchecked > 0 {
            out.push(row(
                Level::Warn,
                fill(t("summary.unchecked"), &[("n", v.unchecked.to_string())]),
            ));
        }
        for f in &v.failed {
            let mut text = f.path.clone();
            if !f.check.is_empty() {
                text += &format!(" · {}", f.check);
            }
            if let Some(c) = &f.capture {
                text += &format!(" · {c}");
            }
            if !f.reason.is_empty() {
                text += &format!(": {}", f.reason);
            }
            out.push(row(Level::Fail, text));
        }
        if v.failed_more > 0 {
            out.push(row(
                Level::Fail,
                fill(t("summary.failed_more"), &[("n", v.failed_more.to_string())]),
            ));
        }
    }
}

/// What tells a recording opened anew from the same one seen again (another part, read again, saved under a name):
/// its opening's number and its title; None for none open or a capture's recording while it grows.
pub fn opened_key(s: &Session) -> Option<(u64, String)> {
    let d = s.doc.as_ref()?;
    if matches!(d.source, crate::document::Source::Live { .. }) {
        return None;
    }
    Some((d.generation, d.title.clone()))
}

/// Whether the summary comes to the front: a recording was opened or captured since `before` (`opened_key`), not
/// another part of it, nor it read again or saved.
pub fn opened_anew(before: &Option<(u64, String)>, now: &Option<(u64, String)>) -> bool {
    match (before, now) {
        (_, None) => false,
        (None, Some(_)) => true,
        (Some((g0, t0)), Some((g1, t1))) => g0 != g1 && t0 != t1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_times_and_notices_as_text() {
        assert_eq!(fmt_rate(10e6), "10 MS/s");
        assert_eq!(fmt_rate(115_200.0), "115.2 kS/s");
        assert_eq!(fmt_secs(0.1), "100 ms");
        assert_eq!(fmt_secs(2.0), "2 s");
        assert_eq!(
            notices_of("3 ok, 1 ng, 0 unchecked, 0 measured, 2 notices (4 segments, 1 captures)"),
            2
        );
        assert_eq!(
            notices_of("3 ok, 1 ng, 0 unchecked, 0 measured (4 segments, 1 captures)"),
            0
        );
    }

    #[test]
    fn a_verdict_counts_and_lists_up_to_the_cap() {
        let mut v = Verdict::default();
        v.add(RunStatus::Ok, "a", "x", None, "");
        for i in 0..MAX_LISTED + 3 {
            v.add(RunStatus::Ng, "b", &i.to_string(), Some("c.wireskein"), "why");
        }
        assert_eq!(
            (v.ok, v.ng, v.failed.len(), v.failed_more),
            (1, MAX_LISTED + 3, MAX_LISTED, 3)
        );
        assert!(!v.pass());
    }

    #[test]
    fn opened_anew_not_another_part_nor_a_save() {
        let a = Some((1, "a.wireskein".to_string()));
        assert!(opened_anew(&None, &a));
        assert!(!opened_anew(&a, &a));
        assert!(
            !opened_anew(&a, &Some((2, "a.wireskein".into()))),
            "another part, read again"
        );
        assert!(!opened_anew(&a, &Some((1, "b.wireskein".into()))), "saved under a name");
        assert!(opened_anew(&a, &Some((3, "b.wireskein".into()))));
        assert!(!opened_anew(&a, &None));
    }
}
