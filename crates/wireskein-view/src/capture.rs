//! The capture panel's model (bench/notes/2026-11-25-gui-study.ja.md §18.3 step 3, §18.6): the devices that can be
//! seen, one opened for what it is and what it can do, a form built from its [`Caps`] (never a screen per device),
//! the capture run as a task with its progress and a stop, the result opened as the recording, and named presets of
//! the form.
//!
//! The model lives in the session ([`crate::Session::capture`]) and is changed only by [`CaptureCmd`]s
//! (`Command::Capture`), as everything else. The kinds of device are the frontend's to give
//! ([`crate::Session::set_capture_registry`]): the native app gives wireskein-sources' `builtin()` (the demo and OEP);
//! a test gives the demo alone; the web gives none for now (no driver runs in a browser), and the panel says that
//! capturing needs the native app.
//!
//! Talking to a device blocks (listing, opening, a capture that lasts as long as asked), so each is a
//! [`CaptureTask`]: the frontend takes it ([`crate::Session::take_capture_task`]), runs it on a thread of its own
//! ([`CaptureTask::run`]) and gives it back ([`crate::Session::finish_capture_task`]), or runs them in place
//! ([`crate::Session::step_capture_tasks`], a test). A capture is not one of the session's jobs: it lasts as long as
//! the user asks, and its device waits for nobody, so it never queues behind an analysis.
//!
//! A device is opened only to read what it is and what it can do, then let go; the capture opens it again (the
//! drivers' `Registry::capture`: opened, captured, closed), so no device is held while the form is edited (an OEP
//! probe's lease included).
//!
//! What a capture's form checks: its own first (a line chosen, names given and different, a rate and a length, the
//! trigger on a line taken), then the device's `Caps::check_field`, whose reason comes with the field it is about
//! ([`Field`]).
//!
//! While a capture runs, its waveform grows as the device sends (`Ctl::watching`, [`crate::live`]): the session
//! opens the growing recording when the capture starts and the frontend pumps what came each frame
//! ([`crate::Session::pump_live`]); the view follows its end until moved ([`CaptureCmd::FollowLive`]).

use crate::document::{Document, Source};
use crate::rate::How;
use crate::text::{Lang, tr};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use wireskein_capture::driver::{External, FirmwareNeed, Stage, Thresholds};
use wireskein_capture::parts::Acquired;
use wireskein_capture::request::{EXTERNAL, EXTERNAL_TRIGGERS, Mode, Request};
use wireskein_capture::together::{Job, Told};
use wireskein_capture::{Caps, Ctl, Found, Hold, Open, Progress, Registry};

/// How a capture runs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum CaptureMode {
    /// once (after its trigger when it has one)
    #[default]
    OneShot,
    /// several captures of the same length, one after another (segments)
    Repeat,
    /// sent as taken, for as long as asked (the host keeps up)
    Stream,
    /// a stream until stopped, of which only the last `length` is kept (a ring on the host: the software trigger
    /// `end`, `wireskein_capture::soft::Condition::End`); a device that streams
    Ring,
}

impl CaptureMode {
    pub const ALL: [CaptureMode; 4] = [
        CaptureMode::OneShot,
        CaptureMode::Repeat,
        CaptureMode::Stream,
        CaptureMode::Ring,
    ];
    /// Whether the device streams in it (a stream, or a ring over one).
    pub fn streams(self) -> bool {
        matches!(self, CaptureMode::Stream | CaptureMode::Ring)
    }
    pub fn of(m: Mode) -> CaptureMode {
        match m {
            Mode::OneShot => CaptureMode::OneShot,
            Mode::Repeat => CaptureMode::Repeat,
            Mode::Stream => CaptureMode::Stream,
        }
    }
    pub fn mode(self) -> Mode {
        match self {
            CaptureMode::OneShot => Mode::OneShot,
            CaptureMode::Repeat => Mode::Repeat,
            CaptureMode::Stream | CaptureMode::Ring => Mode::Stream,
        }
    }
    /// The text key of its name.
    pub fn text_key(self) -> &'static str {
        match self {
            CaptureMode::OneShot => "cap.mode_oneshot",
            CaptureMode::Repeat => "cap.mode_repeat",
            CaptureMode::Stream => "cap.mode_stream",
            CaptureMode::Ring => "cap.mode_ring",
        }
    }
}

/// How long a capture is: samples, or seconds (turned into samples at the rate, or a stream's duration).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Length {
    Samples(u64),
    Seconds(f64),
}

impl Default for Length {
    fn default() -> Self {
        Length::Samples(100_000)
    }
}

impl Length {
    /// Samples at `rate_hz`.
    pub fn samples(self, rate_hz: u64) -> u64 {
        match self {
            Length::Samples(n) => n,
            Length::Seconds(s) => (s.max(0.0) * rate_hz as f64).round() as u64,
        }
    }
    /// Seconds at `rate_hz`.
    pub fn seconds(self, rate_hz: u64) -> f64 {
        match self {
            Length::Samples(n) => n as f64 / rate_hz.max(1) as f64,
            Length::Seconds(s) => s,
        }
    }
}

/// A line of the device in the form: its id (as the device names it), the name it is recorded by, taken or not.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineChoice {
    pub id: String,
    pub name: String,
    pub on: bool,
}

/// A trigger on a logic line (its device id): one of the device's kinds.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trigger {
    pub line: String,
    pub kind: String,
}

/// One line's trigger as a mark beside its name (the lane's label, the channels' table, the ribbon: all edit the one
/// trigger of the settings, `Settings::trigger`): none, a rising or a falling edge, a high or a low level.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TrigMark {
    #[default]
    None,
    Rise,
    Fall,
    High,
    Low,
}

impl TrigMark {
    pub const ALL: [TrigMark; 5] = [
        TrigMark::None,
        TrigMark::Rise,
        TrigMark::Fall,
        TrigMark::High,
        TrigMark::Low,
    ];
    /// As it is written on a label: "–", "↑", "↓", "H", "L".
    pub fn glyph(self) -> &'static str {
        match self {
            TrigMark::None => "–",
            TrigMark::Rise => "↑",
            TrigMark::Fall => "↓",
            TrigMark::High => "H",
            TrigMark::Low => "L",
        }
    }
    /// The text key of its name ("Rising edge").
    pub fn text_key(self) -> &'static str {
        match self {
            TrigMark::None => "trig.none",
            TrigMark::Rise => "trig.rise",
            TrigMark::Fall => "trig.fall",
            TrigMark::High => "trig.high",
            TrigMark::Low => "trig.low",
        }
    }
    /// The mark of a driver's trigger kind by its name (None: a kind of another sort).
    pub fn of_kind(kind: &str) -> Option<TrigMark> {
        Some(match kind.to_ascii_lowercase().as_str() {
            "rise" | "rising" | "r" => TrigMark::Rise,
            "fall" | "falling" | "f" => TrigMark::Fall,
            "high" | "h" | "1" => TrigMark::High,
            "low" | "l" | "0" => TrigMark::Low,
            _ => return None,
        })
    }
}

/// What a software trigger looks for, in the form (lines by the names they are recorded by).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum SoftWhat {
    /// a pattern of the pattern panel's pieces: per line a level and an edge, a width, stages after the first
    Pattern {
        pattern: crate::pattern::Pattern,
        stages: Vec<crate::pattern::Stage>,
    },
    /// a UART byte (8n1) on a line at a baud; the value as the spec takes it (0x55, 'U', 0x40&0xf0)
    Uart { line: String, baud: u64, value: String },
    /// an I2C address (0x50, 0x50/w)
    I2c { scl: String, sda: String, value: String },
    /// an SPI word (8 bits, MSB first) on the clock's edge of its mode, while CS is low (empty: no CS)
    Spi {
        clk: String,
        data: String,
        cs: String,
        mode: u8,
        value: String,
    },
    /// the spec as typed (docs/capturing.md)
    Spec(String),
}

impl Default for SoftWhat {
    fn default() -> Self {
        SoftWhat::Pattern {
            pattern: Default::default(),
            stages: vec![],
        }
    }
}

impl SoftWhat {
    /// The text key of its kind.
    pub fn text_key(&self) -> &'static str {
        match self {
            SoftWhat::Pattern { .. } => "soft.pattern",
            SoftWhat::Uart { .. } => "soft.uart",
            SoftWhat::I2c { .. } => "soft.i2c",
            SoftWhat::Spi { .. } => "soft.spi",
            SoftWhat::Spec(_) => "soft.spec",
        }
    }
    /// Its spec (`wireskein_capture::soft`), lines by the names recorded.
    pub fn spec(&self) -> String {
        use wireskein_capture::soft as ws;
        match self {
            SoftWhat::Pattern { pattern, stages } => {
                use crate::pattern as p;
                let stage = |pat: &p::Pattern, within: Option<f64>| ws::Stage {
                    terms: pat
                        .terms
                        .iter()
                        .map(|t| ws::Term {
                            line: t.line.clone(),
                            level: match t.level {
                                p::Level::X => ws::Level::X,
                                p::Level::Low => ws::Level::Low,
                                p::Level::High => ws::Level::High,
                            },
                            edge: match t.edge {
                                p::Edge::None => ws::Edge::None,
                                p::Edge::Rising => ws::Edge::Rising,
                                p::Edge::Falling => ws::Edge::Falling,
                                p::Edge::Any => ws::Edge::Any,
                            },
                        })
                        .collect(),
                    width: pat.width.as_ref().map(|w| ws::Width {
                        pulse: w.of.line().map(str::to_string),
                        kind: match &w.of {
                            p::WidthOf::Period(_) => ws::WidthKind::Period,
                            p::WidthOf::Idle => ws::WidthKind::Idle,
                            p::WidthOf::Pulse(_) | p::WidthOf::Gap => ws::WidthKind::Pulse,
                        },
                        cmp: match w.cmp {
                            p::Cmp::Gt => ws::Cmp::Gt,
                            p::Cmp::Lt => ws::Cmp::Lt,
                            p::Cmp::Between => ws::Cmp::Between,
                        },
                        a: w.a,
                        b: w.b,
                    }),
                    within,
                };
                let mut all = vec![stage(pattern, None)];
                all.extend(stages.iter().map(|s| stage(&s.pattern, s.within)));
                ws::Condition::Pattern(all).to_spec()
            }
            SoftWhat::Uart { line, baud, value } => format!("uart({line},{baud})={value}"),
            SoftWhat::I2c { scl, sda, value } => format!("i2c({scl},{sda})={value}"),
            SoftWhat::Spi {
                clk,
                data,
                cs,
                mode,
                value,
            } => {
                let cs = if cs.trim().is_empty() {
                    String::new()
                } else {
                    format!(",{}", cs.trim())
                };
                format!("spi({clk},{data}{cs},mode={mode})={value}")
            }
            SoftWhat::Spec(s) => s.clone(),
        }
    }
}

/// A software trigger in the form (a stream's, for a device that streams): what it looks for, the samples kept
/// before and after each, how many windows (0: until stopped).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SoftForm {
    pub what: SoftWhat,
    pub pre: Length,
    pub post: Length,
    pub count: u64,
}

impl Default for SoftForm {
    fn default() -> Self {
        SoftForm {
            what: SoftWhat::default(),
            pre: Length::Samples(1000),
            post: Length::Samples(10_000),
            count: 1,
        }
    }
}

/// A change of the form's pattern (the pattern panel's commands; a search's own refused).
fn soft_pattern(
    pattern: &mut crate::pattern::Pattern,
    stages: &mut Vec<crate::pattern::Stage>,
    order: &[String],
    c: crate::pattern::PatternCmd,
) -> Result<(), String> {
    use crate::pattern::PatternCmd as P;
    match c {
        P::Term { line, level, edge } => crate::pattern::set_term(pattern, order, line, level, edge),
        P::Width(w) => pattern.width = w,
        P::Set(p) => {
            if p.analog.is_some() {
                return Err("a software trigger's pattern takes no analog line".into());
            }
            *pattern = p
        }
        P::Clear => {
            *pattern = Default::default();
            stages.clear();
        }
        P::AddStage => stages.push(Default::default()),
        P::RemoveStage(k) if k < stages.len() => {
            stages.remove(k);
        }
        P::StageTerm {
            stage,
            line,
            level,
            edge,
        } if stage < stages.len() => crate::pattern::set_term(&mut stages[stage].pattern, order, line, level, edge),
        P::StageWidth { stage, width } if stage < stages.len() => stages[stage].pattern.width = width,
        P::StageWithin { stage, within } if stage < stages.len() => stages[stage].within = within,
        P::SetStages(s) => {
            if s.iter().any(|st| st.pattern.analog.is_some()) {
                return Err("a software trigger's pattern takes no analog line".into());
            }
            *stages = s
        }
        P::RemoveStage(_) | P::StageTerm { .. } | P::StageWidth { .. } | P::StageWithin { .. } => {
            return Err("no such stage".into());
        }
        // the stream's samples are a logic analyser's: an analog crossing is the pattern panel's, in the recording
        P::Analog { analog: None, .. } => {}
        P::Analog { .. } | P::AnalogText { .. } => {
            return Err(
                "a software trigger's pattern takes no analog line: search the recording for it (the pattern \
                        panel)"
                    .into(),
            );
        }
        P::Scope(_) | P::Run | P::Next | P::Prev | P::Show(_) | P::Mark => {
            return Err("a software trigger's pattern is not searched".into());
        }
        // the trigger sees the lines as they stream, not an analysis's words: a bus's value is a decoded-value
        // trigger's (uart / i2c / spi); none asked is nothing to do
        P::Bus(None) | P::StageBus { bus: None, .. } => {}
        P::Bus(Some(_)) | P::StageBus { .. } | P::BusText { .. } => {
            return Err(
                "a software trigger's pattern takes no bus value: trigger on a decoded value (uart, i2c, spi)".into(),
            );
        }
    }
    Ok(())
}

