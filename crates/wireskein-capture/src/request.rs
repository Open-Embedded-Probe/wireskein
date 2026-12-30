//! What to capture (Python's wireskein.sources.Request): the lines by name and the device's id for each, the rate,
//! how many samples or how long, a trigger, the mode (one-shot, repeat, stream), what to do at a loss; the same for
//! every device (a device refuses, with its reason, what it cannot do).

use crate::error::{Error, Result};
use std::path::PathBuf;

pub const REDUCTIONS: [&str; 4] = ["sample", "any_high", "any_low", "change_latch"];
pub const TRIGGERS: [&str; 5] = ["rise", "fall", "both", "high", "low"];
pub const ANALOG_TRIGGERS: [&str; 4] = ["rise", "fall", "high", "low"];
/// The name a trigger has on the input a device keeps for it alone (`Caps::external`): not a channel, not recorded.
pub const EXTERNAL: &str = "EXT";
pub const EXTERNAL_TRIGGERS: [&str; 2] = ["rise", "fall"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    OneShot,
    Stream,
    Repeat,
}

impl Mode {
    pub fn parse(s: &str) -> Result<Mode> {
        Ok(match s {
            "oneshot" => Mode::OneShot,
            "stream" => Mode::Stream,
            "repeat" => Mode::Repeat,
            _ => return Err(Error::Value(format!("mode {s:?}: oneshot, stream or repeat"))),
        })
    }
    pub fn name(&self) -> &'static str {
        match self {
            Mode::OneShot => "oneshot",
            Mode::Stream => "stream",
            Mode::Repeat => "repeat",
        }
    }
}

/// What a stream keeps of what it takes (`--keep`, Python's `keep=`): every line's samples (a recording, the
/// default), or only the tally of what came and what was lost (`losses`: each loss's place, length and cause, the
/// bytes received, the link's and the flow's counts) with nothing written to disk - a check of a probe and its link
/// over a long stream, whose data is not wanted (§91). Room for more ways beside these (some lines only, a check's
/// windows): a device refuses a way it does not take.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Keep {
    #[default]
    All,
    Losses,
}

impl Keep {
    pub fn parse(s: &str) -> Result<Keep> {
        Ok(match s {
            "all" => Keep::All,
            "losses" => Keep::Losses,
            _ => return Err(Error::Value(format!("keep {s:?}: all or losses"))),
        })
    }
    pub fn name(&self) -> &'static str {
        match self {
            Keep::All => "all",
            Keep::Losses => "losses",
        }
    }
}

/// What a reason for refusing a request is about: the field of a form it belongs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Field {
    /// the lines: their names, the device's ids, how many (analog lines too)
    Lines,
    Mode,
    Rate,
    /// how long: samples, a stream's duration, a memory's room
    Length,
    Segments,
    Trigger,
    Pretrigger,
    Threshold,
    /// lines kept reduced over intervals
    Reductions,
    GlitchFilter,
    /// anything else a device refuses
    Other,
}

/// A request refused: the reason (as the CLI says it) and the field it is about.
#[derive(Debug, Clone, PartialEq)]
pub struct Refused {
    pub field: Field,
    pub reason: String,
}

impl Refused {
    pub fn new(field: Field, reason: impl Into<String>) -> Refused {
        Refused {
            field,
            reason: reason.into(),
        }
    }
}

impl Field {
    /// The field a setting (`Caps::options`, by its key) is about.
    pub fn of_option(key: &str) -> Field {
        match key {
            "glitch_filter_ns" => Field::GlitchFilter,
            "analog_rate_hz" | "analog_samples" => Field::Lines,
            "arm_now" | "timeout_s" => Field::Trigger,
            "threshold_v" | "input_hysteresis" => Field::Threshold,
            _ => Field::Other,
        }
    }
}

/// The request's own fields a device may declare as settings (`Caps::options`), by the name `set_option` takes.
pub const OPTION_FIELDS: [&str; 7] = [
    "arm_now",
    "timeout_s",
    "glitch_filter_ns",
    "input_hysteresis",
    "fast",
    "analog_rate_hz",
    "analog_samples",
];

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.reason)
    }
}

impl std::error::Error for Refused {}

