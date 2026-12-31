//! The summary of a recording's results (`wireskein-summary/1`, docs/ai-guide.md §2.1): what the recording is, the
//! buses found, how well they read, and the verdict, on one page. The desktop app's and the web's "Summary" panel
//! draw it (`Summary::rows`), the automation API gives it (`GET /api/summary`), and the command line and MCP give
//! the same document (one model, serde JSON).
//!
//! Its size does not grow with the recording's length: a bus is a line whatever it carried, a line's noise or stop
//! one entry, the failures and losses listed up to a cap with the rest counted.
//!
//! - `recording`: its length, rate, parts and channels, `complete` and `lost` (the losses, where and how long);
//! - `buses[]`: each claim (`claim`: its index), its protocol, roles, verdict, score, settings, its result's items a
//!   layer (as final mode gives it: the app, the CLI and MCP alike), `errors` (items whose checks did not hold),
//!   `unread` (stretches no item read), `restored`, `off_usual` (a UART's rate near a usual one but off it),
//!   `no_answer` (who did not answer, where somebody did not), `findings` (what is worth a look, by kind);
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
use crate::analysis::{Analysis, Claim, Unanswered};
use crate::document::Document;
use crate::plan::{counted, fill};
use crate::run::{RunStatus, RunView};
use crate::text::{Lang, tr};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;
use wireskein_analysis::order::OTHER_LINES;
use wireskein_io::pyfmt::g;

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
    /// what each line in no bus does (docs/analysis-format.md §4.3)
    #[serde(default, skip_serializing_if = "Vec::is_empty", serialize_with = "does_in_order")]
    pub other_lines: Vec<Value>,
    /// of a long recording: they were looked at in so many seconds from its start alone
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub other_lines_s: Option<f64>,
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

/// What each line does, an entry's members in the document's order (as Python's).
fn does_in_order<S: serde::Serializer>(does: &[Value], s: S) -> Result<S::Ok, S::Error> {
    struct Does<'a>(&'a Value);
    impl Serialize for Does<'_> {
        fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
            s.collect_map(OTHER_LINES.iter().filter_map(|k| Some((k, self.0.get(k)?))))
        }
    }
    s.collect_seq(does.iter().map(Does))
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
    /// a stream ended by itself: before the "disk" or the "memory" ran out (`wireskein_capture::room`)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_by: Option<String>,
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
    /// "confirmed", "likely", "ambiguous", "named", "declared"
    pub verdict: String,
    pub score: f64,
    pub params: Value,
    /// layer of its result (final mode's: `analysis::Claim::items`) → its items
    pub items: BTreeMap<String, usize>,
    /// items whose checks did not hold
    pub errors: usize,
    /// stretches of activity no item read
    pub unread: usize,
    /// items read with a lost clock restored
    pub restored: usize,
    /// the parts on it that are known by what they said (absent: none)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub devices: Vec<Device>,
    /// the last of each value read on it: `name`, `value`, `unit`, and the part it is of (absent: none)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub measured: Vec<Value>,
    /// a UART's rate near a usual one but off it (absent: a usual rate, or one of its own)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub off_usual: Option<OffUsual>,
    /// what nobody answered (absent: nobody missing)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub no_answer: Option<NoAnswer>,
    /// what the analysis found worth a look on it, by kind (absent: nothing)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub findings: Vec<Found>,
}

/// A part on a bus, and its address where it has one.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Device {
    pub device: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub address: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub behind: Option<crate::analysis::Behind>,
}

fn devices_of(parts: &[crate::analysis::Part]) -> Vec<Device> {
    let known = parts.iter().filter(|p| p.known);
    known
        .map(|p| Device {
            device: p.names.join(", "),
            address: p.addr,
            behind: p.behind,
        })
        .collect()
}

/// The values said of a bus in its line at most.
const MEASURED: usize = 6;

impl Bus {
    /// "temperature 25.9 °C, humidity 48 %": the last of each value, each part's (or thermometer's) name before its own
    /// where there are several.
    pub fn measured_text(&self) -> Option<String> {
        let of = |v: &Value| match (v["device"].as_str(), v["address"].as_i64(), v["rom"].as_str()) {
            (Some(d), a, _) => wireskein_analysis::part_text(d, a, v["behind"]["channel"].as_i64()),
            (_, _, rom) => rom.unwrap_or("").to_string(),
        };
        let several = self.measured.iter().any(|v| of(v) != of(&self.measured[0]));
        let mut said: Vec<String> = vec![];
        for (i, v) in self.measured.iter().take(MEASURED).enumerate() {
            let mut words = vec![];
            if several && (i == 0 || of(v) != of(&self.measured[i - 1])) {
                words.push(format!("{}:", of(v)));
            }
            words.extend(v["channel"].as_i64().map(|c| format!("channel {c}")));
            words.push(v["name"].as_str().unwrap_or("").to_string());
            words.push(match &v["value"] {
                Value::Number(n) => n.as_f64().map_or_else(|| n.to_string(), |x| x.to_string()),
                x => x.as_str().unwrap_or("").to_string(),
            });
            // (an angle's sign stands at its number)
            match (v["unit"].as_str().unwrap_or(""), words.last_mut()) {
                ("\u{b0}", Some(x)) => x.push('\u{b0}'),
                (unit, _) => words.push(unit.to_string()),
            }
            words.retain(|w| !w.is_empty());
            said.push(words.join(" "));
        }
        if self.measured.len() > MEASURED {
            said.push("...".into());
        }
        (!said.is_empty()).then(|| said.join(", "))
    }

    /// "BME280 0x76, SHT30 0x44": its parts, but the one its settings name already (a TM1637).
    pub fn devices_text(&self) -> Option<String> {
        let own = self.params["device"].as_str();
        let of = self.devices.iter().filter(|d| Some(d.device.as_str()) != own);
        let all: Vec<String> = of
            .map(|d| wireskein_analysis::part_text(&d.device, d.address, d.behind.map(|b| b.channel)))
            .collect();
        (!all.is_empty()).then(|| all.join(", "))
    }
}

/// A kind of thing found worth a look on a bus (docs/analysis-format.md §4.2).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Found {
    pub kind: String,
    /// "note", "warn", "error": the worst of them
    pub level: String,
    pub count: usize,
    /// where the first is, in seconds from the start, and on which lines
    pub first: f64,
    pub lines: Vec<String>,
}