/// A line kept reduced over intervals of `every` samples (one of the device's reductions).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reduction {
    pub line: String,
    pub kind: String,
    pub every: u64,
}

/// The form: what to capture from which device, the same for every device (each device's `Caps` says which
/// values it takes). Kept as a preset by name, and as the last one started.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// `<kind>:<address>` (`demo:counter`, `demo:?type=memory`, `oep:oep://...`)
    pub source: String,
    pub lines: Vec<LineChoice>,
    pub rate_hz: u64,
    pub length: Length,
    pub mode: CaptureMode,
    /// repeat: how many captures
    pub segments: u64,
    pub trigger: Option<Trigger>,
    /// samples kept before the trigger (a device that keeps them)
    pub pretrigger: u64,
    /// the logic lines' threshold, volts (None: the device's own)
    pub threshold_v: Option<f64>,
    pub reductions: Vec<Reduction>,
    /// stop at the first loss (else go on to the end; what was taken is kept either way)
    pub on_loss_stop: bool,
    /// where the capture is written as it ends (empty: kept in memory until saved)
    pub save_to: String,
    /// the device's analog lines (its `Caps` lines marked analog), each taken or not
    pub analog: Vec<LineChoice>,
    /// a trigger on an analog line: the volts it crosses or stays beyond
    pub trigger_volts: Option<f64>,
    /// the device's settings beyond the shared form (`Caps::options`), by key; what is not here is the default
    pub options: std::collections::BTreeMap<String, Value>,
    /// a stream's software trigger (`wireskein_capture::soft`): only the windows around it kept, each a segment;
    /// the length then the longest it runs (0: until its count or a stop)
    pub soft: Option<Box<SoftForm>>,
    /// what to measure (`crate::plan`): the buses, each a protocol, its speed and its lines (none: automatic, the
    /// analysis finds them); kept in the recording as analysis hints
    pub buses: Vec<crate::plan::PlanBus>,
    /// the rate follows what to measure (10 / T of its fastest bus); a rate set by hand turns it off
    pub rate_auto: bool,
    /// how it is taken: by itself (the mode, the rate and the length set from the device: `rate`), or as set by hand
    /// (settings kept before this was)
    #[serde(default = "crate::rate::How::hand")]
    pub how: How,
    /// the pass conditions the result is judged by (kept in the recording)
    pub conditions: crate::plan::Conditions,
    /// other devices taken at the same time, each by its preset's name: each into a file of its own beside `save_to`,
    /// laid onto this one's time by the clock, all of them shown under it
    pub also: Vec<String>,
}

impl Settings {
    /// The form as the last run left it: what was never chosen in a version before (0.1 s, a rate by itself, no
    /// repeat) is taken by itself now.
    pub fn of_last_run(mut self) -> Settings {
        let never = self.length == Length::Seconds(0.1) || self.length == Length::default();
        if self.how == How::Hand && self.rate_auto && self.mode == CaptureMode::OneShot && never {
            self.how = How::Auto;
        }
        self
    }

    /// Set by hand from here on; what was chosen by itself stays.
    fn by_hand(&mut self) {
        self.how = How::Hand;
    }

    /// The parts a device's memory is shared by (a repeat's segments, else one).
    pub fn part_count(&self) -> u64 {
        if self.mode == CaptureMode::Repeat {
            self.segments
        } else {
            1
        }
    }
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            source: String::new(),
            lines: vec![],
            rate_hz: 1_000_000,
            length: Length::default(),
            mode: CaptureMode::OneShot,
            segments: 2,
            trigger: None,
            pretrigger: 0,
            threshold_v: None,
            reductions: vec![],
            on_loss_stop: true,
            save_to: String::new(),
            analog: vec![],
            trigger_volts: None,
            options: Default::default(),
            soft: None,
            buses: vec![],
            rate_auto: true,
            how: How::Auto,
            conditions: Default::default(),
            also: vec![],
        }
    }
}

/// A field of the form (where a problem is shown).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Field {
    Device,
    Lines,
    /// what to measure (`Settings::buses`)
    Buses,
    Rate,
    Length,
    Mode,
    Segments,
    Trigger,
    Pretrigger,
    Threshold,
    Reductions,
    SaveTo,
    /// the devices taken at the same time (`Settings::also`)
    Also,
    /// a setting of the device's own (`Caps::options`)
    Options,
}

/// What is wrong with the form, and where.
#[derive(Clone, Debug, PartialEq)]
pub struct Problem {
    pub field: Field,
    pub text: String,
}

impl Field {
    /// The field of the form a device's reason is about (`Caps::check_field`).
    pub fn of(f: wireskein_capture::driver::Field) -> Field {
        use wireskein_capture::driver::Field as F;
        match f {
            F::Lines => Field::Lines,
            F::Mode => Field::Mode,
            F::Rate => Field::Rate,
            F::Length => Field::Length,
            F::Segments => Field::Segments,
            F::Trigger => Field::Trigger,
            F::Pretrigger => Field::Pretrigger,
            F::Threshold => Field::Threshold,
            F::Reductions => Field::Reductions,
            // the device's settings (`Caps::options`), and anything else it says
            F::GlitchFilter | F::Other => Field::Options,
        }
    }
}

/// A device opened for what it is and what it can do (then let go).
#[derive(Clone, Debug, PartialEq)]
pub struct DeviceInfo {
    pub source: String,
    /// model, serial, firmware, ... (the capture's meta.probe)
    pub facts: Map<String, Value>,
    pub caps: Caps,
    pub hold: Hold,
}

/// The form a device's caps give, for the settings as they are: what each field offers.
#[derive(Clone, Debug, PartialEq)]
pub struct FormView {
    /// the rates to offer (the device's own list, or 1-2-5 steps up to the fastest)
    pub rates: Vec<u64>,
    /// any rate up to `rate_max` (the device has no list of its own)
    pub rate_free: bool,
    /// the fastest with the lines chosen, in the mode chosen
    pub rate_max: Option<u64>,
    /// the fastest that can be set: what the device takes, where that is more than its link carries (`rate_max`)
    pub rate_top: Option<u64>,
    pub modes: Vec<CaptureMode>,
    /// trigger kinds (empty: no trigger in this mode or on this device)
    pub triggers: Vec<String>,
    /// samples kept before a trigger
    pub pretrigger: bool,
    /// the most samples a memory keeps with the lines chosen
    pub max_samples: Option<u64>,
    pub thresholds: Thresholds,
    pub reductions: Vec<String>,
    /// files the device needs sent at each open
    pub firmware: Vec<FirmwareNeed>,
    /// the device's analog lines (empty: none)
    pub analog: Vec<String>,
    /// trigger kinds on an analog line, at a voltage (empty: none in this mode or on this device)
    pub analog_triggers: Vec<String>,
    /// the device's own trigger input, in a mode that waits for one
    pub external: Option<External>,
    /// the device's settings beyond the shared form, as it declares them (drawn as they are: `OptionCap::kind`)
    pub options: Vec<wireskein_capture::OptionCap>,
    /// a software trigger can be chosen (a stream from a device that streams)
    pub soft: bool,
    /// the first thing wrong (None: ready to start)
    pub problem: Option<Problem>,
}

/// A preset: the form kept by name (in the user's settings, which the app keeps).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    pub name: String,
    pub settings: Settings,
}

/// The presets file's mark (`{"wireskein_presets": 1, "presets": [...]}`).
pub const PRESETS_FILE: &str = "wireskein_presets";

/// Presets as a file's text (JSON: `{"wireskein_presets": 1, "presets": [{"name", "settings"}...]}`, the settings
/// as the form is kept; a field a later version adds is read with its default).
pub fn presets_text(presets: &[Preset]) -> String {
    #[derive(Serialize)]
    struct File<'a> {
        wireskein_presets: u32,
        presets: &'a [Preset],
    }
    let f = File {
        wireskein_presets: 1,
        presets,
    };
    serde_json::to_string_pretty(&f).unwrap_or_default()
}

/// Presets read from such a text (refused: not JSON, not a presets file, a number past 1, a preset without a name).
pub fn presets_from_text(text: &str) -> Result<Vec<Preset>, String> {
    let v: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    match v.get(PRESETS_FILE).and_then(|n| n.as_u64()) {
        Some(1) => {}
        Some(n) => return Err(format!("{PRESETS_FILE} {n}")),
        None => return Err(format!("no {PRESETS_FILE}")),
    }
    let ps: Vec<Preset> =
        serde_json::from_value(v.get("presets").cloned().unwrap_or_default()).map_err(|e| e.to_string())?;
    if ps.iter().any(|p| p.name.trim().is_empty()) {
        return Err("a preset without a name".into());
    }
    Ok(ps)
}

/// What a capture started in one tab carries to the tab it is taken in (`CaptureCmd::StartFrom`): a capture never
/// takes the place of a recording open, so a frontend with tabs (`Session::capture_in_tab`) starts it in a tab of
/// its own, whose session is another.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Handoff {
    /// the form it is taken with
    pub settings: Settings,
    /// the settings of the capture before it (`RepeatLast` there)
    #[serde(default)]
    pub last: Option<Settings>,
    #[serde(default)]
    pub known: std::collections::BTreeMap<String, KnownDevice>,
    /// the rows of buses hidden on the waveform (`Layout::hidden_rows`): the same kind of bus has them hidden in
    /// the capture's tab too
    #[serde(default)]
    pub rows: Vec<crate::rows::HiddenRows>,
}

