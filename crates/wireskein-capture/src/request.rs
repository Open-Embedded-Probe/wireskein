//! What to capture (Python's wireskein.sources.Request): the lines by name and the device's id for each, the rate,
//! how many samples or how long, a trigger, the mode (one-shot, repeat, stream), what to do at a loss; the same for
//! every device (a device refuses, with its reason, what it cannot do).

use crate::error::{Error, Result};
use std::path::PathBuf;

pub const REDUCTIONS: [&str; 4] = ["sample", "any_high", "any_low", "change_latch"];
pub const TRIGGERS: [&str; 5] = ["high", "low", "rise", "fall", "both"];
pub const ANALOG_TRIGGERS: [&str; 4] = ["high", "low", "rise", "fall"];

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
    /// (logic channel, one of TRIGGERS)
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
    pub glitch_filter_ns: Option<u32>,
    pub input_hysteresis: Option<bool>,
    /// logic lines' threshold in volts, for a device that sets one (None: the device's own)
    pub threshold_v: Option<f64>,
    /// analog: (name to record, the probe's channel name, frontend)
    pub analog: Vec<(String, String, Option<u8>)>,
    /// analog samples a second (None: `rate_hz`) and how many (None: as long as the logic capture)
    pub analog_rate_hz: Option<u64>,
    pub analog_samples: Option<u64>,
    /// a trigger on an analog channel: the volts it crosses or stays beyond
    pub trigger_volts: Option<f64>,
    /// a device on a UART link (an OEP probe's serial port): the rates its link is raised to for reading back - None:
    /// the client's record of this port and device decides; empty: the boot speed
    pub fast: Option<Vec<u32>>,
}

impl Request {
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
            spool_dir: None,
            glitch_filter_ns: None,
            input_hysteresis: None,
            threshold_v: None,
            analog: vec![],
            analog_rate_hz: None,
            analog_samples: None,
            trigger_volts: None,
            fast: None,
        }
    }

    pub fn analog_names(&self) -> Vec<&str> {
        self.analog.iter().map(|(n, _, _)| n.as_str()).collect()
    }

    /// acquire.Request's checks: Error::Value with the reason when it is refused.
    pub fn check(&self) -> Result<()> {
        self.check_field().map_err(Error::from)
    }

    /// The same checks, the reason with the field it is about.
    pub fn check_field(&self) -> std::result::Result<(), Refused> {
        let names: Vec<&str> = self.channels.iter().map(|(n, _)| n.as_str()).collect();
        let anames = self.analog_names();
        let mut all: Vec<&str> = names.iter().chain(anames.iter()).copied().collect();
        let given = all.clone();
        all.sort();
        all.dedup();
        if given.is_empty() || all.len() != given.len() {
            return Err(Refused::new(
                Field::Lines,
                format!("channel names must be given and differ: {given:?}"),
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
            } else if !names.contains(&name.as_str())
                || !TRIGGERS.contains(&kind.as_str())
                || self.trigger_volts.is_some()
            {
                return Err(Refused::new(
                    Field::Trigger,
                    format!(
                        "trigger {name}:{kind}: the channel must be one captured, the kind one of {} (volts only for an \
                     analog channel)",
                        TRIGGERS.join(", ")
                    ),
                ));
            }
        }
        if self.mode == Mode::Repeat
            && !self.analog.is_empty()
            && self.segments.is_some_and(|s| s >= 1)
            && self.samples > 0
        {
            return Err(Refused::new(Field::Lines, "repeat: logic channels only"));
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
            Mode::Stream if !self.duration_s.is_some_and(|d| d > 0.0) => {
                return Err(Refused::new(Field::Length, "a stream needs duration_s (how long)"));
            }
            Mode::Stream if self.trigger.is_some() => {
                return Err(Refused::new(Field::Trigger, "a stream is started at once: no trigger"));
            }
            _ => {}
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