/// What was found on claim `i`, an entry for each kind in the order of their first; of a recording of `rate` ticks a
/// second.
fn found_on(findings: &[crate::findings::Finding], i: usize, rate: f64) -> Vec<Found> {
    let mut out: Vec<(crate::ann::Status, Found)> = vec![];
    for f in findings.iter().filter(|f| f.claim == Some(i)) {
        let at = out.iter().position(|(_, x)| x.kind == f.kind).unwrap_or_else(|| {
            out.push((
                f.level,
                Found {
                    kind: f.kind.clone(),
                    level: String::new(),
                    count: 0,
                    first: f.s as f64 / rate,
                    lines: f.lines.clone(),
                },
            ));
            out.len() - 1
        });
        out[at].0 = out[at].0.max(f.level);
        out[at].1.count += 1;
    }
    out.into_iter()
        .map(|(level, f)| Found {
            level: match level {
                crate::ann::Status::Error => "error",
                crate::ann::Status::Warn => "warn",
                _ => "note",
            }
            .into(),
            ..f
        })
        .collect()
}

/// The usual rate a UART's is off, and by how much (`lane_info::off_usual`), as the document has it:
/// `{"baud": 115200, "percent": -6.0}`.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct OffUsual {
    pub baud: u32,
    /// negative: slower than the usual one
    pub percent: f64,
}

impl OffUsual {
    fn of(protocol: &str, params: &Value, tick_hz: f64) -> Option<OffUsual> {
        let (baud, off) = crate::lane_info::off_usual_of(protocol, params, tick_hz)?;
        Some(OffUsual {
            baud,
            percent: (off * 10.0).round() / 10.0,
        })
    }
    /// "6.0 % slower than 115200"
    pub fn text(&self, lang: Lang) -> String {
        crate::lane_info::off_words(self.baud, self.percent, lang)
    }
}

/// What nobody answered on a bus (`analysis::Unanswered`), as the document has it: `{"addr": [72]}`, `{"frames": 21}`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct NoAnswer {
    /// the I2C addresses that never answered
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub addr: Vec<i64>,
    /// a chip with no address (a TM1637) that never answered
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    /// a CAN's frames, none of them acknowledged
    #[serde(default, skip_serializing_if = "is_zero")]
    pub frames: usize,
}

impl From<&Unanswered> for NoAnswer {
    fn from(u: &Unanswered) -> NoAnswer {
        let mut n = NoAnswer {
            addr: vec![],
            device: None,
            frames: 0,
        };
        match u {
            Unanswered::Addresses(a) => n.addr = a.clone(),
            Unanswered::Device(d) => n.device = Some(d.clone()),
            Unanswered::Frames(k) => n.frames = *k,
        }
        n
    }
}