/// A change of the capture model (`Command::Capture`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
// a command now and then: the whole form (`Set`) is the big one, not boxed so its JSON stays as it is
#[allow(clippy::large_enum_variant)]
pub enum CaptureCmd {
    /// the devices that can be seen, listed again
    Refresh,
    /// a device opened for its facts and caps (the form fitted to them)
    OpenDevice(String),
    /// the whole form in place (a frontend's own copy, a preset, the settings kept)
    Set(Settings),
    SetLine {
        id: String,
        on: bool,
    },
    NameLine {
        id: String,
        name: String,
    },
    /// every line on or off
    AllLines(bool),
    /// the device's first so many lines on, the others off
    FirstLines(usize),
    /// each bus's lines named by their roles (`plan::name_by_roles`): asked for, never done by itself
    NameByRoles,
    /// what is given beyond the channels let go: the buses, the lines' names (back to the device's ids), the pass
    /// conditions
    Forget,
    SetRate(u64),
    SetLength(Length),
    SetMode(CaptureMode),
    SetSegments(u64),
    SetTrigger(Option<Trigger>),
    /// the trigger as one line's mark (its device id): the settings' one trigger put on that line with the device's
    /// kind of that mark (so it leaves the line it was on), or, with `TrigMark::None`, taken off it (another line's
    /// stays)
    SetTriggerMark {
        line: String,
        mark: TrigMark,
    },
    SetPretrigger(u64),
    SetThreshold(Option<f64>),
    /// a line kept reduced (kind, every so many samples), or not
    SetReduction {
        line: String,
        reduction: Option<(String, u64)>,
    },
    SetOnLoss {
        stop: bool,
    },
    SetSaveTo(String),
    /// the presets whose devices are taken at the same time (`Settings::also`)
    SetAlso(Vec<String>),
    /// an analog line taken or not
    SetAnalog {
        id: String,
        on: bool,
    },
    NameAnalog {
        id: String,
        name: String,
    },
    /// a trigger on an analog line's volts (None: none)
    SetTriggerVolts(Option<f64>),
    /// a setting of the device's own (`Caps::options`), by key; None: back to its default
    SetOption {
        key: String,
        value: Option<Value>,
    },
    /// a stream's software trigger, whole (None: none)
    SetSoft(Option<SoftForm>),
    /// a change of the software trigger's pattern, as the pattern panel's (one made when there is none)
    SoftPattern(crate::pattern::PatternCmd),
    /// the software trigger's pattern taken from the pattern panel (the session's pattern search, its lines by name)
    SoftFromPattern,
    /// the capture of the form started (checked first: the problem is given back, and kept on its field)
    Start,
    /// the capture running stopped (what was taken is kept)
    Stop,
    /// "trigger now": the capture running, waiting for its trigger, takes its samples from where it is, as if the
    /// trigger came there (a software trigger's window opened at the newest sample; a device's own trigger where the
    /// device can: `Caps::extra`'s `force_trigger`)
    ForceTrigger,
    /// the last capture started again, with its settings
    RepeatLast,
    /// "Try the demo" in one press: the demo device chosen (`Demo`) and a capture of it started (once it is open)
    TryDemo,
    /// a capture another tab's session started (`Session::take_capture_handoff`), taken here: its form and what it
    /// knows of the devices in place, the device opened where it is not, and the capture started once it is
    StartFrom(Box<Handoff>),
    /// the recording a capture gave (in memory) written to a file (feature `native`; .wireskein, .sr or .vcd by
    /// the path's extension), then kept there
    Save {
        path: String,
    },
    /// what was said to the device in the last capture, and its answers, written to a file to send where it did not
    /// work (feature `native`; docs/device-report.md)
    Report {
        path: String,
    },
    SavePreset(String),
    LoadPreset(String),
    RemovePreset(String),
    /// the presets the app kept, put in place
    SetPresets(Vec<Preset>),
    /// what the devices opened before were found to be (`CaptureModel::known`, as the app kept it): their numbers
    /// shown before they are opened again
    SetKnown(std::collections::BTreeMap<String, KnownDevice>),
    /// the presets as a file's text to save (`Outcome::Text`, JSON: `presets_text`), for another machine or a
    /// colleague
    ExportPresets,
    /// the presets of such a file added (a preset of the same name replaced by the file's)
    ImportPresets(String),
    /// the waveform of the capture running follows its end (true), or stays where it was put (false; moving or
    /// zooming a view while it captures does that too)
    FollowLive(bool),
    /// a bus to measure added: its protocol and speed (a clock's Hz, else bit/s; None: not known), given free lines
    /// (`plan::add_bus`)
    AddBus {
        protocol: String,
        speed: Option<f64>,
    },
    RemoveBus(usize),
    SetBusSpeed {
        bus: usize,
        speed: Option<f64>,
    },
    /// a bus's role put on a line (a device id), or let go
    SetBusPin {
        bus: usize,
        role: String,
        line: Option<String>,
    },
    /// a bus's role's line named by one of the names it offers (`plan::name_choices`: a UART's data TX or RX), or
    /// back to its default (None)
    SetBusName {
        bus: usize,
        role: String,
        name: Option<String>,
    },
    /// no bus listed: automatic (the analysis finds them)
    ClearBuses,
    /// the rate set from what to measure again (true), or left as set (false)
    SetRateAuto(bool),
    /// how it is taken: by itself (the mode, the rate and the length from the device), or by hand from here on
    SetHow(How),
    /// a pass condition ticked or not (`plan::Conditions::KEYS`)
    SetCondition {
        key: String,
        on: bool,
    },
    /// the capture's settings were shown to the user (F5 starts from then on: before, it shows them)
    Shown,
    /// "Try the demo": the demo device with its buses (`demo:buses`, `plan::demo_buses`), 0.1 s, one-shot, the rate
    /// from them
    Demo,
}

/// What a capture task does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskKind {
    List,
    Open,
    Capture,
}

/// Where a capture is.
#[derive(Clone, Debug, PartialEq)]
pub enum RunState {
    /// waiting for the frontend to run it
    Queued,
    Running,
    /// ended, its recording opened (`lost`: the losses, a failure when any)
    Done {
        lost: usize,
    },
    Failed(String),
}

/// What the capture's progress was heard to be.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Heard {
    pub last: Option<Progress>,
    pub backlog_max: u64,
    pub times: u64,
}

/// A capture started from the panel.
#[derive(Clone)]
pub struct CaptureRun {
    pub id: u64,
    pub settings: Settings,
    pub state: RunState,
    /// a stop was asked for
    pub stopping: bool,
    /// where it was written (None: in memory)
    pub saved: Option<String>,
    /// its losses, once done (reason, stopped there)
    pub losses: Vec<crate::document::Loss>,
    /// data was lost: the rate to take it at instead (`CaptureModel::loss_advice`)
    pub try_rate: Option<u64>,
    /// its device's connection was lost (`ended_by: link`): what it lost says nothing of the rate
    pub link_lost: bool,
    /// the name its recording is given until saved (`capture_name`: `demo-buses-1.wireskein`)
    pub name: String,
    /// the devices taken at the same time, once done
    pub beside: Vec<Beside>,
    heard: Arc<Mutex<Heard>>,
    ctl: Ctl,
}

impl CaptureRun {
    /// What ran out, when it was ended for that (`wireskein_capture::room`): what it took is kept.
    pub fn ended(&self) -> Option<wireskein_capture::room::Full> {
        self.ctl.ended()
    }
}

/// What a capture's watcher hands over, waiting for the session (`Session::pump_live`) at most.
pub const LIVE_INBOX: usize = 64;

/// The capture running's growing recording: what its watcher handed over (waiting for the session), the recording
/// it goes into, whether the view follows its end.
pub struct LiveState {
    pub run: u64,
    pub inbox: Arc<wireskein_capture::LiveQueue>,
    pub build: crate::live::LiveBuild,
    pub follow: bool,
    /// about how many ticks it will have (the view's first width)
    pub expected: crate::Tick,
    /// the windows the session last gave each view while following (moved since: the user's)
    pub followed: Vec<(crate::command::ViewId, crate::Viewport)>,
    /// a ring capture (`CaptureMode::Ring`): the length it keeps when stopped, its last ticks
    pub ring: Option<crate::Tick>,
}

impl CaptureRun {
    /// What was heard of it so far.
    pub fn heard(&self) -> Heard {
        self.heard.lock().map(|h| h.clone()).unwrap_or_default()
    }
}

/// A capture's progress as a panel shows it: numbers and bars.
#[derive(Clone, Debug, PartialEq)]
pub struct ProgressView {
    pub state: RunState,
    /// None before the device first says how it goes
    pub stage: Option<Stage>,
    pub elapsed_s: f64,
    pub bytes: u64,
    pub of_bytes: Option<u64>,
    /// how far, 0 to 1, when it can be told (bytes of a known total, a stream's time of its duration)
    pub fraction: Option<f64>,
    /// bytes received and not yet put together, the most so far, and the budget they wait within
    pub backlog: u64,
    pub backlog_max: u64,
    pub budget: u64,
    pub losses: usize,
    /// what the waveform drawn while it captures missed (the watcher fell behind): coarser, never slower
    pub live_missed: u64,
}

impl ProgressView {
    /// The backlog's share of its budget, 0 to 1.
    pub fn backlog_fraction(&self) -> f64 {
        (self.backlog as f64 / self.budget.max(1) as f64).clamp(0.0, 1.0)
    }
}

/// What a finished capture gave.
pub struct Captured {
    pub doc: Document,
    pub saved: Option<String>,
    /// why it could not be written to the file asked for (the path, the reason): `doc` is held in memory then
    pub unwritten: Option<(String, String)>,
    /// the recordings taken beside it (`Settings::also`), for the session to show under it
    pub beside: Vec<String>,
}

/// How a device taken at the same time went (`Settings::also`).
#[derive(Clone, Debug, PartialEq)]
pub struct Beside {
    /// its preset
    pub name: String,
    /// its recording (None: nothing was taken)
    pub path: Option<String>,
    /// what went wrong: nothing taken, data lost, or not laid onto the first's time
    pub why: Option<String>,
}

#[allow(clippy::large_enum_variant)] // a few in the queue at most
#[derive(Clone)]
enum TaskWhat {
    List,
    Open {
        source: String,
        owner: String,
    },
    Capture {
        run: u64,
        /// the recording's name until saved (`capture_name`)
        name: String,
        source: String,
        req: Box<Request>,
        save_to: Option<String>,
        owner: String,
        ctl: Ctl,
        /// the recording's entries the form gives (`plan::entry_files`), and the same as values for the document
        extras: Vec<(String, Vec<u8>)>,
        view: (Option<Value>, Option<crate::plan::Conditions>),
        /// put together as a file's bytes (the web: its engine reads bytes)
        as_bytes: bool,
        /// the devices taken at the same time, each by its preset's name
        others: Vec<(String, Job)>,
    },
}

#[allow(clippy::large_enum_variant)] // a capture's recording beside a listing: one at a time, never kept
enum TaskOut {
    Listed(Result<wireskein_capture::source::Listed, String>),
    Opened(Result<DeviceInfo, String>),
    Captured(Result<Captured, String>, Vec<Beside>),
}

/// Blocking work with a device, for the frontend to run on a thread of its own and give back.
pub struct CaptureTask {
    pub id: u64,
    what: TaskWhat,
    registry: Arc<Registry>,
    out: Option<TaskOut>,
}

impl CaptureTask {
    pub fn kind(&self) -> TaskKind {
        match self.what {
            TaskWhat::List => TaskKind::List,
            TaskWhat::Open { .. } => TaskKind::Open,
            TaskWhat::Capture { .. } => TaskKind::Capture,
        }
    }

    /// The device it is of (None: a listing).
    pub fn source(&self) -> Option<&str> {
        match &self.what {
            TaskWhat::List => None,
            TaskWhat::Open { source, .. } | TaskWhat::Capture { source, .. } => Some(source),
        }
    }

    /// The same task, not run: kept by a frontend whose call of `run` may never come back (the web's, whose module
    /// stops where it panics), to be given to the session in its place once it has failed (`fail`).
    pub fn twin(&self) -> CaptureTask {
        CaptureTask {
            id: self.id,
            what: self.what.clone(),
            registry: self.registry.clone(),
            out: None,
        }
    }

    /// Ended in `why`, whatever it was doing.
    pub fn fail(&mut self, why: String) {
        self.out = Some(match self.what {
            TaskWhat::List => TaskOut::Listed(Err(why)),
            TaskWhat::Open { .. } => TaskOut::Opened(Err(why)),
            TaskWhat::Capture { .. } => TaskOut::Captured(Err(why), vec![]),
        });
    }

    /// Its work, to the end (it blocks: a capture lasts as long as asked, or until stopped).
    pub fn run(&mut self) {
        if self.out.is_some() {
            return;
        }
        let reg = &*self.registry;
        self.out = Some(match &self.what {
            TaskWhat::List => TaskOut::Listed(reg.list(None).map_err(|e| e.to_string())),
            TaskWhat::Open { source, owner } => TaskOut::Opened(open_device(reg, source, owner)),
            TaskWhat::Capture {
                run: _,
                name,
                source,
                req,
                save_to,
                owner,
                ctl,
                extras,
                view,
                as_bytes,
                others,
            } => {
                let save_to = save_to.as_deref();
                let (got, told) = reported(|| take(reg, source, req, owner, ctl, others), |r| r.0.as_mut().err());
                let kept = got.and_then(|got| kept(got, name, source, req, save_to, extras, *as_bytes));
                let written = kept.as_ref().is_ok_and(|c| c.unwritten.is_none());
                let beside = laid(others, told, save_to.filter(|_| written));
                let kept = kept.map(|mut c| {
                    // what the form asked: the analysis's hints and the pass conditions, as the file keeps them
                    c.doc.view_hints = view.0.clone();
                    c.doc.view_conditions = view.1;
                    c.beside = beside.iter().filter_map(|b| b.path.clone()).collect();
                    c
                });
                TaskOut::Captured(kept, beside)
            }
        });
    }
}

fn open_device(reg: &Registry, source: &str, owner: &str) -> Result<DeviceInfo, String> {
    reported(|| opened(reg, source, owner), |r| r.as_mut().err())
}

/// What `work` ends in, a device asked something in it: where one failed, a report of what was said to it is kept, and
/// what it ended in says where.
fn reported<T>(work: impl FnOnce() -> T, why: impl FnOnce(&mut T) -> Option<&mut String>) -> T {
    use wireskein_capture::report;
    let _ = report::begin("app", &[], None);
    let mut got = work();
    let trouble = why(&mut got);
    if let Some(t) = &trouble {
        report::trouble(t);
    }
    let said = report::end();
    if let Some(t) = trouble {
        said.iter().for_each(|l| *t += &format!("\n{l}"));
    }
    got
}

