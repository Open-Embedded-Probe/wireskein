//! Extension points left open: their shapes are here so the rest of the core is built around them, their work is
//! for later stages (bench/notes/2026-11-25-gui-study.ja.md §18.3).
//!
//! - [`Derived`]: a channel made from others (math on analog channels, a threshold, an FFT later). A derived channel
//!   gives a digital line (an [`EdgeSource`]) or an analog one ([`AnalogLine`]), so it draws, measures and
//!   searches as any other.
//! - [`CaptureForm`]: a device's [`Caps`] (wireskein-capture) as a generic list of fields. The capture panel's
//!   model itself is [`crate::capture`] (stage 3: devices, the form fitted to a device's caps, checks, the capture
//!   as a task, presets); this list stays for a frontend that draws fields without knowing what they are.
//! - [`Comparison`]: two recordings aligned in time (the same test run twice, two probes), to show side by side
//!   and look at their difference.

use crate::Tick;
use crate::analog::AnalogLine;
use crate::digital::EdgeSource;
use crate::document::Document;
use std::sync::Arc;
use wireskein_capture::Caps;

/// What a derived channel gives.
pub enum DerivedOutput {
    Digital(Arc<dyn EdgeSource>),
    Analog(AnalogLine),
}

/// A channel made from others (not implemented yet: no derived channel ships).
pub trait Derived: Send + Sync {
    /// Its name as shown.
    fn name(&self) -> &str;
    /// The channels it reads (their names).
    fn inputs(&self) -> Vec<String>;
    /// Made over a document's part (a job runs it when it is heavy).
    fn derive(&self, doc: &Document) -> Result<DerivedOutput, String>;
}

/// A field of the capture form.
#[derive(Clone, Debug, PartialEq)]
pub enum Field {
    /// lines to take: (id, name, analog), each on or off
    Lines(Vec<(String, String, bool)>),
    /// one of these rates (empty: any up to `max`)
    Rate {
        choices: Vec<u64>,
        max: Option<u64>,
    },
    /// one of these names
    Choice {
        key: String,
        choices: Vec<String>,
    },
    Number {
        key: String,
        min: f64,
        max: f64,
    },
}

/// The fields a device's capabilities give, generically (the lines, rates, modes and triggers; the panel's model is
/// [`crate::capture::CaptureModel`]).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct CaptureForm {
    pub fields: Vec<Field>,
}

impl CaptureForm {
    /// The form of a device's capabilities.
    pub fn from_caps(caps: &Caps) -> CaptureForm {
        let mut fields = vec![Field::Lines(
            caps.lines
                .iter()
                .map(|l| (l.id.clone(), l.id.clone(), l.analog))
                .collect(),
        )];
        fields.push(Field::Rate {
            choices: caps.rates.clone(),
            max: caps.max_rate(1, caps.stream.is_some()),
        });
        if !caps.modes.is_empty() {
            fields.push(Field::Choice {
                key: "mode".into(),
                choices: caps.modes.iter().map(|m| format!("{m:?}")).collect(),
            });
        }
        if !caps.triggers.is_empty() {
            fields.push(Field::Choice {
                key: "trigger".into(),
                choices: caps.triggers.clone(),
            });
        }
        CaptureForm { fields }
    }
}

/// Two recordings aligned in time (not implemented yet): the second's tick t is the first's offset + scale × t.
pub struct Comparison {
    pub left: Document,
    pub right: Document,
    pub offset: Tick,
    pub scale: f64,
}

impl Comparison {
    /// The left's tick at the right's tick t.
    pub fn to_left(&self, t: Tick) -> f64 {
        self.offset as f64 + self.scale * t as f64
    }
}