impl NoAnswer {
    /// As the bus's chip says it (`Unanswered::text`).
    pub fn text(&self, lang: Lang) -> String {
        if let Some(d) = &self.device {
            Unanswered::Device(d.clone()).text(lang)
        } else if self.addr.is_empty() {
            Unanswered::Frames(self.frames).text(lang)
        } else {
            Unanswered::Addresses(self.addr.clone()).text(lang)
        }
    }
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
    /// what was found worth a look on a bus (`findings`): its list, and the waveform to the first
    Findings { claim: usize },
    /// a loss (an index of `Recording::lost`): the part after it, or the end of the part it ended
    Loss { index: usize },
    /// a tick of the part (a line stopped there: the cursor put there)
    Tick { tick: i64 },
    /// a section of the test run open, by its path and the capture it is on (that capture opened, the section shown)
    Section { path: String, capture: Option<String> },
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

pub use wireskein_capture::fmt_rate;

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

/// What a layer's items are called, where its name does not say.
fn items_called(layer: &str) -> &str {
    match layer {
        "nmea" => "sentences",
        "modbus_rtu" | "midi" | "modules" => "messages",
        "rc" => "frames",
        _ => layer,
    }
}

fn trim(v: f64, digits: usize) -> String {
    let s = format!("{v:.digits$}");
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s
    }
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
        ended_by: d.meta.get("ended_by").and_then(|v| v.as_str()).map(String::from),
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

/// A claim as a bus of the summary, of a recording of `rate` ticks a second.
pub fn bus_of(i: usize, c: &Claim, rate: f64) -> Bus {
    let k = c.confidence();
    Bus {
        claim: i,
        protocol: c.protocol.clone(),
        roles: c.roles.iter().cloned().collect(),
        verdict: c.verdict.name().to_string(),
        score: (c.score * 1e4).round() / 1e4,
        params: c.params.clone(),
        items: c.items.clone(),
        errors: k.errors,
        unread: k.unread,
        restored: k.restored,
        devices: devices_of(&c.parts),
        measured: c.measured.clone(),
        off_usual: OffUsual::of(&c.protocol, &c.params, rate),
        no_answer: c.unanswered.as_ref().map(NoAnswer::from),
        findings: vec![],
    }
}

/// The claims of the session's analysis as the buses of its summary.
fn buses_of(a: &Analysis, s: &Session) -> Vec<Bus> {
    let rate = s.doc.as_ref().map_or(0.0, |d| d.tick_hz);
    a.claims
        .iter()
        .enumerate()
        .map(|(i, c)| Bus {
            findings: found_on(&a.findings, i, rate),
            ..bus_of(i, c, rate)
        })
        .collect()
}

fn line_of_role(roles: &[(String, String)], role: &str) -> Option<String> {
    roles.iter().find(|(r, _)| r == role).map(|(_, l)| l.clone())
}

/// What each line in no bus of a session's recording does, by the names shown, its voltages with no digital line of
/// their own too (a recording of voltages alone, none of them a digital signal, is not analysed).
fn other_lines_of(s: &Session) -> Vec<Value> {
    let (Some(d), a) = (&s.doc, s.analysis()) else {
        return vec![];
    };
    if a.is_some_and(|a| a.error.is_some()) || (a.is_none() && !d.lines.is_empty()) {
        return vec![];
    }
    let mut out = a.map(|a| a.other_lines.clone()).unwrap_or_default();
    for x in &mut out {
        for k in ["line", "with"] {
            if let Some(l) = x[k].as_str() {
                x[k] = s.layout.shown_name(l).to_string().into();
            }
        }
    }
    for v in &d.analog {
        if s.layout.derived.iter().any(|x| x.from == v.name) || v.min.partial_cmp(&v.max).is_none_or(|o| o.is_gt()) {
            continue;
        }
        out.push(wireskein_analysis::other_lines::voltage(
            &v.name,
            &v.unit,
            v.lo() as f64,
            v.hi() as f64,
        ));
    }
    out
}

/// A wave that changes is a buzzer's or a motor's up to here.
const AUDIBLE_HZ: f64 = 20e3;

/// What a line does (an entry of `other_lines`), in words, `line` its name (or those that do the same).
pub fn does_text(d: &Value, line: &str, lang: Lang) -> String {
    let f = |k: &str| d[k].as_f64().unwrap_or(0.0);
    let k = match d["does"].as_str().unwrap_or("") {
        "still" if d["volts"].is_number() => "does.volts",
        "still" if f("level") > 0.0 => "does.high",
        "still" => "does.low",
        "clock" if d["duty_range"].is_array() => "does.pwm",
        "clock" if d["rpm"].is_number() => "does.clock_rpm",
        "clock" if d["pulses"].is_number() => "does.clock_few",
        "clock" => "does.clock",
        "servo" if d["high_s"][0] == d["high_s"][1] => "does.servo",
        "servo" => "does.servo_moves",
        "pulses" if d["low_s"].is_array() => "does.low_pulses",
        "pulses" => "does.pulses",
        "bursts" if wireskein_analysis::other_lines::as_a_remote(d) => "does.bursts_remote",
        "bursts" => "does.bursts",
        "i2s_clocks" => "does.i2s_clocks",
        "same" => match wireskein_analysis::other_lines::late(d) {
            Some((_, true)) => "does.same_after",
            Some(_) => "does.same_before",
            None => "does.same",
        },
        "encoder" if d["bounce_s"].is_number() => "does.encoder_bounces",
        "latch" if d["when"] == "before" => "does.latch_before",
        "dimmer" if d["part"] == "zero" => "does.dimmer_zero",
        "dimmer" => "does.dimmer",
        "latch" => "does.latch_after",
        "enable" if d["early"].is_number() => "does.enable_early",
        "enable" => "does.enable",
        "flow" => "does.flow",
        "asked" if d["to"] == "dht" => "does.asked_dht",
        "asked" => "does.asked_onewire",
        "encoder" if wireskein_analysis::other_lines::steps(d).2 == 0 => "does.encoder_one_way",
        "encoder" => "does.encoder",
        "phases" if d["mode"] == "wave" => "does.phases_wave",
        "phases" if d["mode"] == "half" => "does.phases_half",
        "phases" => "does.phases",
        "ultrasonic" if d["part"] == "trigger" => "does.trigger",
        "ultrasonic" if !d["last_cm"].is_number() => "does.echo_none",
        "ultrasonic" => "does.echo",
        "contact" => "does.contact",
        "digits" if d["part"] == "segment" && d["digits"].is_null() => "does.segments_read",
        "digits" if d["part"] == "segment" => "does.segments",
        "digits" if d["shows"].is_array() => "does.digits_read",
        "digits" => "does.digits",
        "bridge" if d["on"] == 0 => "does.bridge_low",
        "bridge" if d["both_on"].as_u64() > Some(0) => "does.bridge_both",
        "bridge" => "does.bridge",
        "halls" => "does.halls",
        "steps" if d["part"] == "dir" => "does.steps_dir",
        "steps" => "does.steps",
        "counter" => "does.counter",
        "keys" if d["part"] == "row" => "does.key_rows",
        "keys" => "does.key_column",
        "tones" if d["notes"].is_array() => "does.notes",
        "tones" if d["freq_hz"][1].as_f64() > Some(AUDIBLE_HZ) => "does.tones_fast",
        "tones" => "does.tones",
        "pdm" if d["part"] == "clock" => "does.pdm_clock",
        "pdm" if d["channels"] == 2 => "does.pdm_two",
        "pdm" => "does.pdm",
        "ppm" => "does.ppm",
        "radio_clock" if d["time"].is_string() => "does.radio_clock",
        "radio_clock" if d["seconds"].as_u64().unwrap_or(0) < wireskein_analysis::other_lines::RADIO_S => {
            "does.radio_clock_short"
        }
        "radio_clock" => "does.radio_clock_unread",
        "fast" => "does.fast",
        "voltage" if wireskein_analysis::other_lines::too_small(d) => "does.small_voltage",
        "voltage" => "does.voltage",
        _ if d["as_uart"].is_object() => "does.as_uart",
        _ if d["pulses"].is_u64() && d["low_s"].is_array() => "does.low_pulses_moves",
        _ if d["pulses"].is_u64() => "does.pulses_moves",
        _ if d["changes"] == 1 => "does.once",
        _ if d["high_s"].is_array() || d["low_s"].is_array() => "does.moves_held",
        _ => "does.moves",
    };
    let list = |k: &str, by: f64| wireskein_analysis::other_lines::list(&d[k], by);
    let ends = [list("duty_range", 1e2), list("high_s", 1e3)].concat();
    let ms = list("channels_s", 1e3);
    let steps = wireskein_analysis::other_lines::steps(d);
    let (lowest, highest) = wireskein_analysis::other_lines::lowest_highest(d);
    // (another unit's values as small as they are: 4.12e-06 A)
    let value = |v: f64| match d["unit"].as_str() {
        None | Some("V") => trim(v, 2),
        _ => wireskein_io::pyfmt::g(v, 4),
    };
    fill(
        tr(k, lang),
        &[
            ("line", line.into()),
            ("from", ends.first().cloned().unwrap_or_default()),
            ("to", ends.last().cloned().unwrap_or_default()),
            ("channels", ms.len().to_string()),
            ("ms", ms.join(", ")),
            ("with", d["with"].as_str().unwrap_or("").into()),
            (
                "late",
                wireskein_analysis::other_lines::late(d).map_or(String::new(), |l| l.0),
            ),
            ("volts", trim(f("volts"), 2)),
            ("freq", crate::time::fmt_speed(f("freq_hz"))),
            ("duty", trim(f("duty") * 100.0, if f("duty") < 0.01 { 4 } else { 1 })),
            ("n", d["changes"].as_u64().unwrap_or(0).to_string()),
            (
                "long",
                wireskein_analysis::other_lines::long(d, if lang == Lang::Ja { "〜" } else { " to " }).1,
            ),
            ("pulses", d["pulses"].to_string()),
            (
                "apart",
                wireskein_analysis::other_lines::apart(d, if lang == Lang::Ja { "〜" } else { " to " }),
            ),
            ("count", d["count"].to_string()),
            (
                "far",
                wireskein_analysis::other_lines::distances(d, if lang == Lang::Ja { "〜" } else { " to " }),
            ),
            ("last", trim(f("last_cm"), 1)),
            ("presses", d["presses"].to_string()),
            (
                "keys",
                wireskein_analysis::other_lines::pressed(d, if lang == Lang::Ja { "〜" } else { " to " })
                    .map(|(row, n, held)| {
                        let of = [("row", row.to_string()), ("n", n.to_string()), ("held", held)];
                        fill(tr("does.key", lang), &of)
                    })
                    .collect::<Vec<_>>()
                    .join(if lang == Lang::Ja { "、" } else { ", " }),
            ),
            ("shows", wireskein_analysis::other_lines::shows(d)),
            ("mains", d["mains_hz"].to_string()),
            ("rpm", trim(f("rpm"), 0)),
            (
                "power",
                list("power", 1e2).join(if lang == Lang::Ja { "〜" } else { " to " }),
            ),
            (
                "delay",
                wireskein_analysis::other_lines::spread(&d["delay_s"], if lang == Lang::Ja { "〜" } else { " to " }),
            ),
            (
                "levels",
                wireskein_analysis::other_lines::levels(d, if lang == Lang::Ja { "〜" } else { " to " })
                    .into_iter()
                    .map(|(level, t)| {
                        fill(
                            tr("does.level", lang),
                            &[("level", if level == "high" { "High" } else { "Low" }.into()), ("t", t)],
                        )
                    })
                    .collect::<Vec<_>>()
                    .join(if lang == Lang::Ja { "、" } else { ", " }),
            ),
            ("width", wireskein_analysis::other_lines::time(f("width_s"))),
            ("way", if d["low"] == true { "Low" } else { "High" }.into()),
            (
                "dead",
                wireskein_analysis::other_lines::dead(d, if lang == Lang::Ja { "〜" } else { " to " }),
            ),
            ("both", d["both_on"].to_string()),
            ("early", d["early"].to_string()),
            (
                "phase",
                (d["phase"].as_u64()).map_or(String::new(), |k| {
                    fill(tr("does.phase", lang), &[("phase", k.to_string())])
                }),
            ),
            ("order", wireskein_analysis::other_lines::order(d)),
            (
                "turns",
                wireskein_analysis::other_lines::turns(d, if lang == Lang::Ja { "〜" } else { " to " }),
            ),
            ("ways_high", d["steps"][0].to_string()),
            ("ways_low", d["steps"][1].to_string()),
            ("fastest", crate::time::fmt_speed(f("most_hz"))),
            ("lowest", crate::time::fmt_speed(lowest)),
            ("highest", crate::time::fmt_speed(highest)),
            ("notes", wireskein_analysis::other_lines::notes(d)),
            ("loud", wireskein_analysis::other_lines::loud(d)),
            ("bounce", wireskein_analysis::other_lines::bounce(d, "").0),
            (
                "held",
                wireskein_analysis::other_lines::bounce(d, if lang == Lang::Ja { "〜" } else { " to " }).1,
            ),
            ("bit", d["bit"].to_string()),
            (
                "step",
                wireskein_analysis::other_lines::time(1.0 / f("freq_hz").max(1e-9)),
            ),
            (
                "from",
                if d["down"] == true {
                    d["top"].to_string()
                } else {
                    "0".into()
                },
            ),
            (
                "to",
                if d["down"] == true {
                    "0".into()
                } else {
                    d["top"].to_string()
                },
            ),
            ("of", wireskein_analysis::other_lines::counted(d)),
            ("bursts", d["bursts"].to_string()),
            ("bits", d["slot_bits"].to_string()),
            ("steps", steps.0.to_string()),
            ("speed", trim(f("freq_hz"), if f("freq_hz") < 100.0 { 1 } else { 0 })),
            ("most", steps.1.to_string()),
            ("least", steps.2.to_string()),
            ("baud", d["as_uart"]["baud"].to_string()),
            ("chars", wireskein_analysis::other_lines::characters(&d["as_uart"])),
            ("low", value(f("low"))),
            ("high", value(f("high"))),
            ("unit", d["unit"].as_str().unwrap_or("").into()),
            (
                "stations",
                wireskein_analysis::other_lines::stations(d, if lang == Lang::Ja { "か " } else { " or " }),
            ),
            (
                "time",
                format!(
                    "{} {}",
                    d["time"].as_str().unwrap_or(""),
                    d["zone"].as_str().unwrap_or("")
                ),
            ),
            ("at", trim(f("time_s"), 3)),
        ],
    )
}

/// What the channel `key` does, where it is in no bus and the analysis tells.
pub fn channel_does(s: &Session, key: &str) -> Option<String> {
    let d = s.analysis()?.other_lines.iter().find(|d| d["line"] == key)?;
    Some(does_text(d, "", s.lang).trim_start_matches(": ").to_string())
}

/// What stands where the results would, when no bus was read (the result's line and the panel's own line say that none
/// was): what the lines do (a radio clock's time, a servo's pulses, a PWM), a line of text each.
pub fn nothing_read(s: &Session) -> String {
    let mut rows = vec![];
    Summary::of_session(s).other_rows(s.lang, &mut rows);
    if rows.is_empty() {
        return tr("msg.no_claims", s.lang).to_string();
    }
    let said: Vec<String> = rows.into_iter().map(|r| r.text).collect();
    said.join("\n")
}

/// How well the claims read: each one's `undersampled` and `reading`.
pub fn quality_of(a: &Analysis) -> Quality {
    let mut q = Quality::default();
    for (i, c) in a.claims.iter().enumerate() {
        quality_add(&mut q, i, &c.roles, &c.reading, &c.undersampled);
    }
    q
}

/// A claim's `undersampled` and `reading` (docs/analysis-format.md §3.1) added to the quality.
fn quality_add(q: &mut Quality, i: usize, roles: &[(String, String)], r: &Value, u: &Value) {
    if u.is_object() {
        let hz = |k: &str| u[k].as_f64().unwrap_or(0.0).round() as u64;
        q.undersampled.push(Undersampled {
            bus: i,
            clock: u["clock"]
                .as_str()
                .map(String::from)
                .or_else(|| line_of_role(roles, "clk"))
                .unwrap_or_default(),
            rate_hz: hz("rate_hz"),
            least_rate_hz: hz("least_rate_hz"),
            best_rate_hz: hz("best_rate_hz"),
        });
    }
    let mut noisy: Vec<(String, f64)> = vec![];
    if let Some(g) = r["glitch_share"].as_f64().filter(|g| *g > NOISY)
        && let Some(clk) = line_of_role(roles, "clk")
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

/// A bus the pass condition "everything to measure is found" looks for: its protocol and its lines (by name).
#[derive(Clone, Debug, PartialEq)]
pub struct Expected {
    pub protocol: String,
    pub lines: Vec<String>,
}

/// The buses to measure in an analyze hints object (`view/hints.json`'s: its `buses`, each a protocol on lines).
pub fn expected_of_hints(h: &Value) -> Vec<Expected> {
    h["buses"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|b| {
            let protocol = b["protocol"].as_str()?.to_string();
            let mut lines: Vec<String> = b["pins"]
                .as_object()?
                .values()
                .filter_map(|l| l.as_str().map(String::from))
                .collect();
            lines.sort();
            Some(Expected { protocol, lines })
        })
        .collect()
}

fn found_as(b: &Bus, e: &Expected) -> bool {
    b.protocol == e.protocol
        && matches!(b.verdict.as_str(), "confirmed" | "likely")
        && e.lines.iter().all(|l| b.roles.values().any(|x| x == l))
}

/// The pass conditions (docs/app.md §3.3; the recording's `view/conditions.json`) judged into `v`,
/// path "conditions", each check its key: `all_found` (each bus to measure found, confirmed or likely, on its
/// lines: a check each; with none listed, a bus found at all), `no_errors` (no bus with an item that failed its
/// checks), `no_loss` (the recording complete). `buses` None: not analysed yet (the conditions on the buses wait).
pub fn add_conditions(
    v: &mut Verdict,
    c: crate::plan::Conditions,
    expected: &[Expected],
    buses: Option<&[Bus]>,
    complete: bool,
    lang: Lang,
) {
    let t = |k: &'static str| tr(k, lang);
    const PATH: &str = "conditions";
    if let Some(bs) = buses {
        if c.all_found {
            if expected.is_empty() {
                let any = bs.iter().any(|b| matches!(b.verdict.as_str(), "confirmed" | "likely"));
                let st = if any { RunStatus::Ok } else { RunStatus::Ng };
                v.add(st, PATH, "all_found", None, if any { "" } else { t("plan.none_found") });
            }
            for e in expected {
                let ok = bs.iter().any(|b| found_as(b, e));
                let what = format!("{} ({})", e.protocol, e.lines.join(", "));
                let reason = if ok {
                    String::new()
                } else {
                    fill(t("plan.not_found"), &[("bus", what)])
                };
                let st = if ok { RunStatus::Ok } else { RunStatus::Ng };
                v.add(st, PATH, "all_found", None, &reason);
            }
        }
        if c.no_errors {
            let bad: Vec<String> = bs
                .iter()
                .filter(|b| b.errors > 0)
                .map(|b| {
                    let roles: Vec<String> = b.roles.iter().map(|(r, l)| format!("{r}={l}")).collect();
                    format!("{} ({}) {}", b.protocol, roles.join(" "), b.errors)
                })
                .collect();
            let st = if bad.is_empty() { RunStatus::Ok } else { RunStatus::Ng };
            let reason = if bad.is_empty() {
                String::new()
            } else {
                fill(t("plan.errors"), &[("buses", bad.join(", "))])
            };
            v.add(st, PATH, "no_errors", None, &reason);
        }
    }
    if c.no_loss {
        let st = if complete { RunStatus::Ok } else { RunStatus::Ng };
        v.add(st, PATH, "no_loss", None, if complete { "" } else { t("plan.lost") });
    }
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
    // the pass conditions the capture's form gave the recording
    if let Some(c) = s.doc.as_ref().and_then(|d| d.view_conditions).filter(|c| c.any()) {
        judged = true;
        let expected = expected_of_hints(&crate::hints::analyze_hints(&s.hints, &[]));
        let buses: Option<Vec<Bus>> = s
            .analysis()
            .filter(|a| a.error.is_none() && !s.analysing())
            .map(|a| buses_of(a, s));
        let complete = s.doc.as_ref().map(recording_of).is_none_or(|r| r.complete);
        add_conditions(&mut v2, c, &expected, buses.as_deref(), complete, lang);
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
            buses: analysed.map(|a| buses_of(a, s)),
            quality: analysed.map(quality_of),
            other_lines: if analysing { vec![] } else { other_lines_of(s) },
            other_lines_s: None,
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
            other_lines: vec![],
            other_lines_s: None,
            verdict: run_verdict(r),
            analysing: !r.verified,
            analysis_error: r.error.clone(),
        }
    }

    /// Where no bus is read and none is meant: how many lines do something known (a motor's steps, a servo's pulses, a
    /// button), where every other rests. None: a line that moves is not understood.
    pub fn lines_known(&self) -> Option<usize> {
        const KNOWN: [&str; 20] = [
            "bridge",
            "bursts",
            "clock",
            "contact",
            "counter",
            "digits",
            "dimmer",
            "encoder",
            "flow",
            "halls",
            "keys",
            "latch",
            "pdm",
            "phases",
            "ppm",
            "radio_clock",
            "servo",
            "steps",
            "tones",
            "ultrasonic",
        ];
        let does = |d: &Value| d["does"].as_str().unwrap_or("").to_string();
        let moving: Vec<String> = self.other_lines.iter().map(does).filter(|d| d != "still").collect();
        let no_bus = self.buses.as_ref().is_some_and(|b| b.is_empty());
        (no_bus && !moving.is_empty() && moving.iter().all(|d| KNOWN.contains(&d.as_str()))).then_some(moving.len())
    }

    /// Whether no bus was found because no line moves.
    pub fn nothing_moves(&self) -> bool {
        let none = self.buses.as_ref().is_none_or(|b| b.is_empty());
        none && !self.other_lines.is_empty() && self.other_lines.iter().all(|d| d["does"] == "still")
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

    /// What the lines in no bus do, those that do the same on one row.
    fn other_rows(&self, lang: Lang, out: &mut Vec<Row>) {
        let told = wireskein_analysis::other_lines::alike(&self.other_lines, |d| does_text(d, "", lang));
        let most = wireskein_analysis::other_lines::MOST_SAID;
        out.extend(told.into_iter().take(most).map(|(names, d)| Row {
            section: Section::Buses,
            level: Level::Dim,
            text: does_text(d, &names.join(", "), lang),
            go: None,
            rate_hz: None,
        }));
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
        match r.ended_by.as_deref() {
            Some("disk") => out.push(row(S::Recording, Level::Warn, t("cap.ended_disk").into(), None)),
            Some("memory") => out.push(row(S::Recording, Level::Warn, t("cap.ended_memory").into(), None)),
            Some("link") => out.push(row(S::Recording, Level::Warn, t("cap.ended_link").into(), None)),
            _ => {}
        }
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
            bs if !self.other_lines.is_empty() && bs.as_ref().is_none_or(|b| b.is_empty()) => {
                let why = if self.nothing_moves() {
                    "summary.still"
                } else {
                    "summary.no_buses"
                };
                let level = if self.lines_known().is_some() {
                    Level::Dim
                } else {
                    Level::Warn
                };
                out.push(row(S::Buses, level, t(why).into(), None));
                self.other_rows(lang, &mut out);
            }
            Some(bs) if bs.is_empty() => out.push(row(S::Buses, Level::Warn, t("summary.no_buses").into(), None)),
            Some(bs) => {
                for b in bs {
                    let verdict = match b.verdict.as_str() {
                        "confirmed" => t("verdict.confirmed"),
                        "likely" => t("verdict.likely"),
                        "ambiguous" => t("verdict.ambiguous"),
                        "declared" => t("verdict.declared"),
                        "named" => t("verdict.named"),
                        x => x,
                    };
                    let mut parts: Vec<String> = b.devices_text().into_iter().collect();
                    parts.extend(b.items.iter().map(|(l, n)| format!("{l} {n}")));
                    parts.push(fill(t("summary.errors"), &[("n", b.errors.to_string())]));
                    if b.unread > 0 {
                        parts.push(fill(t("summary.unread"), &[("n", b.unread.to_string())]));
                    }
                    if b.restored > 0 {
                        parts.push(fill(t("summary.restored"), &[("n", b.restored.to_string())]));
                    }
                    parts.extend(b.measured_text().map(|m| fill(t("summary.measured"), &[("values", m)])));
                    parts.extend(b.off_usual.map(|o| o.text(lang)));
                    parts.extend(b.no_answer.as_ref().map(|n| n.text(lang)));
                    let level = if b.errors > 0 {
                        Level::Fail
                    } else {
                        match b.verdict.as_str() {
                            "confirmed" | "declared"
                                if b.unread == 0 && b.no_answer.is_none() && b.off_usual.is_none() =>
                            {
                                Level::Ok
                            }
                            "confirmed" | "declared" | "likely" => Level::Note,
                            _ => Level::Warn,
                        }
                    };
                    let text = format!("{} · {verdict} · {}", self.bus_name(b.claim), parts.join(" · "));
                    out.push(row(S::Buses, level, text, Some(Target::Bus { claim: b.claim })));
                }
                if !self.other_lines.is_empty() {
                    out.push(row(S::Buses, Level::Dim, t("summary.other_lines").into(), None));
                    self.other_rows(lang, &mut out);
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
                    } else if x.tick == 0 {
                        "summary.never_changed"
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
                if self.buses.as_ref().is_some_and(|b| b.is_empty()) {
                    out.push(row(S::Quality, Level::Dim, t("summary.quality_none").into(), None));
                } else if q.undersampled.is_empty() && q.noisy.is_empty() && q.stopped.is_empty() {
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
            // a run's result is on one of its captures: a click goes to its section
            let go = f.capture.as_ref().map(|c| Target::Section {
                path: f.path.clone(),
                capture: Some(c.clone()),
            });
            out.push(Row {
                go,
                ..row(Level::Fail, text)
            });
        }
        if v.failed_more > 0 {
            out.push(row(
                Level::Fail,
                fill(t("summary.failed_more"), &[("n", v.failed_more.to_string())]),
            ));
        }
    }
}

// ---- the command line's and MCP's summary: from an analysis document and a test run's report, and as text

/// A recording as the command line sees it (its file's header, or the capture read): the part summarised, its
/// length, the parts in all, its channels and what was lost.
pub fn recording(
    file: &str,
    tick_hz: f64,
    part_ticks: i64,
    parts: usize,
    part: usize,
    channels: Vec<String>,
    lost: &[Value],
) -> Recording {
    let all: Vec<Lost> = lost
        .iter()
        .map(|l| {
            let ticks = l["ticks"].as_i64();
            Lost {
                after_part: l["after_part"].as_i64().unwrap_or(-1),
                ticks,
                seconds: ticks.map(|t| t as f64 / tick_hz),
                reason: l["reason"].as_str().unwrap_or("").to_string(),
                stopped: l["stopped"].as_bool().unwrap_or(false),
            }
        })
        .collect();
    let lost_more = all.len().saturating_sub(MAX_LISTED);
    Recording {
        file: file.to_string(),
        seconds: part_ticks as f64 / tick_hz,
        rate_hz: tick_hz.round() as u64,
        parts,
        part: (parts > 1).then_some(part),
        channels,
        complete: lost.is_empty(),
        ended_by: None,
        lost: all.into_iter().take(MAX_LISTED).collect(),
        lost_more,
    }
}

/// How many items a layer of a document's result holds: a list's length, a layer in columns its starts (`s`) or
/// its sampling edges (`t`); None for what is not a layer.
pub fn items_of(v: &Value) -> Option<usize> {
    match v {
        Value::Array(a) => Some(a.len()),
        Value::Object(o) => o
            .get("s")
            .or_else(|| o.get("t"))
            .and_then(|x| x.as_array())
            .map(|a| a.len()),
        _ => None,
    }
}

fn roles_of(c: &Value, key: &str) -> Vec<(String, String)> {
    c[key]
        .as_object()
        .map(|o| {
            o.iter()
                .map(|(k, v)| (k.clone(), v.as_str().map(String::from).unwrap_or_else(|| v.to_string())))
                .collect()
        })
        .unwrap_or_default()
}

fn count(v: &Value) -> usize {
    v.as_u64().unwrap_or(0) as usize
}

/// A claim of an analysis document (or a bus of a decode's) as a bus of the summary: its result's layers counted,
/// `errors` the most of its items whose checks did not hold (`analysis::status_of`), its frames read that were not
/// ok, and those framed that did not fit (`reading`); `unread` its stretches not read (`uninterpreted`, else
/// `reading.unread`); `restored` its frames read with a lost clock restored; `off_usual` a UART's rate off a usual
/// one, of a recording of `rate` ticks a second; `no_answer` what nobody answered, from its result's own frames.
pub fn bus_of_document(i: usize, c: &Value, rate: f64) -> Bus {
    let roles_key = if c["pins"].is_object() { "pins" } else { "roles" };
    let r = &c["reading"];
    let mut items = BTreeMap::new();
    let (mut bad, mut restored) = (0usize, 0usize);
    if let Some(o) = c["result"].as_object() {
        for (k, v) in o {
            // (a CAN's frames an error flag broke: counted as errors below)
            if let Some(n) = items_of(v).filter(|_| k != "errors") {
                items.insert(k.clone(), n);
            }
            for it in v.as_array().map(|a| &a[..]).unwrap_or(&[]) {
                if it.is_object() && crate::analysis::status_of(it) == crate::ann::Status::Error {
                    bad += 1;
                }
                if it
                    .get("restored")
                    .is_some_and(|x| x.as_array().is_some_and(|a| !a.is_empty()) || x == true)
                {
                    restored += 1;
                }
            }
        }
    }
    let not_ok = count(&r["frames"]).saturating_sub(count(&r["ok"]));
    let not_fit = count(&r["framed"]).saturating_sub(count(&r["fit"]));
    let verdict = match c["verdict"].as_str() {
        Some(v) => v.to_string(),
        None => c["fit"]["verdict"].as_str().unwrap_or("declared").to_string(),
    };
    let score = c["score"]
        .as_f64()
        .or_else(|| c["fit"]["score"].as_f64())
        .unwrap_or(0.0);
    Bus {
        claim: i,
        protocol: c["protocol"].as_str().unwrap_or("?").to_string(),
        roles: roles_of(c, roles_key).into_iter().collect(),
        verdict,
        score: (score * 1e4).round() / 1e4,
        params: c.get("params").cloned().unwrap_or(Value::Null),
        items,
        errors: bad.max(not_ok).max(not_fit),
        unread: c["uninterpreted"]
            .as_array()
            .map(|a| a.len())
            .or_else(|| c["uninterpreted_summary"]["count"].as_u64().map(|n| n as usize))
            .unwrap_or_else(|| count(&r["unread"])),
        restored: restored.max(count(&r["restored"])),
        devices: devices_of(&crate::analysis::parts_of(c.get("devices"))),
        measured: match c["result"].as_object() {
            Some(o) => wireskein_analysis::measured(c["protocol"].as_str().unwrap_or(""), o, c.get("devices")),
            None => vec![],
        },
        off_usual: OffUsual::of(c["protocol"].as_str().unwrap_or(""), &c["params"], rate),
        no_answer: c["result"]
            .as_object()
            .and_then(|o| crate::analysis::unanswered(c["protocol"].as_str().unwrap_or(""), &c["params"], o))
            .map(|u| NoAnswer::from(&u)),
        findings: vec![],
    }
}

/// A test run's report (`wireskein-report/1`) as a verdict: each result counted by its status, the NG listed.
pub fn verdict_of_report(rep: &Value) -> Verdict {
    let mut v = Verdict {
        notices: count(&rep["summary"]["notices"]),
        ..Default::default()
    };
    for x in rep["results"].as_array().map(|a| &a[..]).unwrap_or(&[]) {
        let s = |k: &str| x[k].as_str().unwrap_or("");
        v.add(
            RunStatus::of(s("status")),
            s("path"),
            s("check"),
            x["capture"].as_str().filter(|c| !c.is_empty()),
            s("reason"),
        );
    }
    v
}

/// "proto(role=LINE, ...)", as the command line's lines on stderr name a bus.
fn bus_label(b: &Bus) -> String {
    let roles: Vec<String> = b.roles.iter().map(|(r, l)| format!("{r}={l}")).collect();
    format!("{}({})", b.protocol, roles.join(", "))
}

impl Summary {
    /// A recording's summary from its analysis document (`wireskein analyze`, final mode): the part summarised's
    /// claims as its buses and their reading as its quality; nothing judges it (verdict null).
    pub fn of_document(recording: Recording, doc: &Value) -> Summary {
        let want = recording.part.unwrap_or(0) as u64;
        let parts = doc["parts"].as_array().map(|a| &a[..]).unwrap_or(&[]);
        let p = parts
            .iter()
            .find(|p| p["part"].as_u64() == Some(want))
            .or(parts.first());
        let claims: &[Value] = p.and_then(|p| p["claims"].as_array()).map(|a| &a[..]).unwrap_or(&[]);
        let mut q = Quality::default();
        for (i, c) in claims.iter().enumerate() {
            quality_add(&mut q, i, &roles_of(c, "roles"), &c["reading"], &c["undersampled"]);
        }
        let rate = recording.rate_hz as f64;
        let found = p.map(crate::findings::of_part).unwrap_or_default();
        Summary {
            format: FORMAT.into(),
            recording: Some(recording),
            buses: Some(
                claims
                    .iter()
                    .enumerate()
                    .map(|(i, c)| Bus {
                        findings: found_on(&found, i, rate),
                        ..bus_of_document(i, c, rate)
                    })
                    .collect(),
            ),
            quality: Some(q),
            other_lines: p.and_then(|p| p["other_lines"].as_array()).cloned().unwrap_or_default(),
            other_lines_s: p.and_then(|p| p["split"]["other_lines_to"].as_f64()).map(|t| t / rate),
            verdict: None,
            analysing: false,
            analysis_error: None,
        }
    }

    /// A test run's summary from its report (`wireskein verify`): its verdict alone.
    pub fn of_report(rep: &Value) -> Summary {
        Summary {
            format: FORMAT.into(),
            recording: None,
            buses: None,
            quality: None,
            other_lines: vec![],
            other_lines_s: None,
            verdict: Some(verdict_of_report(rep)),
            analysing: false,
            analysis_error: None,
        }
    }

    /// Whether it fails: data lost, or a verdict with an NG (or a check not made, unless allowed).
    pub fn failed(&self, allow_unchecked: bool) -> bool {
        self.recording.as_ref().is_some_and(|r| !r.complete)
            || self
                .verdict
                .as_ref()
                .is_some_and(|v| v.ng > 0 || (v.unchecked > 0 && !allow_unchecked))
    }

    /// The summary as the command line prints it (docs/ai-guide.md §2.1): the recording on a line, a bus a line,
    /// how well they read, the verdict; for people (its form is not promised: programs read `--json`).
    pub fn text(&self) -> Vec<String> {
        let mut out = vec![];
        if let Some(r) = &self.recording {
            let mut head = format!(
                "{}: {} s at {}, {}",
                r.file,
                g(r.seconds, 6),
                fmt_rate(r.rate_hz as f64),
                counted(r.channels.len(), "channels")
            );
            if let Some(k) = r.part {
                head += &format!(", part {k} of {}", r.parts);
            }
            head += if r.complete { ", complete" } else { ", INCOMPLETE" };
            out.push(head);
            for l in &r.lost {
                let mut s = format!("  lost after part {}", l.after_part);
                if let (Some(t), Some(sec)) = (l.ticks, l.seconds) {
                    s += &format!(": {t} ticks ({} s)", g(sec, 6));
                }
                if l.stopped {
                    s += ", stopped there";
                }
                s += &format!(": {}", l.reason);
                out.push(s);
            }
            if r.lost_more > 0 {
                out.push(format!(
                    "  ... {} more {}",
                    r.lost_more,
                    if r.lost_more == 1 { "loss" } else { "losses" }
                ));
            }
        }
        if let Some(bs) = &self.buses {
            if bs.is_empty() {
                out.extend(wireskein_analysis::other_lines::text(
                    &self.other_lines,
                    false,
                    self.other_lines_s,
                ));
            }
            let pw = bs.iter().map(|b| b.protocol.chars().count()).max().unwrap_or(0);
            let said = |v: &str| (if v == "named" { "as named" } else { v }).to_string();
            let vw = bs.iter().map(|b| said(&b.verdict).chars().count()).max().unwrap_or(0);
            for b in bs {
                let roles: Vec<String> = b.roles.iter().map(|(r, l)| format!("{r}={l}")).collect();
                let mut what = roles.join(" ");
                if let Some(baud) = b.params.get("baud").and_then(|v| v.as_f64()) {
                    let all = (b.params["bauds"].as_array())
                        .map_or(vec![baud], |v| v.iter().filter_map(|x| x.as_f64()).collect());
                    let all: Vec<String> = all.iter().map(|x| (x.round() as i64).to_string()).collect();
                    what += &format!(" {} baud", all.join(" / "));
                }
                if let Some(f) = crate::lane_info::uart_format(&b.params).filter(|_| b.protocol == "uart") {
                    what += &format!(" {f}");
                }
                if let Some(m) = b.params.get("mode").and_then(|v| v.as_i64()) {
                    what += &format!(" mode {m}");
                }
                if let Some(d) = b.params.get("device").and_then(|v| v.as_str()) {
                    what += &format!(" {d}");
                }
                if let Some(d) = b.devices_text() {
                    what += &format!(" with {d}");
                }
                let mut items: Vec<String> = b.items.iter().map(|(l, n)| counted(*n, items_called(l))).collect();
                if items.is_empty() {
                    items.push("no items".into());
                }
                let mut tail = format!("{}, {}", items.join(", "), counted(b.errors, "errors"));
                if b.unread > 0 {
                    tail += &format!(", {} unread", b.unread);
                }
                if b.restored > 0 {
                    tail += &format!(", {} restored", b.restored);
                }
                if let Some(m) = b.measured_text() {
                    tail += &format!(", last {m}");
                }
                if let Some(o) = &b.off_usual {
                    tail += &format!(", {}", o.text(Lang::En));
                }
                if let Some(n) = &b.no_answer {
                    tail += &format!(", {}", n.text(Lang::En));
                }
                let look: Vec<String> = b
                    .findings
                    .iter()
                    // (said by `off_usual` or `no_answer` already, where the bus has it)
                    .filter(|f| match f.kind.as_str() {
                        "speed_off" => b.off_usual.is_none(),
                        "no_answer" | "no_ack" => b.no_answer.is_none(),
                        _ => true,
                    })
                    .map(|f| match (wireskein_analysis::findings::name(&f.kind), f.count) {
                        (name, 1) => name.to_string(),
                        (name, n) => format!("{name} x{n}"),
                    })
                    .collect();
                if !look.is_empty() {
                    tail += &format!("; worth a look: {}", look.join(", "));
                }
                out.push(format!("{:pw$}  {:vw$}  {what}  {tail}", b.protocol, said(&b.verdict)));
            }
            if !bs.is_empty() {
                out.extend(wireskein_analysis::other_lines::text(
                    &self.other_lines,
                    true,
                    self.other_lines_s,
                ));
            }
        }
        if let Some(q) = &self.quality {
            let name = |i: usize| {
                self.buses
                    .as_ref()
                    .and_then(|bs| bs.iter().find(|b| b.claim == i))
                    .map(bus_label)
                    .unwrap_or_else(|| format!("#{i}"))
            };
            let rate = self.recording.as_ref().map_or(1, |r| r.rate_hz.max(1)) as f64;
            for u in &q.undersampled {
                out.push(format!(
                    "quality: {}: {} too fast for {}: capture at {} at least, {} best",
                    name(u.bus),
                    u.clock,
                    fmt_rate(u.rate_hz as f64),
                    fmt_rate(u.least_rate_hz as f64),
                    fmt_rate(u.best_rate_hz as f64)
                ));
            }
            for n in &q.noisy {
                out.push(format!(
                    "quality: {}: {} % of {}'s changes are glitches or ringing",
                    name(n.bus),
                    trim(n.share * 100.0, 1),
                    n.line
                ));
            }
            for x in &q.stopped {
                let at = g(x.tick as f64 / rate, 6);
                let what = match (x.oscillating, x.tick) {
                    (true, _) => format!("oscillates from {at} s"),
                    (_, 0) => "never changed".into(),
                    _ => format!("stopped changing at {at} s"),
                };
                out.push(format!("quality: {}: {} {what}", name(x.bus), x.line));
            }
            if self.buses.as_ref().is_some_and(|b| !b.is_empty())
                && q.undersampled.is_empty()
                && q.noisy.is_empty()
                && q.stopped.is_empty()
            {
                out.push("quality: the rate is enough for every clock, no noise, no line stopped".into());
            }
        }
        if let Some(v) = &self.verdict {
            out.push(format!(
                "verdict: {} ok, {} ng, {} unchecked, {} measured, {} notice{}",
                v.ok,
                v.ng,
                v.unchecked,
                v.measured,
                v.notices,
                if v.notices == 1 { "" } else { "s" }
            ));
            for f in &v.failed {
                let line = format!(
                    "  NG  {}  {}  {}  {}",
                    f.path,
                    f.check,
                    f.capture.as_deref().unwrap_or(""),
                    f.reason
                );
                out.push(line.trim_end().to_string());
            }
            if v.failed_more > 0 {
                out.push(format!("  ... {} more", v.failed_more));
            }
        }
        out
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
    use serde_json::json;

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
    fn what_was_measured_is_the_last_of_each() {
        let on = |c: Value| bus_of_document(0, &c, 1e6).measured_text();
        let t = |v: f64, rom: &str| json!({"rom": rom, "checksum_ok": true, "values": [{"name": "temperature", "value": v, "unit": "\u{b0}C"}]});
        let one = json!({"protocol": "onewire", "result": {"resets": [t(20.0, "28ff"), {"s": 1}, t(25.0625, "28ff")]}});
        assert_eq!(on(one).as_deref(), Some("temperature 25.0625 \u{b0}C"));
        let two = json!({"protocol": "onewire", "result": {"resets": [t(20.0, "28ff"), t(25.0, "28aa")]}});
        assert_eq!(
            on(two).as_deref(),
            Some("28ff: temperature 20 \u{b0}C, 28aa: temperature 25 \u{b0}C")
        );
        let bad = json!({"protocol": "dht", "result": {"readings": [{"t": 99.0, "rh": 1.0, "checksum_ok": false}]}});
        assert_eq!(on(bad), None);
        // (a part's, as the document's `devices` have them; past six: cut)
        let v = |k: usize| json!({"name": format!("cell {k}"), "value": 3300 + k, "unit": "mV"});
        let cells: Vec<Value> = (1..9).map(v).collect();
        let part = json!({"protocol": "uart", "result": {}, "devices": [{"device": "JBD BMS", "level": "identified", "values": cells}]});
        let said = on(part).unwrap();
        assert!(
            said.starts_with("cell 1 3301 mV, ") && said.ends_with("cell 6 3306 mV, ..."),
            "{said}"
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