impl From<Refused> for Error {
    fn from(r: Refused) -> Error {
        Error::Value(r.reason)
    }
}

/// What to capture.
#[derive(Debug, Clone)]
pub struct Request {
    /// (name to record, the device's channel id)
    pub channels: Vec<(String, String)>,
    pub rate_hz: u64,
    pub samples: u64,
    /// (logic channel, one of TRIGGERS), or (EXTERNAL, one of EXTERNAL_TRIGGERS)
    pub trigger: Option<(String, String)>,
    pub pretrigger: Option<u64>,
    /// trigger_opts arm 0: the trigger looked for at once
    pub arm_now: bool,
    pub timeout_s: f64,
    /// name -> (reduction, D)
    pub resolution: Vec<(String, (String, u64))>,
    pub mode: Mode,
    pub duration_s: Option<f64>,
    pub segments: Option<u64>,
    /// stream: stop at the first loss (else go on to the end)
    pub on_loss_stop: bool,
    /// stream: where its channels are put together on disk while it runs (None: the system's temporary directory)
    pub spool_dir: Option<PathBuf>,
    /// a one-shot of up to `samples`: what the device keeps of them is all that was wanted (no loss)
    pub fill: bool,
    pub glitch_filter_ns: Option<u32>,
    pub input_hysteresis: Option<bool>,
    /// logic lines' threshold in volts, for a device that sets one (None: the device's own)
    pub threshold_v: Option<f64>,
    /// analog: (name to record, the probe's channel name, frontend)
    pub analog: Vec<(String, String, Option<u8>)>,
    /// analog samples a second (None: `rate_hz`) and how many (None: as long as the logic capture)
    pub analog_rate_hz: Option<u64>,
    pub analog_samples: Option<u64>,
    /// a trigger on an analog channel, or on the external input: the volts it crosses or stays beyond
    pub trigger_volts: Option<f64>,
    /// a device on a UART link (an OEP probe's serial port): the rates its link is raised to for reading back - None:
    /// the client's record of this port and device decides; empty: the boot speed
    pub fast: Option<Vec<u32>>,
    /// settings of the device's own (`Caps::options` that are not one of the fields above), by key
    pub options: serde_json::Map<String, serde_json::Value>,
    /// a trigger the host decides, for a stream (`soft`): only the windows around its triggers are kept, each a
    /// part (`layout: "segments"`); the stream's duration then the longest it runs (None: until its count or a stop)
    pub soft_trigger: Option<crate::soft::SoftTrigger>,
    /// what a stream keeps of what it takes (`Keep`: its samples, or only the tally of its losses)
    pub keep: Keep,
}

impl Request {
    /// How long a stream was asked to be, seconds (None: until stopped).
    pub fn duration(&self) -> Option<f64> {
        self.duration_s.filter(|d| *d < crate::soft::UNTIL_STOPPED_S)
    }
    pub fn new(channels: Vec<(String, String)>, rate_hz: u64, samples: u64) -> Request {
        Request {
            channels,
            rate_hz,
            samples,
            trigger: None,
            pretrigger: None,
            arm_now: false,
            timeout_s: 10.0,
            resolution: vec![],
            mode: Mode::OneShot,
            duration_s: None,
            segments: None,
            on_loss_stop: true,
            fill: false,
            spool_dir: None,
            glitch_filter_ns: None,
            input_hysteresis: None,
            threshold_v: None,
            analog: vec![],
            analog_rate_hz: None,
            analog_samples: None,
            trigger_volts: None,
            fast: None,
            options: Default::default(),
            soft_trigger: None,
            keep: Keep::All,
        }
    }