fn opened(reg: &Registry, source: &str, owner: &str) -> Result<DeviceInfo, String> {
    let mut dev = reg.open(source, &Open::new(owner)).map_err(|e| e.to_string())?;
    let caps = dev.caps();
    let facts = dev.facts();
    let hold = dev.hold();
    let closed = dev.close();
    let caps = caps.map_err(|e| e.to_string())?;
    closed.map_err(|e| e.to_string())?;
    Ok(DeviceInfo {
        source: source.into(),
        facts,
        caps,
        hold,
    })
}

/// One capture taken, and with it `others`' (each written to its file): how they went.
fn take(
    reg: &Registry,
    source: &str,
    req: &Request,
    owner: &str,
    ctl: &Ctl,
    others: &[(String, Job)],
) -> (Result<Acquired, String>, Vec<Told>) {
    let how = Open::new(owner);
    if others.is_empty() {
        return (reg.capture(source, req, &how, ctl).map_err(|e| e.to_string()), vec![]);
    }
    let first = Job {
        source: source.into(),
        req: req.clone(),
        // (written by `kept`)
        out: Default::default(),
        note: None,
        extras: vec![],
    };
    let jobs = others.iter().map(|(_, j)| j.clone()).collect();
    match reg.capture_beside(first, ctl, jobs, &how) {
        Ok((got, told)) => (got.map_err(|e| e.to_string()), told),
        Err(e) => (Err(e.to_string()), vec![]),
    }
}

/// How the devices taken beside a capture went, their recordings laid onto it (`to`: where it was written).
fn laid(others: &[(String, Job)], told: Vec<Told>, to: Option<&str>) -> Vec<Beside> {
    let one = |((name, j), t): (&(String, Job), Told)| {
        let mut why: Vec<String> = vec![];
        if t.failed {
            why.extend(t.lines.into_iter().filter(|(err, _)| *err).map(|(_, l)| l));
        }
        if t.written
            && let Some(to) = to
            && let Err(e) = wireskein_capture::together::onto(&j.out, std::path::Path::new(to))
        {
            why.push(e);
        }
        Beside {
            name: name.clone(),
            path: t.written.then(|| j.out.to_string_lossy().into_owned()),
            why: (!why.is_empty()).then(|| why.join("; ")),
        }
    };
    others.iter().zip(told).map(one).collect()
}

/// A capture put together as a recording (in memory, or written to `save_to` with the form's entries `extras`;
/// `as_bytes`: in memory as a WireSkein file's bytes), the device's files on disk removed.
fn kept(
    got: Acquired,
    title: &str,
    source: &str,
    req: &Request,
    save_to: Option<&str>,
    extras: &[(String, Vec<u8>)],
    as_bytes: bool,
) -> Result<Captured, String> {
    let mut extra = Map::new();
    extra.insert("source".into(), json!(source));
    extra.insert("requested_rate".into(), json!(req.rate_hz));
    let cap = wireskein_capture::to_capture_spending(&got, &extra).map_err(|e| e.to_string());
    if let Some(d) = &got.temp_dir {
        let _ = std::fs::remove_dir_all(d);
    }
    let cap = cap?;
    let title = title.to_string();
    match save_to {
        Some(path) => {
            #[cfg(feature = "native")]
            {
                let p = std::path::PathBuf::from(path);
                // (its id is the file's: another recording's alignment names it)
                let mut cap = cap;
                cap.id.get_or_insert_with(wireskein_io::write::new_id);
                if let Err(e) = wireskein_io::write::write(&p, &cap, extras) {
                    // (what was taken is not lost with it: kept in memory, to be saved elsewhere)
                    let doc = Document::from_capture(cap.clone(), &title, Source::Memory(Arc::new(cap)), 0, &[], &[])?;
                    return Ok(Captured {
                        doc,
                        saved: None,
                        unwritten: Some((path.into(), e)),
                        beside: vec![],
                    });
                }
                let name = p.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or(title);
                let doc = Document::from_capture(cap, &name, Source::Path(p), 0, &[], &[])?;
                Ok(Captured {
                    doc,
                    saved: Some(path.into()),
                    unwritten: None,
                    beside: vec![],
                })
            }
            #[cfg(not(feature = "native"))]
            {
                let _ = path;
                Err("a capture is written to a file by the native app".into())
            }
        }
        None if as_bytes => {
            let mut out = std::io::Cursor::new(vec![]);
            wireskein_io::write::write_wireskein_to(&mut out, &cap, extras)?;
            let mut doc = Document::from_bytes(&title, Arc::new(out.into_inner()), 0)?;
            // not saved yet: kept in memory until the user saves it (a download)
            doc.markers.dirty = true;
            Ok(Captured {
                doc,
                saved: None,
                unwritten: None,
                beside: vec![],
            })
        }
        None => {
            let doc = Document::from_capture(cap.clone(), &title, Source::Memory(Arc::new(cap)), 0, &[], &[])?;
            Ok(Captured {
                doc,
                saved: None,
                unwritten: None,
                beside: vec![],
            })
        }
    }
}

/// The path a capture is written to where `path` is asked for: another capture's file is never written over, the next
/// free name taken (`run.wireskein`, `run-2.wireskein`, ...).
fn free(path: &str) -> String {
    let p = std::path::Path::new(path);
    if path.is_empty() || !p.exists() {
        return path.into();
    }
    let part = |s: Option<&std::ffi::OsStr>| s.map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
    let (stem, ext) = (part(p.file_stem()), part(p.extension()));
    let ext = if ext.is_empty() { ext } else { format!(".{ext}") };
    (2..)
        .map(|n| p.with_file_name(format!("{stem}-{n}{ext}")))
        .find(|p| !p.exists())
        .map_or_else(|| path.into(), |p| p.to_string_lossy().into_owned())
}

/// Captures started in this app so far (the number in their recordings' names, `capture_name`): one count for
/// every session and tab of the app, so that no two recordings of a run of the app share a name.
static CAPTURES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Captures started in this app so far: what a frontend with a process or a worker for each tab (the web) carries
/// from one to another (`captures_seen`).
pub fn captures() -> u64 {
    CAPTURES.load(std::sync::atomic::Ordering::Relaxed)
}

/// `n` captures were started in the app so far, some in other workers of it: the next is numbered after them.
pub fn captures_seen(n: u64) {
    CAPTURES.fetch_max(n, std::sync::atomic::Ordering::Relaxed);
}

/// The name a capture's recording is given until it is saved, the same in every frontend (egui, the web): its
/// source as a file's name and the capture's number in the app, from 1 - `demo:buses` → `demo-buses-1.wireskein`,
/// `oep:oep://3c8a` → `oep-3c8a-2.wireskein` (the address's query and a `KIND://` of its own left out). A file's
/// name, as a saved recording's tab shows its file's: what a save offers, and what the web downloads.
pub fn capture_name(source: &str, n: u64) -> String {
    let source = source.split('?').next().unwrap_or_default();
    let (kind, address) = source.split_once(':').unwrap_or(("", source));
    let address = address.strip_prefix(&format!("{kind}://")).unwrap_or(address);
    let mut base = String::new();
    for c in format!("{kind}-{address}").chars() {
        if c.is_ascii_alphanumeric() || c == '_' || c == '.' {
            base.push(c);
        } else if !base.ends_with('-') {
            base.push('-');
        }
    }
    let base = base.trim_matches(|c| c == '-' || c == '.');
    format!("{}-{n}.wireskein", if base.is_empty() { "capture" } else { base })
}

/// The lines taken when a device is opened the first time and nothing is given: its first so many (all of a smaller
/// one).
pub const FIRST_LINES: usize = 8;
/// A device's first `n` lines (its `of` lines at most to choose from): of one that streams only some of its lines, the
/// first of those (its fast inputs); of one that does not take the first `n` together, the first of a set it does; all
/// of them asked for, all.
fn first_lines(c: &wireskein_capture::driver::Caps, of: usize, n: usize) -> Vec<String> {
    let fast = c.stream.as_ref().map_or(&[][..], |s| &s.lines[..]);
    if n < of && fast.len() >= n {
        return fast.iter().take(n).cloned().collect();
    }
    let logic: Vec<String> = c.lines.iter().filter(|l| !l.analog).map(|l| l.id.clone()).collect();
    let first = &logic[..n.min(logic.len())];
    if n < of
        && let Some(m) = c.modes.first()
        && c.apart(*m, first.iter().map(|l| l.as_str())).is_some()
        && let Some(set) = c.together(*m).iter().find(|s| s.len() >= n)
    {
        return set.iter().take(n).cloned().collect();
    }
    first.to_vec()
}
/// An analog line's trigger until its volts are given.
const TRIGGER_VOLTS: f64 = 1.65;

impl Settings {
    /// The device's channels as they are counted and taken many at a time: its logic lines, or of a device with none
    /// its analog ones.
    pub fn main_lines(&self) -> &[LineChoice] {
        if self.lines.is_empty() {
            &self.analog
        } else {
            &self.lines
        }
    }
    fn main_lines_mut(&mut self) -> &mut [LineChoice] {
        if self.lines.is_empty() {
            &mut self.analog
        } else {
            &mut self.lines
        }
    }
}

/// Rates of 1, 2 and 5 steps from 1 kHz up to `max` (and `max` itself).
pub fn rate_steps(max: u64) -> Vec<u64> {
    let mut out = vec![];
    let mut base = 1_000u64;
    'o: loop {
        for m in [1, 2, 5] {
            match base.checked_mul(m) {
                Some(r) if r <= max => out.push(r),
                _ => break 'o,
            }
        }
        base = match base.checked_mul(10) {
            Some(b) => b,
            None => break,
        };
    }
    if max > 0 && out.last() != Some(&max) {
        out.push(max);
    }
    out
}