    /// A setting by its key (`Caps::options`): one of the request's own fields (`OPTION_FIELDS`), or one of the
    /// device's own (kept in `options`); `null` sets it back to none (the default). The value's type is checked here,
    /// its range by the device (`Caps::check_field`).
    pub fn set_option(&mut self, key: &str, v: &serde_json::Value) -> std::result::Result<(), Refused> {
        let field = Field::of_option(key);
        let bad = |what: &str| Refused::new(field, format!("{key} {v}: {what}"));
        let null = v.is_null();
        let uint = |v: &serde_json::Value| v.as_u64().ok_or_else(|| bad("a whole number"));
        match key {
            "arm_now" => {
                self.arm_now = if null {
                    false
                } else {
                    v.as_bool().ok_or_else(|| bad("true or false"))?
                }
            }
            "timeout_s" => {
                self.timeout_s = if null {
                    10.0
                } else {
                    v.as_f64().ok_or_else(|| bad("seconds"))?
                }
            }
            "glitch_filter_ns" => {
                self.glitch_filter_ns = if null {
                    None
                } else {
                    Some(u32::try_from(uint(v)?).map_err(|_| bad("too long"))?)
                }
            }
            "input_hysteresis" => {
                self.input_hysteresis = if null {
                    None
                } else {
                    Some(v.as_bool().ok_or_else(|| bad("true or false"))?)
                }
            }
            "fast" => {
                self.fast = if null {
                    None
                } else {
                    let a = v.as_array().ok_or_else(|| bad("a list of rates"))?;
                    Some(
                        a.iter()
                            .map(|x| x.as_u64().and_then(|n| u32::try_from(n).ok()))
                            .collect::<Option<Vec<u32>>>()
                            .ok_or_else(|| bad("a list of rates"))?,
                    )
                }
            }
            "analog_rate_hz" => self.analog_rate_hz = if null { None } else { Some(uint(v)?) },
            "analog_samples" => self.analog_samples = if null { None } else { Some(uint(v)?) },
            _ => {
                if null {
                    self.options.remove(key);
                } else {
                    self.options.insert(key.into(), v.clone());
                }
            }
        }
        Ok(())
    }

    /// A setting's value as `set_option` takes it (None: not set, the default).
    pub fn option_value(&self, key: &str) -> Option<serde_json::Value> {
        use serde_json::json;
        match key {
            "arm_now" => self.arm_now.then_some(json!(true)),
            "timeout_s" => (self.timeout_s != 10.0).then_some(json!(self.timeout_s)),
            "glitch_filter_ns" => self.glitch_filter_ns.map(|x| json!(x)),
            "input_hysteresis" => self.input_hysteresis.map(|x| json!(x)),
            "fast" => self.fast.as_ref().map(|x| json!(x)),
            "analog_rate_hz" => self.analog_rate_hz.map(|x| json!(x)),
            "analog_samples" => self.analog_samples.map(|x| json!(x)),
            _ => self.options.get(key).cloned(),
        }
    }

    pub fn analog_names(&self) -> Vec<&str> {
        self.analog.iter().map(|(n, _, _)| n.as_str()).collect()
    }

    /// Whether its trigger is on the device's external input (a channel of that name is a channel).
    pub fn external(&self) -> bool {
        let mut names = self
            .channels
            .iter()
            .map(|c| &c.0)
            .chain(self.analog.iter().map(|a| &a.0));
        self.trigger.as_ref().is_some_and(|t| t.0 == EXTERNAL) && !names.any(|n| n == EXTERNAL)
    }

    /// acquire.Request's checks: Error::Value with the reason when it is refused.
    pub fn check(&self) -> Result<()> {
        self.check_field().map_err(Error::from)
    }

    /// The same checks, the reason with the field it is about.
    pub fn check_field(&self) -> std::result::Result<(), Refused> {
        let names: Vec<&str> = self.channels.iter().map(|(n, _)| n.as_str()).collect();
        let anames = self.analog_names();
        let given: Vec<&str> = names.iter().chain(anames.iter()).copied().collect();
        if given.is_empty() {
            return Err(Refused::new(
                Field::Lines,
                "no channels to take: name at least one".to_string(),
            ));
        }
        if let Some((_, twice)) = given.iter().enumerate().find(|(i, n)| given[..*i].contains(n)) {
            return Err(Refused::new(
                Field::Lines,
                format!("two channels have the name {twice}: each needs its own"),
            ));
        }
        if let Some((name, kind)) = &self.trigger {
            if anames.contains(&name.as_str()) {
                if !ANALOG_TRIGGERS.contains(&kind.as_str()) || self.trigger_volts.is_none() {
                    return Err(Refused::new(
                        Field::Trigger,
                        format!(
                            "trigger {name}:{kind}: an analog channel takes {} and the volts it crosses or stays beyond \
                         ({name}:fall:2.9)",
                            ANALOG_TRIGGERS.join("/")
                        ),
                    ));
                }
            } else if self.external() {
                if !EXTERNAL_TRIGGERS.contains(&kind.as_str()) {
                    return Err(Refused::new(
                        Field::Trigger,
                        format!(
                            "trigger {name}:{kind}: the external trigger input takes {}",
                            EXTERNAL_TRIGGERS.join("/")
                        ),
                    ));
                }
            } else {
                let wrong = if !names.contains(&name.as_str()) {
                    format!("no channel {name} is captured (those that are: {})", given.join(", "))
                } else if !TRIGGERS.contains(&kind.as_str()) {
                    format!("no such kind (one of {})", TRIGGERS.join(", "))
                } else if self.trigger_volts.is_some() {
                    "volts are for an analog channel only".to_string()
                } else {
                    String::new()
                };
                if !wrong.is_empty() {
                    return Err(Refused::new(Field::Trigger, format!("trigger {name}:{kind}: {wrong}")));
                }
            }
        }
        match self.mode {
            Mode::Repeat if !self.segments.is_some_and(|s| s >= 1) || self.samples == 0 => {
                return Err(Refused::new(
                    Field::Segments,
                    "repeat needs samples and segments (how many acquisitions, 1 or more)",
                ));
            }
            Mode::OneShot | Mode::Stream if self.segments.is_some() => {
                return Err(Refused::new(Field::Segments, "segments is for repeat only"));
            }
            Mode::Stream if !self.duration_s.is_some_and(|d| d > 0.0) && self.soft_trigger.is_none() => {
                return Err(Refused::new(Field::Length, "a stream needs duration_s (how long)"));
            }
            Mode::Stream if self.trigger.is_some() => {
                return Err(Refused::new(Field::Trigger, "a stream is started at once: no trigger"));
            }
            _ => {}
        }
        if let Some(t) = &self.soft_trigger {
            if self.mode != Mode::Stream {
                return Err(Refused::new(
                    Field::Mode,
                    "a software trigger is for a stream (mode stream): the host reads every sample",
                ));
            }
            if self.trigger.is_some() {
                return Err(Refused::new(
                    Field::Trigger,
                    "a software trigger or the device's own, not both",
                ));
            }
            if !self.analog.is_empty() {
                return Err(Refused::new(Field::Lines, "a software trigger: logic lines only"));
            }
            if !self.resolution.is_empty() {
                return Err(Refused::new(
                    Field::Reductions,
                    "a software trigger reads raw lines (no line reduced over intervals)",
                ));
            }
            if self.duration_s.is_some_and(|d| d <= 0.0) {
                return Err(Refused::new(
                    Field::Length,
                    "a duration of more than 0 s (none: until stopped)",
                ));
            }
            t.check(&names, self.rate_hz)?;
        }
        if self.keep == Keep::Losses {
            if self.mode != Mode::Stream {
                return Err(Refused::new(
                    Field::Mode,
                    "keep losses: for a stream (mode stream), which tallies what came and what was lost",
                ));
            }
            if self.soft_trigger.is_some() {
                return Err(Refused::new(
                    Field::Other,
                    "keep losses: no software trigger (nothing is kept to trigger on)",
                ));
            }
            if !self.analog.is_empty() {
                return Err(Refused::new(Field::Lines, "keep losses: logic lines only"));
            }
        }
        if self.glitch_filter_ns == Some(0) {
            return Err(Refused::new(
                Field::GlitchFilter,
                "glitch_filter_ns 0: 1 or more (None: no filter)",
            ));
        }
        for (name, (mode, d)) in &self.resolution {
            if !names.contains(&name.as_str()) || !REDUCTIONS.contains(&mode.as_str()) || *d < 2 {
                return Err(Refused::new(
                    Field::Reductions,
                    format!(
                        "{name}=({mode:?}, {d}): a resolution is for a logic channel captured, (one of {}, 2 or more \
                     samples)",
                        REDUCTIONS.join(", ")
                    ),
                ));
            }
        }
        Ok(())
    }
}