/// The request a form makes for a device of these caps (None: not opened: the request's own checks only), or the
/// first problem with it: the form's own checks (a line chosen, names given and different, the buses to measure,
/// a rate and a length, the trigger on a line taken), then the device's (`Caps::check_field`, the reason on its
/// field). The capture panel's check, and `wireskein-rs capture --preset`'s request.
pub fn request_of(s: &Settings, caps: Option<&Caps>, lang: Lang) -> Result<Request, Problem> {
    let p = |field: Field, key: &str| Problem {
        field,
        text: tr(key, lang).into(),
    };
    if s.source.trim().is_empty() {
        return Err(p(Field::Device, "cap.open_first"));
    }
    let on: Vec<&LineChoice> = s.lines.iter().filter(|l| l.on).collect();
    let aon: Vec<&LineChoice> = s.analog.iter().filter(|l| l.on).collect();
    if on.is_empty() && aon.is_empty() {
        return Err(p(Field::Lines, "cap.no_lines"));
    }
    let mut names: Vec<&str> = on.iter().chain(aon.iter()).map(|l| l.name.trim()).collect();
    if names.iter().any(|n| n.is_empty()) {
        return Err(p(Field::Lines, "cap.empty_name"));
    }
    names.sort();
    if names.windows(2).any(|w| w[0] == w[1]) {
        return Err(p(Field::Lines, "cap.same_name"));
    }
    if let Some(text) = crate::plan::problem(s, lang) {
        return Err(Problem {
            field: Field::Buses,
            text,
        });
    }
    if s.rate_hz == 0 {
        return Err(p(Field::Rate, "cap.no_rate"));
    }
    let samples = s.length.samples(s.rate_hz);
    let soft = s.soft.as_ref().filter(|_| s.mode == CaptureMode::Stream);
    // a stream may run until it is stopped (a software trigger's: or its count)
    if samples == 0 && s.mode != CaptureMode::Stream {
        return Err(p(Field::Length, "cap.no_length"));
    }
    let name_of = |id: &str| on.iter().find(|l| l.id == id).map(|l| l.name.trim().to_string());
    let analog_name = |id: &str| aon.iter().find(|l| l.id == id).map(|l| l.name.trim().to_string());
    let mut req = Request::new(
        on.iter().map(|l| (l.name.trim().to_string(), l.id.clone())).collect(),
        s.rate_hz,
        samples,
    );
    req.mode = s.mode.mode();
    req.on_loss_stop = s.on_loss_stop;
    match s.mode {
        CaptureMode::Stream => {
            req.samples = 0;
            let until = soft.is_none().then_some(wireskein_capture::soft::UNTIL_STOPPED_S);
            req.duration_s = Some(s.length.seconds(s.rate_hz)).filter(|d| *d > 0.0).or(until);
        }
        CaptureMode::Ring => {
            // until stopped, the last `length` kept: one window at the stream's end
            use wireskein_capture::soft::{Condition, Len, RING_BYTES, SoftTrigger};
            req.samples = 0;
            req.duration_s = None;
            let mut t = SoftTrigger::new(Condition::End);
            t.pre = Len::Samples(samples);
            t.post = Len::Samples(1);
            t.count = Some(1);
            // the ring holds the length asked (twice over: the gate keeps half its bound for the pretrigger),
            // and a margin for the pieces in flight
            let bytes = samples.saturating_mul(on.len().max(1) as u64).div_ceil(8);
            t.ring_bytes = Some(bytes.saturating_mul(2).saturating_add(4 << 20).max(RING_BYTES));
            req.soft_trigger = Some(t);
        }
        CaptureMode::Repeat => req.segments = Some(s.segments),
        // (its length by itself: what the device keeps of it is what was wanted)
        CaptureMode::OneShot => req.fill = s.how != How::Hand,
    }
    req.analog = aon
        .iter()
        .map(|l| (l.name.trim().to_string(), l.id.clone(), None))
        .collect();
    if let Some(t) = &s.trigger
        && !s.mode.streams()
    {
        // on a logic line, or on an analog line at a voltage
        let name = match analog_name(&t.line) {
            Some(n) => {
                req.trigger_volts = Some(s.trigger_volts.ok_or_else(|| p(Field::Trigger, "cap.trigger_volts"))?);
                n
            }
            // (the external input: the device says whether it has one, and whether it takes volts)
            None if t.line == EXTERNAL && !s.lines.iter().any(|l| l.id == EXTERNAL) => {
                req.trigger_volts = s.trigger_volts;
                EXTERNAL.into()
            }
            None => name_of(&t.line).ok_or_else(|| p(Field::Trigger, "cap.trigger_off"))?,
        };
        req.trigger = Some((name, t.kind.clone()));
        if s.pretrigger > 0 {
            req.pretrigger = Some(s.pretrigger);
        }
    } else if s.pretrigger > 0 && !s.mode.streams() {
        return Err(p(Field::Pretrigger, "cap.pretrigger_alone"));
    }
    if let Some(f) = soft {
        use wireskein_capture::soft::{Len, SoftTrigger};
        let len = |l: Length| match l {
            Length::Samples(n) => Len::Samples(n),
            Length::Seconds(x) => Len::Seconds(x),
        };
        let mut t = SoftTrigger::parse(&f.what.spec()).map_err(|text| Problem {
            field: Field::Trigger,
            text,
        })?;
        t.pre = len(f.pre);
        t.post = len(f.post);
        t.count = (f.count > 0).then_some(f.count);
        req.soft_trigger = Some(t);
    }
    for r in &s.reductions {
        let name = name_of(&r.line).ok_or_else(|| p(Field::Reductions, "cap.reduction_off"))?;
        req.resolution.push((name, (r.kind.clone(), r.every)));
    }
    req.threshold_v = s.threshold_v;
    for (key, v) in &s.options {
        req.set_option(key, v).map_err(|r| Problem {
            field: Field::Options,
            text: r.reason,
        })?;
    }
    if s.mode.streams() && !s.save_to.trim().is_empty() {
        // a stream's lines are put together beside where it is written (as `wireskein capture` does)
        let full = std::path::Path::new(s.save_to.trim());
        req.spool_dir = full
            .parent()
            .filter(|d| !d.as_os_str().is_empty())
            .map(|d| d.to_path_buf());
    }
    let checked = match caps {
        Some(c) => c.check_field(&req),
        None => req.check_field(),
    };
    checked.map_err(|r| {
        // a setting's reason goes on the settings when it names one the form set
        let field = match Field::of(r.field) {
            f if s.options.keys().any(|k| r.reason.starts_with(k.as_str())) => {
                let _ = f;
                Field::Options
            }
            f => f,
        };
        Problem { field, text: r.reason }
    })?;
    Ok(req)
}

/// The capture panel's model.
pub struct CaptureModel {
    registry: Arc<Registry>,
    /// who holds a device while it captures (an OEP lease's owner)
    pub owner: String,
    /// the devices seen at the last listing
    pub devices: Vec<Found>,
    /// the kinds that could not look, with why
    pub failures: Vec<(String, String)>,
    /// a listing was given back at least once
    pub listed: bool,
    /// the device opened for the form (None: none yet, or it could not be opened: `open_error`)
    pub device: Option<DeviceInfo>,
    pub open_error: Option<String>,
    /// the form
    pub settings: Settings,
    /// the problem the last `Start` was refused for
    pub refused: Option<Problem>,
    pub presets: Vec<Preset>,
    /// the settings of the last capture started (`RepeatLast`)
    pub last: Option<Settings>,
    /// the capture running, or the last one
    pub run: Option<CaptureRun>,
    /// the capture running's growing recording
    pub live: Option<LiveState>,
    /// the growing recording of a capture just started, for the session to open
    pub(crate) live_doc: Option<Document>,
    /// the growing recording of a capture that ended (for the session: kept or let go)
    pub(crate) ended: Option<LiveState>,
    pending: VecDeque<CaptureTask>,
    /// tasks taken by the frontend and not yet given back
    out: Vec<(u64, TaskKind)>,
    next: u64,
    /// the capture's settings were shown (`CaptureCmd::Shown`): F5 starts; before, it shows them
    pub shown: bool,
    /// each device opened so far, by its source: its logic lines and its fastest rate (the start screen's and the
    /// device list's numbers where its listing does not say them: an OEP probe says neither until opened, a sigrok
    /// device no rate). The frontend keeps them between runs (`CaptureCmd::SetKnown`), so a device opened once shows
    /// its numbers from then on, before it is opened again.
    pub known: std::collections::BTreeMap<String, KnownDevice>,
    /// the device of the form kept from last time is opened once a listing finds it (a frontend restoring its
    /// settings sets this)
    pub open_last: bool,
    /// the capture is started once the device of the form is open (`StartFrom`; the session starts it:
    /// `Session::finish_capture_task`)
    pub(crate) start_wanted: bool,
    /// counted up each time a capture asked for could not start (`Session::capture_blocked` says why): a frontend
    /// that sees it change shows the setting to put right
    pub nudge: u32,
    /// a capture's recording put together as a file's bytes (the web: its engine reads bytes)
    pub as_bytes: bool,
    /// when the devices were last listed (the frontend's clock, seconds): `relist`
    last_list: Option<f64>,
    /// the room a stream is given (None: this computer's disk and memory, `wireskein_capture::room`)
    pub room: Option<Arc<dyn Fn() -> wireskein_capture::room::Room + Send + Sync>>,
}

/// What a device was found to be when it was last opened, kept by its source (`CaptureModel::known`): its logic
/// lines and its fastest rate (with one line, streaming or into its memory, whichever is faster), and the captures
/// that lost data on it, which the rate chosen by itself stays under (`rate::Lost`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct KnownDevice {
    pub channels: usize,
    pub max_rate_hz: Option<u64>,
    pub lost: Vec<crate::rate::Lost>,
}

/// The most devices kept in `CaptureModel::known` (the ones opened last kept).
pub const KNOWN_MAX: usize = 64;

/// The start screen lists the devices again this often (seconds), so that one plugged in shows at once.
pub const RELIST_S: f64 = 3.0;

impl Default for CaptureModel {
    fn default() -> Self {
        CaptureModel {
            registry: Arc::new(Registry::new()),
            owner: "wireskein-view".into(),
            devices: vec![],
            failures: vec![],
            listed: false,
            device: None,
            open_error: None,
            settings: Settings::default(),
            refused: None,
            presets: vec![],
            last: None,
            run: None,
            live: None,
            live_doc: None,
            ended: None,
            pending: VecDeque::new(),
            out: vec![],
            next: 0,
            shown: false,
            known: Default::default(),
            open_last: false,
            start_wanted: false,
            nudge: 0,
            as_bytes: false,
            last_list: None,
            room: None,
        }
    }
}

impl CaptureModel {
    /// The kinds of device it knows (the frontend's registry).
    pub fn set_registry(&mut self, r: Registry) {
        self.registry = Arc::new(r);
        self.devices.clear();
        self.failures.clear();
        self.listed = false;
    }
    /// The kinds it knows, by name.
    pub fn kinds(&self) -> Vec<&'static str> {
        self.registry.kinds()
    }
    /// Why nothing can be captured here (None: it can): no kind of device known; in a browser, that capturing needs
    /// the native app (no driver runs there yet).
    pub fn unavailable(&self, lang: Lang) -> Option<&'static str> {
        if !self.registry.drivers().is_empty() {
            return None;
        }
        Some(if cfg!(target_arch = "wasm32") {
            tr("cap.native_only", lang)
        } else {
            tr("cap.no_kinds", lang)
        })
    }
    /// Whether a task is queued or out (a frontend draws again while so).
    pub fn busy(&self) -> bool {
        !self.pending.is_empty() || !self.out.is_empty()
    }
    /// Whether a task of this kind is queued or out.
    pub fn busy_with(&self, k: TaskKind) -> bool {
        self.pending.iter().any(|t| t.kind() == k) || self.out.iter().any(|(_, x)| *x == k)
    }
    /// Whether a capture is queued or running.
    pub fn capturing(&self) -> bool {
        self.run
            .as_ref()
            .is_some_and(|r| matches!(r.state, RunState::Queued | RunState::Running))
    }

    /// Whether "trigger now" (`ForceTrigger`) is there to ask: a capture running with a trigger it waits for - a
    /// software trigger, or a device's own where the device can take its samples at once (`force_trigger` in its
    /// caps' extra).
    pub fn can_force(&self) -> bool {
        let Some(r) = self.run.as_ref().filter(|_| self.capturing()) else {
            return false;
        };
        r.settings.soft.is_some() && r.settings.mode == CaptureMode::Stream
            || r.settings.trigger.is_some()
                && !r.settings.mode.streams()
                && self
                    .device
                    .as_ref()
                    .is_some_and(|d| d.caps.extra.get("force_trigger") == Some(&Value::Bool(true)))
    }

    fn queue(&mut self, what: TaskWhat) -> u64 {
        self.next += 1;
        self.pending.push_back(CaptureTask {
            id: self.next,
            what,
            registry: self.registry.clone(),
            out: None,
        });
        self.next
    }

    /// The kind of the next task queued (None: none).
    pub fn next_task(&self) -> Option<TaskKind> {
        self.pending.front().map(|t| t.kind())
    }

    /// The device the next task is of (None: a listing, or none queued).
    pub fn next_source(&self) -> Option<&str> {
        self.pending.front()?.source()
    }

    /// The next task, for the frontend's thread.
    pub fn take_task(&mut self) -> Option<CaptureTask> {
        let t = self.pending.pop_front()?;
        self.out.push((t.id, t.kind()));
        if let TaskWhat::Capture { run, .. } = t.what
            && let Some(r) = self.run.as_mut().filter(|r| r.id == run)
        {
            r.state = RunState::Running;
        }
        Some(t)
    }

    /// The device of the form, if the one opened is it.
    fn device_for(&self, source: &str) -> Option<&DeviceInfo> {
        self.device.as_ref().filter(|d| d.source == source)
    }

    /// The trigger's mark on a line (its device id): none where the trigger is on another line, of another sort, or
    /// there is none.
    pub fn trigger_mark(&self, line: &str) -> TrigMark {
        self.settings
            .trigger
            .as_ref()
            .filter(|t| t.line == line)
            .and_then(|t| TrigMark::of_kind(&t.kind))
            .unwrap_or_default()
    }

    /// The marks a line can be given on this device as it is set: `TrigMark::None` first, then those of its trigger
    /// kinds; empty where it has no trigger (or none in this mode), or no device is open.
    pub fn trigger_marks(&self, lang: Lang) -> Vec<TrigMark> {
        if self.device_for(&self.settings.source).is_none() {
            return vec![];
        }
        let kinds = self.form(lang).triggers;
        let mut v: Vec<TrigMark> = TrigMark::ALL[1..]
            .iter()
            .copied()
            .filter(|m| kinds.iter().any(|k| TrigMark::of_kind(k) == Some(*m)))
            .collect();
        if !v.is_empty() {
            v.insert(0, TrigMark::None);
        }
        v
    }

    /// What the form offers for the device opened and the settings as they are, and what is wrong.
    pub fn form(&self, lang: Lang) -> FormView {
        let s = &self.settings;
        let stream = s.mode.streams();
        let Some(d) = self.device_for(&s.source) else {
            return FormView {
                rates: rate_steps(200_000_000),
                rate_free: true,
                rate_max: None,
                rate_top: None,
                modes: CaptureMode::ALL.to_vec(),
                triggers: vec![],
                pretrigger: false,
                max_samples: None,
                thresholds: Thresholds::Fixed,
                reductions: vec![],
                firmware: vec![],
                analog: vec![],
                analog_triggers: vec![],
                external: None,
                options: vec![],
                soft: false,
                problem: Some(Problem {
                    field: Field::Device,
                    text: tr("cap.open_first", lang).into(),
                }),
            };
        };
        let c = &d.caps;
        let n = crate::rate::count(s, c);
        let trigger = s.trigger.is_some() && !stream;
        let rate_top = c.max_rate(n, stream);
        let min = c.min_rate(s.mode.mode());
        let mut rates = if c.rates.is_empty() {
            rate_steps(rate_top.unwrap_or(0))
        } else {
            c.rates.clone()
        };
        rates.retain(|r| *r >= min && rate_top.is_none_or(|m| *r <= m));
        let memory = c.memory.as_ref().filter(|_| !stream);
        FormView {
            rates,
            rate_free: c.rates.is_empty(),
            rate_max: c.ceiling(s.mode.mode(), n, trigger),
            rate_top,
            modes: CaptureMode::ALL
                .into_iter()
                .filter(|m| c.modes.contains(&m.mode()) && (*m != CaptureMode::Ring || c.stream.is_some()))
                .collect(),
            // (by itself, a trigger chosen makes it a one-shot)
            triggers: if stream && s.how == How::Hand {
                vec![]
            } else {
                c.triggers.clone()
            },
            pretrigger: !stream && c.pretrigger(),
            max_samples: memory.and_then(|m| m.part_samples(s.mode.mode(), n, trigger, s.rate_hz, s.part_count())),
            thresholds: c.thresholds.clone(),
            reductions: c.reductions.clone(),
            firmware: c.firmware.clone(),
            analog: c.lines.iter().filter(|l| l.analog).map(|l| l.id.clone()).collect(),
            analog_triggers: if stream || !c.lines.iter().any(|l| l.analog) {
                vec![]
            } else {
                wireskein_capture::request::ANALOG_TRIGGERS
                    .iter()
                    .map(|s| s.to_string())
                    .collect()
            },
            external: c.external.filter(|_| !stream || s.how != How::Hand),
            options: c.options.clone(),
            soft: s.mode == CaptureMode::Stream && c.stream.is_some(),
            problem: self.check(lang).err(),
        }
    }

    /// The request the form makes, or the first problem with it (the form's own checks, then the device's).
    pub fn check(&self, lang: Lang) -> Result<Request, Problem> {
        request_of(
            &self.settings,
            self.device_for(&self.settings.source).map(|d| &d.caps),
            lang,
        )
        .and_then(|r| {
            let to = self.settings.save_to.trim();
            // (said now, not when an hour's wait for a trigger is over)
            let dir = std::path::Path::new(to).parent();
            if cfg!(feature = "native") && dir.is_some_and(|d| !d.as_os_str().is_empty() && !d.is_dir()) {
                return Err(Problem {
                    field: Field::SaveTo,
                    text: format!("{}: {to}", tr("cap.no_dir", lang)),
                });
            }
            self.others(lang, to).map(|_| r)
        })
    }

    /// The devices taken at the same time (`Settings::also`), each by its preset's name and as it asks, its file
    /// beside the form's own (`to`); or the first problem with them.
    fn others(&self, lang: Lang, to: &str) -> Result<Vec<(String, Job)>, Problem> {
        let s = &self.settings;
        let mut out: Vec<(String, Job)> = vec![];
        if s.also.is_empty() {
            return Ok(out);
        }
        let first = std::path::Path::new(to);
        let mut taken = vec![first.to_path_buf()];
        for name in &s.also {
            let wrong = |text: &str| Problem {
                field: Field::Also,
                text: format!("{name}: {text}"),
            };
            let Some(p) = self.presets.iter().find(|p| &p.name == name) else {
                return Err(wrong(tr("cap.no_preset", lang)));
            };
            let source = &p.settings.source;
            if *source == s.source || out.iter().any(|(_, j)| j.source == *source) {
                return Err(wrong(tr("cap.also_same", lang)));
            }
            let req = request_of(&p.settings, None, lang).map_err(|e| wrong(&e.text))?;
            let file = wireskein_capture::together::beside(first, source, &taken);
            taken.push(file.clone());
            let job = Job {
                source: source.clone(),
                req,
                out: file,
                note: None,
                extras: crate::plan::entry_files(&p.settings),
            };
            out.push((name.clone(), job));
        }
        if to.is_empty() || !wireskein_io::write::writes_wireskein(first) {
            return Err(Problem {
                field: Field::SaveTo,
                text: tr("cap.also_file", lang).into(),
            });
        }
        Ok(out)
    }

    /// The form fitted to a device's caps: lines by its ids (names and choices kept for the ids it shares with the
    /// form before), a rate it takes, a mode it has, its trigger kinds, reductions and threshold.
    fn fit(&mut self, d: &DeviceInfo) {
        let c = &d.caps;
        let s = &mut self.settings;
        s.source = d.source.clone();
        let before = std::mem::take(&mut s.lines);
        let shared = before.iter().any(|b| c.lines.iter().any(|l| l.id == b.id));
        // with buses to measure, the lines they take (turned on below); else the first eight (`FIRST_LINES`)
        let planned = !s.buses.is_empty();
        let first = first_lines(c, usize::MAX, FIRST_LINES);
        s.lines = c
            .lines
            .iter()
            .filter(|l| !l.analog)
            .map(|l| match before.iter().find(|b| b.id == l.id) {
                Some(b) => b.clone(),
                None => LineChoice {
                    id: l.id.clone(),
                    name: l.id.clone(),
                    on: !shared && !planned && first.contains(&l.id),
                },
            })
            .collect();
        crate::plan::fit_pins(s);
        crate::plan::apply_pins(s);
        if !c.modes.is_empty() && !c.modes.contains(&s.mode.mode()) || s.mode == CaptureMode::Ring && c.stream.is_none()
        {
            s.mode = CaptureMode::of(c.modes.first().copied().unwrap_or(Mode::OneShot));
        }
        let max = c.max_rate(crate::rate::count(s, c), s.mode.streams());
        if let Some(m) = max
            && s.rate_hz > m
        {
            s.rate_hz = m;
        }
        if s.rate_hz == 0 {
            s.rate_hz = max.unwrap_or(1_000_000).min(1_000_000);
        }
        if !c.rates.is_empty() && !c.rates.contains(&s.rate_hz) {
            s.rate_hz = c
                .rates
                .iter()
                .copied()
                .filter(|r| *r <= s.rate_hz)
                .max()
                .or_else(|| c.rates.iter().copied().min())
                .unwrap_or(s.rate_hz);
        }
        let before = std::mem::take(&mut s.analog);
        let no_logic = s.lines.is_empty();
        s.analog = c
            .lines
            .iter()
            .filter(|l| l.analog)
            .enumerate()
            .map(|(k, l)| match before.iter().find(|b| b.id == l.id) {
                Some(b) => b.clone(),
                None => LineChoice {
                    id: l.id.clone(),
                    name: l.id.clone(),
                    // (a device of voltages alone: they are its channels)
                    on: no_logic && k < FIRST_LINES,
                },
            })
            .collect();
        let on_analog = |t: &Trigger| s.analog.iter().any(|l| l.id == t.line);
        let analog_kind = |t: &Trigger| wireskein_capture::request::ANALOG_TRIGGERS.contains(&t.kind.as_str());
        // a trigger on a line the device has not (an analog one of another device) goes too
        let on_logic = |t: &Trigger| c.lines.iter().any(|l| !l.analog && l.id == t.line);
        let on_external = |t: &Trigger| t.line == EXTERNAL && !on_logic(t) && c.external.is_some();
        if s.trigger.as_ref().is_some_and(|t| {
            if on_external(t) {
                !EXTERNAL_TRIGGERS.contains(&t.kind.as_str())
            } else if on_analog(t) {
                !analog_kind(t)
            } else {
                !on_logic(t) || !c.triggers.contains(&t.kind)
            }
        }) {
            s.trigger = None;
        }
        let volts = |t: &Trigger| on_analog(t) || on_external(t) && c.external.is_some_and(|e| e.volts.is_some());
        if !s.trigger.as_ref().is_some_and(volts) {
            s.trigger_volts = None;
        }
        // the settings it declares, in their range (else back to the default)
        s.options
            .retain(|k, v| c.options.iter().any(|o| &o.key == k && o.check(v).is_ok()));
        if !c.pretrigger() {
            s.pretrigger = 0;
        }
        s.reductions.retain(|r| c.reductions.contains(&r.kind));
        if s.threshold_v.is_some() && c.thresholds == Thresholds::Fixed {
            s.threshold_v = None;
        }
        let k = KnownDevice {
            channels: s.main_lines().len(),
            max_rate_hz: c.max_rate(1, false).max(c.max_rate(1, true)),
            lost: self.known.get(&d.source).map(|k| k.lost.clone()).unwrap_or_default(),
        };
        self.known.insert(d.source.clone(), k);
        // (more than a person plugs in: the others than this one let go, in their order)
        while self.known.len() > KNOWN_MAX {
            let Some(other) = self.known.keys().find(|s| **s != d.source).cloned() else {
                break;
            };
            self.known.remove(&other);
        }
        self.refit_rate_with(Some(d));
        self.auto_rate(d);
    }

    /// The rates offered for the device up to its ceiling (none opened: 1-2-5 steps up to 200 MHz), low to high.
    fn offered(&self, d: Option<&DeviceInfo>) -> Vec<u64> {
        match d {
            Some(d) => crate::rate::offered(&self.settings, &d.caps),
            None => rate_steps(200_000_000),
        }
    }

    /// The rate set from what to measure again, when it follows it (`rate_auto`) and a bus has a speed.
    fn refit_rate_with(&mut self, d: Option<&DeviceInfo>) {
        if !self.settings.rate_auto {
            return;
        }
        let offered = self.offered(d);
        if let Some(r) = crate::plan::rate_for(&self.settings, &offered) {
            self.settings.rate_hz = r;
        }
    }

    /// The mode, the rate and the length by themselves (`rate::taking`); by hand, the rate while it is left to the
    /// device, no bus with a speed given (`rate::auto`).
    fn auto_rate(&mut self, d: &DeviceInfo) {
        let s = &mut self.settings;
        if s.how != How::Hand {
            if let Some(t) = crate::rate::taking(s, &d.caps, self.known.get(&d.source), s.how) {
                (s.mode, s.rate_hz, s.length) = (t.mode, t.rate_hz, t.length);
            }
            return;
        }
        let auto = (s.rate_auto && crate::plan::wanted_rate(s).is_none())
            .then(|| crate::rate::auto(s, &d.caps, self.known.get(&d.source)))
            .flatten();
        if let Some(a) = &auto {
            s.rate_hz = a.rate_hz;
        }
    }

    fn refit_rate(&mut self) {
        let d = self.device_for(&self.settings.source).cloned();
        self.refit_rate_with(d.as_ref());
    }

    /// Each bus against the rate set: what it wants, the least it reads at, why it is short (▲).
    pub fn bus_rates(&self, lang: Lang) -> Vec<crate::plan::BusRate> {
        let d = self.device_for(&self.settings.source);
        let s = &self.settings;
        let trigger = s.trigger.is_some() && !s.mode.streams();
        let max = d.and_then(|d| d.caps.ceiling(s.mode.mode(), crate::rate::count(s, &d.caps), trigger));
        crate::plan::bus_rates(&self.settings, max, lang)
    }

    /// The devices listed again when the last listing is `RELIST_S` old (`now`: the frontend's clock, seconds),
    /// none running and no capture going: the start screen calls it each frame, so a device plugged in shows.
    /// True when a listing was queued.
    pub fn relist(&mut self, now: f64) -> bool {
        if self.unavailable(Lang::En).is_some() || self.busy() || self.capturing() {
            return false;
        }
        if self.last_list.is_some_and(|t| now - t < RELIST_S && now >= t) {
            return false;
        }
        self.last_list = Some(now);
        self.queue(TaskWhat::List);
        true
    }

    /// A change of the model. A device's work is queued as a task; the rest changes the form.
    pub fn apply(&mut self, cmd: CaptureCmd, lang: Lang) -> Result<(), String> {
        use CaptureCmd as C;
        let needs_device = matches!(
            cmd,
            C::Refresh | C::OpenDevice(_) | C::Start | C::RepeatLast | C::Demo | C::TryDemo | C::StartFrom(_)
        );
        // what the rate follows: the buses, the lines and the mode (the device's highest with them)
        let refit = matches!(
            cmd,
            C::AddBus { .. }
                | C::RemoveBus(_)
                | C::SetBusSpeed { .. }
                | C::SetBusPin { .. }
                | C::ClearBuses
                | C::SetRateAuto(true)
                | C::SetLine { .. }
                | C::AllLines(_)
                | C::FirstLines(_)
                | C::Forget
                | C::SetMode(_)
                | C::SetLength(_)
                | C::SetSegments(_)
                | C::SetTrigger(_)
                | C::SetTriggerMark { .. }
                | C::SetSoft(_)
                | C::SetHow(_)
        );
        let before = self.settings.clone();
        if needs_device && let Some(why) = self.unavailable(lang) {
            return Err(why.into());
        }
        // a line's mark: the one trigger, by the device's kind of it
        let cmd = match cmd {
            C::SetTriggerMark { line, mark } => {
                self.line(&line)?;
                if mark == TrigMark::None {
                    if self.settings.trigger.as_ref().is_none_or(|t| t.line != line) {
                        return Ok(());
                    }
                    C::SetTrigger(None)
                } else {
                    let kind = self
                        .form(lang)
                        .triggers
                        .into_iter()
                        .find(|k| TrigMark::of_kind(k) == Some(mark))
                        .ok_or_else(|| tr("trig.not_here", lang).to_string())?;
                    C::SetTrigger(Some(Trigger { line, kind }))
                }
            }
            c => c,
        };
        match cmd {
            C::Refresh => {
                if !self.busy_with(TaskKind::List) {
                    self.queue(TaskWhat::List);
                }
            }
            C::OpenDevice(source) => {
                let source = source.trim().to_string();
                wireskein_capture::source::split(&source).map_err(|e| e.to_string())?;
                self.settings.source = source.clone();
                self.open_error = None;
                self.queue(TaskWhat::Open {
                    source,
                    owner: self.owner.clone(),
                });
            }
            C::Set(s) => {
                let was = &self.settings;
                let other = s.source != was.source;
                // the mode, the rate or the length changed in it: set by hand
                let hand = !other
                    && s.how == was.how
                    && s.how != How::Hand
                    && (s.mode, s.rate_hz, s.length) != (was.mode, was.rate_hz, was.length);
                self.settings = s;
                if hand {
                    self.settings.by_hand();
                }
                if (other || self.settings.how != How::Hand)
                    && let Some(d) = self.device_for(&self.settings.source).cloned()
                {
                    self.fit(&d);
                }
            }
            C::SetLine { id, on } => self.line(&id)?.on = on,
            C::NameLine { id, name } => self.line(&id)?.name = name,
            C::AllLines(on) => self.settings.main_lines_mut().iter_mut().for_each(|l| l.on = on),
            C::FirstLines(n) => {
                let first = self
                    .device
                    .as_ref()
                    .map_or(vec![], |d| first_lines(&d.caps, self.settings.lines.len(), n));
                for (k, l) in self.settings.main_lines_mut().iter_mut().enumerate() {
                    l.on = if first.is_empty() { k < n } else { first.contains(&l.id) };
                }
            }
            C::NameByRoles => crate::plan::name_by_roles(&mut self.settings),
            C::Forget => {
                let s = &mut self.settings;
                s.buses.clear();
                s.conditions = Default::default();
                for l in s.lines.iter_mut().chain(s.analog.iter_mut()) {
                    l.name = l.id.clone();
                }
            }
            C::SetRate(r) => {
                self.settings.by_hand();
                self.settings.rate_hz = r;
                self.settings.rate_auto = false;
            }
            C::AddBus { protocol, speed } => {
                crate::plan::add_bus(&mut self.settings, &protocol, speed)?;
            }
            C::RemoveBus(i) => crate::plan::remove_bus(&mut self.settings, i)?,
            C::SetBusSpeed { bus, speed } => {
                self.settings
                    .buses
                    .get_mut(bus)
                    .ok_or(format!("no bus {bus} to measure"))?
                    .speed = speed.filter(|f| *f > 0.0 && f.is_finite());
            }
            C::SetBusPin { bus, role, line } => crate::plan::set_pin(&mut self.settings, bus, &role, line)?,
            C::SetBusName { bus, role, name } => crate::plan::set_name(&mut self.settings, bus, &role, name)?,
            C::ClearBuses => {
                while !self.settings.buses.is_empty() {
                    crate::plan::remove_bus(&mut self.settings, 0)?;
                }
            }
            C::SetRateAuto(on) => {
                if !on {
                    self.settings.by_hand();
                }
                self.settings.rate_auto = on;
            }
            C::SetHow(how) => {
                let s = &mut self.settings;
                if how == How::Hand && s.how != How::Hand {
                    // as they are now: the rate too stays the one shown
                    s.rate_auto = s.how == How::Auto;
                }
                s.how = how;
                if how != How::Hand {
                    s.rate_auto = true;
                }
            }
            C::SetCondition { key, on } => self.settings.conditions.set(&key, on)?,
            C::Shown => {
                self.shown = true;
                if !self.listed && !self.busy_with(TaskKind::List) && self.unavailable(lang).is_none() {
                    self.queue(TaskWhat::List);
                }
            }
            C::Demo => {
                self.shown = true;
                let source = "demo:buses".to_string();
                let s = &mut self.settings;
                // as any device opened the first time: its channels by their own names, no bus given (the analysis
                // finds them)
                s.lines.clear();
                s.analog.clear();
                s.source = source.clone();
                s.buses.clear();
                s.conditions = Default::default();
                s.mode = CaptureMode::OneShot;
                s.length = Length::default();
                s.how = How::Auto;
                s.trigger = None;
                s.soft = None;
                s.rate_auto = true;
                if let Some(d) = self.device_for(&source).cloned() {
                    self.fit(&d);
                } else {
                    self.open_error = None;
                    self.queue(TaskWhat::Open {
                        source,
                        owner: self.owner.clone(),
                    });
                }
            }
            C::SetLength(l) => {
                let s = &mut self.settings;
                // a length asked of a capture that ran until stopped: a one-shot's, unless its memory is too small
                if s.how != How::Hand && s.mode == CaptureMode::Stream && s.soft.is_none() {
                    let d = self.device.as_ref().filter(|d| d.source == s.source);
                    let one = |c: &Caps| {
                        let n = crate::rate::count(s, c);
                        let held = c
                            .memory
                            .as_ref()
                            .and_then(|m| m.part_samples(Mode::OneShot, n, false, s.rate_hz, 1));
                        c.modes.contains(&Mode::OneShot) && held.is_none_or(|h| l.samples(s.rate_hz) <= h)
                    };
                    if d.is_some_and(|d| one(&d.caps)) {
                        s.mode = CaptureMode::OneShot;
                    }
                }
                s.by_hand();
                s.length = l;
            }
            C::SetMode(m) => {
                self.settings.by_hand();
                self.settings.mode = m;
                if m != CaptureMode::Stream && self.settings.length.seconds(self.settings.rate_hz) <= 0.0 {
                    self.settings.length = Length::default();
                }
                if m.streams() && matches!(self.settings.length, Length::Samples(_)) {
                    let secs = self.settings.length.seconds(self.settings.rate_hz);
                    self.settings.length = Length::Seconds(secs);
                }
            }
            C::SetSegments(n) => {
                self.settings.by_hand();
                self.settings.segments = n;
            }
            C::SetTrigger(t) => {
                let of = self.device_for(&self.settings.source);
                let one = of.is_none_or(|d| d.caps.modes.contains(&Mode::OneShot));
                let external = of.and_then(|d| d.caps.external);
                let s = &mut self.settings;
                // a stream starts at once: one that waits is a one-shot
                if t.is_some() && s.mode == CaptureMode::Stream && s.soft.is_none() && one {
                    s.mode = CaptureMode::OneShot;
                    if s.length.seconds(s.rate_hz) <= 0.0 {
                        s.length = Length::default();
                    }
                }
                // on an analog line it is a voltage crossed: the middle of a 3.3 V signal until one is given
                // (the external input, where it takes volts, the same; where it does not, none)
                let to_external = t.as_ref().is_some_and(|t| t.line == EXTERNAL) && external.is_some();
                let volts = if to_external {
                    external.is_some_and(|e| e.volts.is_some())
                } else {
                    t.as_ref().is_some_and(|t| s.analog.iter().any(|l| l.id == t.line))
                };
                if volts && s.trigger_volts.is_none() {
                    s.trigger_volts = Some(TRIGGER_VOLTS);
                } else if to_external && !volts {
                    s.trigger_volts = None;
                }
                s.trigger = t;
            }
            C::SetTriggerMark { .. } => unreachable!("made a SetTrigger above"),
            C::SetPretrigger(n) => self.settings.pretrigger = n,
            C::SetThreshold(v) => self.settings.threshold_v = v,
            C::SetReduction { line, reduction } => {
                self.settings.reductions.retain(|r| r.line != line);
                if let Some((kind, every)) = reduction {
                    self.settings.reductions.push(Reduction { line, kind, every });
                }
            }
            C::SetOnLoss { stop } => self.settings.on_loss_stop = stop,
            C::SetSaveTo(p) => self.settings.save_to = p,
            C::SetAlso(names) => self.settings.also = names,
            C::SetAnalog { id, on } => self.analog_line(&id)?.on = on,
            C::NameAnalog { id, name } => self.analog_line(&id)?.name = name,
            C::SetTriggerVolts(v) => self.settings.trigger_volts = v,
            C::SetSoft(f) => self.settings.soft = f.map(Box::new),
            C::SoftPattern(c) => {
                let order: Vec<String> = self.settings.lines.iter().map(|l| l.name.clone()).collect();
                let f = self.settings.soft.get_or_insert_with(Default::default);
                if !matches!(f.what, SoftWhat::Pattern { .. }) {
                    f.what = SoftWhat::default();
                }
                let SoftWhat::Pattern { pattern, stages } = &mut f.what else {
                    unreachable!()
                };
                soft_pattern(pattern, stages, &order, c)?;
            }
            C::SoftFromPattern => unreachable!("the session takes its pattern search"),
            C::SetOption { key, value } => match value {
                // kept as typed: the form shows its problem (`check`) rather than refusing it here
                Some(v) => {
                    self.settings.options.insert(key, v);
                }
                None => {
                    self.settings.options.remove(&key);
                }
            },
            C::Start => self.start(lang)?,
            C::Stop => self.stop(),
            C::ForceTrigger => {
                if !self.can_force() {
                    return Err(tr("cap.no_force", lang).into());
                }
                if let Some(r) = &self.run {
                    r.ctl.force_trigger();
                }
            }
            C::RepeatLast => {
                self.restore_last(lang)?;
                self.start(lang)?;
            }
            C::TryDemo => {
                self.apply(C::Demo, lang)?;
                if self.device_for(&self.settings.source).is_some() {
                    self.start(lang)?;
                } else {
                    self.start_wanted = true;
                }
            }
            C::StartFrom(h) => {
                let h = *h;
                self.known.extend(h.known);
                self.settings = h.settings;
                self.last = h.last;
                self.shown = true;
                self.refused = None;
                if self.device_for(&self.settings.source).is_some() {
                    self.start(lang)?;
                } else {
                    self.open_error = None;
                    self.start_wanted = true;
                    self.queue(TaskWhat::Open {
                        source: self.settings.source.clone(),
                        owner: self.owner.clone(),
                    });
                }
            }
            C::Save { .. } => unreachable!("the session saves the recording"),
            C::Report { path } => {
                if !self.reports() {
                    return Err(tr("cap.no_report", lang).into());
                }
                #[cfg(feature = "native")]
                wireskein_capture::report::keep("app", std::path::Path::new(&path))?;
                #[cfg(not(feature = "native"))]
                {
                    let _ = path;
                    return Err(tr("msg.native_only", lang).into());
                }
            }
            C::SavePreset(name) => {
                let name = name.trim().to_string();
                if name.is_empty() {
                    return Err(tr("cap.preset_name", lang).into());
                }
                let p = Preset {
                    name: name.clone(),
                    settings: self.settings.clone(),
                };
                match self.presets.iter_mut().find(|p| p.name == name) {
                    Some(x) => *x = p,
                    None => self.presets.push(p),
                }
            }
            C::LoadPreset(name) => {
                let p = self
                    .presets
                    .iter()
                    .find(|p| p.name == name)
                    .ok_or(format!("{}: {name}", tr("cap.no_preset", lang)))?;
                let mut s = p.settings.clone();
                if !cfg!(feature = "native") {
                    // (a browser takes one device, and writes no file)
                    s.also.clear();
                }
                let open = self.device_for(&s.source).is_none() && !s.source.is_empty();
                self.settings = s;
                // its rate as it was kept, whatever is changed after (with buses given it follows them)
                if self.settings.how == How::Hand && crate::plan::wanted_rate(&self.settings).is_none() {
                    self.settings.rate_auto = false;
                }
                if open && self.unavailable(lang).is_none() {
                    self.open_error = None;
                    self.queue(TaskWhat::Open {
                        source: self.settings.source.clone(),
                        owner: self.owner.clone(),
                    });
                }
            }
            C::RemovePreset(name) => {
                self.presets.retain(|p| p.name != name);
                self.settings.also.retain(|n| *n != name);
            }
            C::SetPresets(p) => self.presets = p,
            C::SetKnown(k) => self.known = k,
            C::ExportPresets => unreachable!("the session gives the text back"),
            C::ImportPresets(text) => {
                let got = presets_from_text(&text).map_err(|e| format!("{}: {e}", tr("cap.presets_bad", lang)))?;
                for p in got {
                    match self.presets.iter_mut().find(|x| x.name == p.name) {
                        Some(x) => *x = p,
                        None => self.presets.push(p),
                    }
                }
            }
            C::FollowLive(on) => {
                if let Some(l) = self.live.as_mut() {
                    l.follow = on;
                    l.followed.clear();
                }
            }
        }
        if refit {
            self.refit_rate();
            if let Some(d) = self.device_for(&self.settings.source).cloned() {
                self.auto_rate(&d);
            }
        }
        // the problem a start was refused for stands until the form changes or a start is taken
        if self.settings != before || self.capturing() {
            self.refused = None;
        }
        Ok(())
    }

    fn analog_line(&mut self, id: &str) -> Result<&mut LineChoice, String> {
        self.settings
            .analog
            .iter_mut()
            .find(|l| l.id == id)
            .ok_or(format!("{id}: no such analog line on the device"))
    }

    fn line(&mut self, id: &str) -> Result<&mut LineChoice, String> {
        self.settings
            .lines
            .iter_mut()
            .find(|l| l.id == id)
            .ok_or(format!("{id}: no such line on the device"))
    }

    /// The form put back to the last capture's (`RepeatLast`'s first half).
    pub(crate) fn restore_last(&mut self, lang: Lang) -> Result<(), String> {
        let last = self.last.clone().ok_or(tr("cap.no_last", lang))?;
        self.settings = last;
        // (a rate chosen by itself still is: under one that lost data since)
        if let Some(d) = self.device_for(&self.settings.source).cloned() {
            self.auto_rate(&d);
        }
        Ok(())
    }

    /// What a capture of the form as it stands carries to another tab's session (`CaptureCmd::StartFrom`): from
    /// then on the form is this session's last capture's too.
    pub(crate) fn handoff(&self) -> Handoff {
        Handoff {
            settings: self.settings.clone(),
            last: self.last.clone(),
            known: self.known.clone(),
            rows: vec![],
        }
    }

    fn start(&mut self, lang: Lang) -> Result<(), String> {
        if self.capturing() {
            return Err(tr("cap.running", lang).into());
        }
        let to = free(self.settings.save_to.trim());
        let (req, others) = match self.check(lang).and_then(|r| Ok((r, self.others(lang, &to)?))) {
            Ok(r) => r,
            Err(p) => {
                let text = p.text.clone();
                self.refused = Some(p);
                return Err(text);
            }
        };
        let s = self.settings.clone();
        let save_to = Some(to).filter(|p| !p.is_empty());
        let heard = Arc::new(Mutex::new(Heard::default()));
        let h = heard.clone();
        // what it takes, as it comes: put on a bounded queue (the oldest dropped), never waiting
        let inbox = Arc::new(wireskein_capture::LiveQueue::new(LIVE_INBOX));
        let ib = inbox.clone();
        let ctl = Ctl::new()
            .hearing(move |p| {
                if let Ok(mut h) = h.lock() {
                    h.backlog_max = h.backlog_max.max(p.backlog);
                    h.times += 1;
                    h.last = Some(p.clone());
                }
            })
            .watching(move |l| ib.push(l.clone()));
        let ctl = match &self.room {
            Some(f) => ctl.with_room(Arc::new(f())),
            None => ctl,
        };
        self.next += 1;
        let run = self.next;
        let names: Vec<String> = req.channels.iter().map(|(n, _)| n.clone()).collect();
        let expected = match s.mode {
            CaptureMode::Stream => s
                .length
                .samples(s.rate_hz)
                // (until stopped: a second to begin with)
                .max(if s.soft.is_some() || s.length.samples(s.rate_hz) == 0 {
                    s.rate_hz
                } else {
                    0
                }),
            CaptureMode::Ring => s.length.samples(s.rate_hz),
            CaptureMode::Repeat => req.samples.saturating_mul(s.segments.max(1)),
            CaptureMode::OneShot => req.samples,
        } as crate::Tick;
        let name = capture_name(
            &s.source,
            CAPTURES.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1,
        );
        let title = format!("{name} …");
        let (build, doc) = crate::live::LiveBuild::new(&names, (s.rate_hz as i64, 1), expected, &title, &s.source);
        self.live = Some(LiveState {
            run,
            inbox,
            build,
            follow: true,
            expected,
            followed: vec![],
            ring: (s.mode == CaptureMode::Ring).then_some(expected),
        });
        self.live_doc = Some(doc);
        self.run = Some(CaptureRun {
            id: run,
            settings: s.clone(),
            state: RunState::Queued,
            stopping: false,
            saved: None,
            losses: vec![],
            try_rate: None,
            link_lost: false,
            name: name.clone(),
            beside: vec![],
            heard,
            ctl: ctl.clone(),
        });
        let (hints, conds) = crate::plan::entries(&s);
        self.queue(TaskWhat::Capture {
            run,
            name,
            source: s.source.clone(),
            req: Box::new(req),
            save_to,
            owner: self.owner.clone(),
            ctl,
            extras: crate::plan::entry_files(&s),
            view: (hints, conds.and(Some(s.conditions))),
            as_bytes: self.as_bytes,
            others,
        });
        self.last = Some(s);
        Ok(())
    }

    /// A capture under way that was not told to stop: closing now would lose it.
    pub(crate) fn under_way(&self) -> bool {
        self.capturing() && self.run.as_ref().is_some_and(|r| !r.stopping)
    }

    /// The capture under way stopped, and what it gives when it ends let go.
    pub(crate) fn abandon(&mut self) {
        self.stop();
        self.run = None;
        self.live = None;
    }

    fn stop(&mut self) {
        let Some(r) = self.run.as_mut() else { return };
        if !matches!(r.state, RunState::Queued | RunState::Running) {
            return;
        }
        r.stopping = true;
        r.ctl.stop();
        if r.state == RunState::Queued {
            let id = r.id;
            self.pending
                .retain(|t| !matches!(t.what, TaskWhat::Capture { run, .. } if run == id));
            if let Some(r) = self.run.as_mut() {
                r.state = RunState::Failed("stopped before it began".into());
            }
            self.ended = self.live.take();
        }
    }

    /// A task given back: its result kept; a capture's recording handed back to be opened.
    pub fn finish(&mut self, mut task: CaptureTask) -> Option<Captured> {
        self.out.retain(|(id, _)| *id != task.id);
        task.run();
        match task.out.take()? {
            TaskOut::Listed(r) => {
                self.listed = true;
                match r {
                    Ok((found, failed)) => {
                        self.devices = found;
                        self.failures = failed.into_iter().map(|(k, e)| (k, e.to_string())).collect();
                        // the device of last time, connected: opened for the form
                        let src = self.settings.source.clone();
                        if self.open_last
                            && self.device.is_none()
                            && !self.busy_with(TaskKind::Open)
                            && self.devices.iter().any(|f| f.source == src)
                        {
                            self.open_last = false;
                            self.queue(TaskWhat::Open {
                                source: src,
                                owner: self.owner.clone(),
                            });
                        }
                    }
                    Err(e) => {
                        self.devices.clear();
                        self.failures = vec![(String::new(), e)];
                    }
                }
                None
            }
            TaskOut::Opened(r) => {
                let TaskWhat::Open { source, .. } = &task.what else {
                    return None;
                };
                // an answer for a device the form has left since is dropped
                if *source != self.settings.source {
                    self.start_wanted = false;
                    return None;
                }
                match r {
                    Ok(d) => {
                        self.open_error = None;
                        self.fit(&d);
                        self.device = Some(d);
                    }
                    Err(e) => {
                        self.device = None;
                        self.open_error = Some(e);
                        self.start_wanted = false;
                    }
                }
                None
            }
            TaskOut::Captured(r, beside) => {
                let TaskWhat::Capture { run, .. } = task.what else {
                    return None;
                };
                let cur = self.run.as_mut().filter(|x| x.id == run)?;
                if self.live.as_ref().is_some_and(|l| l.run == run) {
                    self.ended = self.live.take();
                }
                cur.beside = beside;
                match r {
                    Ok(c) => {
                        cur.losses = c.doc.losses.clone();
                        cur.saved = c.saved.clone();
                        // (ended short of its length before the disk or the memory ran out: the rate held)
                        let short = |l: &crate::document::Loss| wireskein_capture::room::is_short(&l.reason);
                        let lost = !c.doc.losses.iter().all(short);
                        cur.state = RunState::Done {
                            lost: c.doc.losses.len(),
                        };
                        cur.link_lost = c.doc.meta.get("ended_by").and_then(|v| v.as_str()) == Some("link");
                        // (a one-shot stopped by the user may be short for that alone)
                        if !cur.link_lost && (!cur.stopping || cur.settings.mode.streams()) {
                            self.went(lost);
                        }
                        Some(c)
                    }
                    Err(e) => {
                        cur.state = RunState::Failed(e);
                        None
                    }
                }
            }
        }
    }

    /// The capture of the form ended, with data lost or not: kept with the device, and the rate chosen by itself set
    /// again (under the one that lost some).
    fn went(&mut self, lost: bool) {
        let Some(run) = self.run.as_mut() else { return };
        let secs = run.heard().last.map_or(0.0, |p| p.elapsed_s);
        let s = &run.settings;
        let Some(d) = self.device.as_ref().filter(|d| d.source == s.source).cloned() else {
            return;
        };
        let known = self.known.entry(d.source.clone()).or_default();
        let before = known.lost.clone();
        known.went(s, &d.caps, lost, secs);
        if lost {
            run.try_rate = crate::rate::auto(s, &d.caps, Some(known))
                .map(|a| a.rate_hz)
                .filter(|r| *r < s.rate_hz);
        }
        if known.lost != before && self.settings.source == d.source {
            self.auto_rate(&d);
        }
    }

    /// Whether there is something to report (`CaptureCmd::Report`): a capture from a device that is one, over.
    pub fn reports(&self) -> bool {
        cfg!(feature = "native")
            && self.run.as_ref().is_some_and(|r| {
                matches!(r.state, RunState::Done { .. } | RunState::Failed(_))
                    && !r.settings.source.starts_with("demo:")
            })
    }

    /// The capture's progress as numbers (None: no capture started).
    pub fn progress(&self) -> Option<ProgressView> {
        let r = self.run.as_ref()?;
        let h = r.heard();
        let last = h.last.as_ref();
        let stage = last.map(|p| p.stage);
        let fraction = match (last, r.settings.mode) {
            (_, _) if matches!(r.state, RunState::Done { .. }) => Some(1.0),
            // until stopped: no end to be a fraction of
            (_, CaptureMode::Ring) => None,
            (Some(p), _) if p.of_bytes.is_some_and(|o| o > 0) => {
                Some((p.bytes as f64 / p.of_bytes.unwrap_or(1) as f64).clamp(0.0, 1.0))
            }
            (Some(p), CaptureMode::Stream) => {
                let d = r.settings.length.seconds(r.settings.rate_hz);
                (d > 0.0).then(|| (p.elapsed_s / d).clamp(0.0, 1.0))
            }
            _ => None,
        };
        Some(ProgressView {
            state: r.state.clone(),
            stage,
            elapsed_s: last.map(|p| p.elapsed_s).unwrap_or(0.0),
            bytes: last.map(|p| p.bytes).unwrap_or(0),
            of_bytes: last.and_then(|p| p.of_bytes),
            fraction,
            backlog: last.map(|p| p.backlog).unwrap_or(0),
            backlog_max: h.backlog_max,
            budget: wireskein_capture::flow::Shape::from_env().budget,
            losses: match r.state {
                RunState::Done { lost } => lost,
                _ => last.map(|p| p.losses).unwrap_or(0),
            },
            live_missed: self
                .live
                .as_ref()
                .filter(|l| l.run == r.id)
                .map(|l| l.build.missed + l.inbox.dropped())
                .unwrap_or(0),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_in_steps_up_to_the_fastest() {
        assert_eq!(rate_steps(10_000), [1_000, 2_000, 5_000, 10_000]);
        assert_eq!(rate_steps(30_000), [1_000, 2_000, 5_000, 10_000, 20_000, 30_000]);
        assert!(rate_steps(0).is_empty());
    }

    #[test]
    fn a_reason_is_put_on_its_field() {
        use wireskein_capture::driver::Field as F;
        assert_eq!(Field::of(F::Rate), Field::Rate);
        assert_eq!(Field::of(F::Reductions), Field::Reductions);
        assert_eq!(Field::of(F::GlitchFilter), Field::Options);
        assert_eq!(Field::of(F::Other), Field::Options);
    }
}
