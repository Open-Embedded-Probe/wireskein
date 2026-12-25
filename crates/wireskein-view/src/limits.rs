//! What the measurements table shows of each line and the pass / fail limits set on it (`Command::Measure`'s
//! `Shown`, `Limit`, `LimitText`; kept with the recording in `view/measures.json`, wireskein-format §5.7).
//!
//! A limit is a minimum, a maximum or both, in the quantity's own unit: seconds for a time, hertz for a
//! frequency, a share (0 to 1) for a duty or the time high, the line's unit for an analog value, a count for the
//! edges. A quantity measured on each pulse or cycle (a period, a high or low width, a duty, an analog rise, fall
//! or period) fails at each one outside its limits: each is a failure one can step through. A quantity of the
//! whole range (the edges, the frequency, the time high, an analog min / max / mean / RMS / peak-to-peak) fails
//! once, over the range (an analog min or max at its sample).

use crate::Tick;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The failures kept (more are counted).
pub const MAX_FAILS: usize = 100_000;

/// A quantity of the measurements table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Quantity {
    /// the edges (a count)
    Edges,
    /// 1 / the mean period (digital), or the crossings of the levels' middle (analog), Hz
    Frequency,
    /// the share of the range a digital line is high
    HighShare,
    /// each period, seconds (digital: rising edge to rising edge; analog: the middle level's crossings going up)
    Period,
    /// each high pulse, each low pulse, seconds
    High,
    Low,
    /// each cycle's high share
    Duty,
    /// an analog line's minimum, maximum, mean, RMS and peak-to-peak, in its unit
    Min,
    Max,
    Mean,
    Rms,
    Pp,
    /// each rise / fall between the two levels, seconds
    Rise,
    Fall,
    /// a bus's value (`busval`): each stretch of a parallel bus, each word of a layer
    Value,
    /// an analog line's RMS about its mean (its σ), in its unit
    AcRms,
    /// an analog line's top and base (the most common value in the upper and the lower half of its range:
    /// `stats::top_base`) and the amplitude between them, in its unit
    Top,
    Base,
    Amplitude,
    /// each high's most above the top, each low's most below the base, as shares of the amplitude
    Overshoot,
    Undershoot,
    /// an item of one's own (`custom`): its value over the range or on each cycle, in its unit
    Custom,
}

/// The unit of a quantity's values and limits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Unit {
    Count,
    Hertz,
    /// 0 to 1 (shown as %)
    Share,
    Seconds,
    /// the analog line's own unit
    Value,
    /// a number (a bus's value: typed in decimal, 0x hex, 0b binary)
    Number,
}

impl Quantity {
    /// A digital line's quantities, in the table's order.
    pub const DIGITAL: [Quantity; 7] = [
        Quantity::Edges,
        Quantity::Frequency,
        Quantity::HighShare,
        Quantity::Period,
        Quantity::High,
        Quantity::Low,
        Quantity::Duty,
    ];
    /// An analog line's quantities, in the table's order.
    pub const ANALOG: [Quantity; 18] = [
        Quantity::Min,
        Quantity::Max,
        Quantity::Mean,
        Quantity::Rms,
        Quantity::AcRms,
        Quantity::Pp,
        Quantity::Top,
        Quantity::Base,
        Quantity::Amplitude,
        Quantity::Frequency,
        Quantity::Period,
        Quantity::High,
        Quantity::Low,
        Quantity::Duty,
        Quantity::Rise,
        Quantity::Fall,
        Quantity::Overshoot,
        Quantity::Undershoot,
    ];
    /// A bus's quantities.
    pub const BUS: [Quantity; 1] = [Quantity::Value];
    /// An item of one's own's quantity.
    pub const CUSTOM: [Quantity; 1] = [Quantity::Custom];
    /// Every quantity.
    pub const ALL: [Quantity; 22] = [
        Quantity::Edges,
        Quantity::Frequency,
        Quantity::HighShare,
        Quantity::Period,
        Quantity::High,
        Quantity::Low,
        Quantity::Duty,
        Quantity::Min,
        Quantity::Max,
        Quantity::Mean,
        Quantity::Rms,
        Quantity::Pp,
        Quantity::Rise,
        Quantity::Fall,
        Quantity::Value,
        Quantity::AcRms,
        Quantity::Top,
        Quantity::Base,
        Quantity::Amplitude,
        Quantity::Overshoot,
        Quantity::Undershoot,
        Quantity::Custom,
    ];
    /// The quantity JSON writes as `key` (`Quantity::key`).
    pub fn of_key(key: &str) -> Option<Quantity> {
        Self::ALL.into_iter().find(|q| q.key() == key)
    }
    /// The quantities of a line (digital or analog).
    pub fn of(analog: bool) -> &'static [Quantity] {
        if analog { &Self::ANALOG } else { &Self::DIGITAL }
    }
    pub fn unit(self) -> Unit {
        match self {
            Quantity::Edges => Unit::Count,
            Quantity::Frequency => Unit::Hertz,
            Quantity::HighShare | Quantity::Duty | Quantity::Overshoot | Quantity::Undershoot => Unit::Share,
            Quantity::Period | Quantity::High | Quantity::Low | Quantity::Rise | Quantity::Fall => Unit::Seconds,
            Quantity::Min
            | Quantity::Max
            | Quantity::Mean
            | Quantity::Rms
            | Quantity::Pp
            | Quantity::AcRms
            | Quantity::Top
            | Quantity::Base
            | Quantity::Amplitude
            | Quantity::Custom => Unit::Value,
            Quantity::Value => Unit::Number,
        }
    }
    /// Its unit as a symbol ("s", "Hz", "" for a count, a share or a number; "" for an analog line's, which the
    /// line has).
    pub fn unit_symbol(self) -> &'static str {
        match self.unit() {
            Unit::Seconds => "s",
            Unit::Hertz => "Hz",
            Unit::Share => "share",
            _ => "",
        }
    }
    /// Measured on each pulse or cycle (each one outside its limits is a failure), or once over the range.
    pub fn each(self) -> bool {
        matches!(
            self,
            Quantity::Period
                | Quantity::High
                | Quantity::Low
                | Quantity::Duty
                | Quantity::Rise
                | Quantity::Fall
                | Quantity::Value
                | Quantity::Overshoot
                | Quantity::Undershoot
        )
    }
    /// The text key of its name (`text::tr`).
    pub fn text_key(self) -> &'static str {
        match self {
            Quantity::Edges => "stats.edges",
            Quantity::Frequency => "stats.frequency",
            Quantity::HighShare => "stats.high_share",
            Quantity::Period => "stats.period",
            Quantity::High => "stats.high",
            Quantity::Low => "stats.low",
            Quantity::Duty => "stats.duty",
            Quantity::Min => "stats.min",
            Quantity::Max => "stats.max",
            Quantity::Mean => "stats.mean",
            Quantity::Rms => "stats.rms",
            Quantity::Pp => "stats.pp",
            Quantity::Rise => "stats.rise",
            Quantity::Fall => "stats.fall",
            Quantity::Value => "stats.value",
            Quantity::AcRms => "stats.ac_rms",
            Quantity::Top => "stats.top",
            Quantity::Base => "stats.base",
            Quantity::Amplitude => "stats.amplitude",
            Quantity::Overshoot => "stats.overshoot",
            Quantity::Undershoot => "stats.undershoot",
            Quantity::Custom => "stats.custom",
        }
    }
    /// Its name as JSON writes it ("high_share").
    pub fn key(self) -> &'static str {
        match self {
            Quantity::Edges => "edges",
            Quantity::Frequency => "frequency",
            Quantity::HighShare => "high_share",
            Quantity::Period => "period",
            Quantity::High => "high",
            Quantity::Low => "low",
            Quantity::Duty => "duty",
            Quantity::Min => "min",
            Quantity::Max => "max",
            Quantity::Mean => "mean",
            Quantity::Rms => "rms",
            Quantity::Pp => "pp",
            Quantity::Rise => "rise",
            Quantity::Fall => "fall",
            Quantity::Value => "value",
            Quantity::AcRms => "ac_rms",
            Quantity::Top => "top",
            Quantity::Base => "base",
            Quantity::Amplitude => "amplitude",
            Quantity::Overshoot => "overshoot",
            Quantity::Undershoot => "undershoot",
            Quantity::Custom => "custom",
        }
    }
}

/// A pass / fail limit: a minimum, a maximum or both, in the quantity's unit (`Unit`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Limit {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
}

impl Limit {
    /// Whether x is within it.
    pub fn holds(&self, x: f64) -> bool {
        self.min.is_none_or(|m| x >= m) && self.max.is_none_or(|m| x <= m)
    }
    pub fn is_empty(&self) -> bool {
        self.min.is_none() && self.max.is_none()
    }
    /// The same limit with its values multiplied (seconds to ticks).
    pub fn scaled(&self, k: f64) -> Limit {
        Limit {
            min: self.min.map(|x| x * k),
            max: self.max.map(|x| x * k),
        }
    }
    /// Checked: numbers, the minimum not above the maximum.
    pub fn check(&self) -> Result<(), String> {
        if self.min.is_some_and(|x| !x.is_finite()) || self.max.is_some_and(|x| !x.is_finite()) {
            return Err("a limit is a number".into());
        }
        if let (Some(a), Some(b)) = (self.min, self.max)
            && a > b
        {
            return Err("the minimum is above the maximum".into());
        }
        Ok(())
    }
}

/// What the table shows of a line and its limits.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct LineSetup {
    /// the quantities shown (None: all of them)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub show: Option<Vec<Quantity>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub limits: BTreeMap<Quantity, Limit>,
    /// an analog line's own levels (None: those of every line, `MeasureSetup::levels`)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub levels: Option<crate::stats::Levels>,
}

impl LineSetup {
    pub fn is_empty(&self) -> bool {
        self.show.is_none() && self.limits.is_empty() && self.levels.is_none()
    }
    pub fn shows(&self, q: Quantity) -> bool {
        self.show.as_ref().is_none_or(|s| s.contains(&q))
    }
}

/// What the table shows of each line and the limits set, by line name (`view/measures.json`'s `lines`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MeasureSetup {
    #[serde(default)]
    pub lines: BTreeMap<String, LineSetup>,
    /// the buses whose value is measured too (`busval`; their rows named as the screen names them)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub buses: Vec<crate::busval::BusSource>,
    /// which bus each place (`BusSource::Words`) of `buses` is, as a file keeps it; none in a session, whose buses
    /// go with the readings (`follow`)
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub claims: Vec<crate::rows::BusAt>,
    /// the analog levels of every line without its own (None: the defaults, 10 % and 90 % of the range)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub levels: Option<crate::stats::Levels>,
    /// the items of one's own (`custom`), in the table's order after the lines; their limits in `lines` by name
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub custom: Vec<crate::custom::Custom>,
}

impl MeasureSetup {
    pub fn line(&self, name: &str) -> Option<&LineSetup> {
        self.lines.get(name)
    }
    pub fn shows(&self, name: &str, q: Quantity) -> bool {
        self.line(name).is_none_or(|l| l.shows(q))
    }
    pub fn limit(&self, name: &str, q: Quantity) -> Option<Limit> {
        self.line(name)?.limits.get(&q).copied()
    }
    /// The line's setup to change (dropped again when it holds nothing: `tidy`).
    pub fn line_mut(&mut self, name: &str) -> &mut LineSetup {
        self.lines.entry(name.to_string()).or_default()
    }
    pub fn tidy(&mut self) {
        self.lines.retain(|_, l| !l.is_empty());
    }
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty() && self.buses.is_empty() && self.levels.is_none() && self.custom.is_empty()
    }
    pub fn custom(&self, name: &str) -> Option<&crate::custom::Custom> {
        self.custom.iter().find(|c| c.name == name)
    }
    /// The levels a line is measured with: its own, else those of every line.
    pub fn levels_of(&self, name: &str) -> crate::stats::Levels {
        self.line(name)
            .and_then(|l| l.levels)
            .or(self.levels)
            .unwrap_or_default()
    }
    /// Whether any limit is set.
    pub fn has_limits(&self) -> bool {
        self.lines.values().any(|l| !l.limits.is_empty())
    }
}

/// A failure of a limit: the line, the quantity, the stretch it is about (a pulse, a cycle, a rise; or the range)
/// and the tick it is shown at, its value in the quantity's unit.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fail {
    pub line: String,
    pub quantity: Quantity,
    pub t0: Tick,
    pub t1: Tick,
    pub at: Tick,
    pub value: f64,
}

/// A limit checked over the range: how many values failed (each pulse's, or the range's one).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Check {
    pub line: String,
    pub quantity: Quantity,
    pub limit: Limit,
    /// values checked and failed
    pub checked: u64,
    pub failed: u64,
}

impl Check {
    pub fn pass(&self) -> bool {
        self.failed == 0
    }
}

/// A value typed for a quantity's limit, in its unit: a number with an SI prefix and the unit or none ("1.5 ms",
/// "20us", "50 kHz", "45 %", "3.3 V", "300m", "1e-3"). A share takes "%" (else 0 to 1); a time takes what
/// `time::parse_secs` takes. Empty: None.
pub fn parse_value(q: Quantity, text: &str) -> Result<Option<f64>, String> {
    let t = text.trim();
    if t.is_empty() {
        return Ok(None);
    }
    let bad = || format!("not a value: {t}");
    match q.unit() {
        Unit::Seconds => crate::time::parse_secs(t, false).map(Some).ok_or_else(bad),
        Unit::Share => {
            if let Some(p) = t.strip_suffix('%') {
                let x: f64 = p.trim().parse().map_err(|_| bad())?;
                Ok(Some(x / 100.0))
            } else {
                t.parse::<f64>().map(Some).map_err(|_| bad())
            }
        }
        Unit::Count => t.parse::<f64>().map(Some).map_err(|_| bad()),
        Unit::Number => crate::busval::parse_u64(t)
            .map(|v| v as f64)
            .or_else(|| t.parse::<f64>().ok())
            .map(Some)
            .ok_or_else(bad),
        Unit::Hertz | Unit::Value => parse_si(t).map(Some).ok_or_else(bad),
    }
}

/// A number with an optional SI prefix and an optional unit after it ("50 kHz", "3.3V", "300 mV", "2.5M", "1e3").
pub fn parse_si(t: &str) -> Option<f64> {
    let t = t.trim().replace('\u{2212}', "-");
    let split = t
        .char_indices()
        .find(|&(i, c)| {
            c.is_alphabetic()
                && !((c == 'e' || c == 'E')
                    && t[i + 1..].starts_with(|d: char| d.is_ascii_digit() || d == '-' || d == '+'))
                || c == 'µ'
                || c == 'μ'
        })
        .map(|(i, _)| i)
        .unwrap_or(t.len());
    let (num, rest) = t.split_at(split);
    let x: f64 = num.trim().parse().ok()?;
    let rest = rest.trim();
    let mut chars = rest.chars();
    let k = match chars.next() {
        None => 1.0,
        Some(c) => {
            let after = chars.as_str();
            // a prefix only when a unit follows it or it stands alone ("m" alone is milli; "Hz", "V" are units)
            let prefix = match c {
                'p' => Some(1e-12),
                'n' => Some(1e-9),
                'u' | 'µ' | 'μ' => Some(1e-6),
                'm' => Some(1e-3),
                'k' | 'K' => Some(1e3),
                'M' => Some(1e6),
                'G' => Some(1e9),
                _ => None,
            };
            match prefix {
                Some(p) if !after.is_empty() || c != 'M' || rest.len() == 1 => p,
                _ => 1.0,
            }
        }
    };
    let v = x * k;
    v.is_finite().then_some(v)
}

/// A limit as text: "≥ a", "≤ b", "a – b" (values as `fmt` writes them).
pub fn limit_text(l: &Limit, fmt: &dyn Fn(f64) -> String) -> String {
    match (l.min, l.max) {
        (Some(a), Some(b)) => format!("{} – {}", fmt(a), fmt(b)),
        (Some(a), None) => format!("≥ {}", fmt(a)),
        (None, Some(b)) => format!("≤ {}", fmt(b)),
        (None, None) => String::new(),
    }
}

/// The limits a pulse scan checks, in ticks (a duty as a share), and the failures it finds.
#[derive(Clone, Debug, Default)]
pub struct PulseChecks {
    pub period: Option<Limit>,
    pub high: Option<Limit>,
    pub low: Option<Limit>,
    pub duty: Option<Limit>,
    /// (quantity, t0, t1, value in ticks or a share)
    pub fails: Vec<(Quantity, Tick, Tick, f64)>,
    /// values checked and failed, by `Quantity::DIGITAL`'s per-pulse ones (period, high, low, duty)
    pub checked: [u64; 4],
    pub failed: [u64; 4],
}

impl PulseChecks {
    pub fn any(&self) -> bool {
        self.period.is_some() || self.high.is_some() || self.low.is_some() || self.duty.is_some()
    }
    fn slot(q: Quantity) -> usize {
        match q {
            Quantity::Period => 0,
            Quantity::High => 1,
            Quantity::Low => 2,
            _ => 3,
        }
    }
    pub fn limit(&self, q: Quantity) -> Option<Limit> {
        match q {
            Quantity::Period => self.period,
            Quantity::High => self.high,
            Quantity::Low => self.low,
            Quantity::Duty => self.duty,
            _ => None,
        }
    }
    /// A value of a pulse or cycle [t0, t1) checked.
    pub fn check(&mut self, q: Quantity, t0: Tick, t1: Tick, x: f64) {
        let Some(l) = self.limit(q) else { return };
        let k = Self::slot(q);
        self.checked[k] += 1;
        if !l.holds(x) {
            self.failed[k] += 1;
            if self.fails.len() < MAX_FAILS {
                self.fails.push((q, t0, t1, x));
            }
        }
    }
    pub fn counts(&self, q: Quantity) -> (u64, u64) {
        let k = Self::slot(q);
        (self.checked[k], self.failed[k])
    }
}

/// The limits an analog scan checks on each cycle (`AnalogChecks::EACH`: times in ticks, shares as they are) and the
/// failures it finds.
#[derive(Clone, Debug, Default)]
pub struct AnalogChecks {
    /// by `EACH`
    pub limits: [Option<Limit>; 8],
    /// (quantity, t0, t1, value in ticks or a share)
    pub fails: Vec<(Quantity, f64, f64, f64)>,
    /// checked and failed, by `EACH`
    pub checked: [u64; 8],
    pub failed: [u64; 8],
}

impl AnalogChecks {
    /// The quantities of an analog line measured on each cycle.
    pub const EACH: [Quantity; 8] = [
        Quantity::Rise,
        Quantity::Fall,
        Quantity::Period,
        Quantity::High,
        Quantity::Low,
        Quantity::Duty,
        Quantity::Overshoot,
        Quantity::Undershoot,
    ];
    fn slot(q: Quantity) -> Option<usize> {
        Self::EACH.iter().position(|&x| x == q)
    }
    pub fn any(&self) -> bool {
        self.limits.iter().any(Option::is_some)
    }
    pub fn limit(&self, q: Quantity) -> Option<Limit> {
        self.limits[Self::slot(q)?]
    }
    /// A time from t0 to t1 checked.
    pub fn check(&mut self, q: Quantity, t0: f64, t1: f64) {
        self.check_value(q, t0, t1, t1 - t0);
    }
    /// A value of the cycle from t0 to t1 checked.
    pub fn check_value(&mut self, q: Quantity, t0: f64, t1: f64, x: f64) {
        let Some(l) = self.limit(q) else { return };
        let Some(k) = Self::slot(q) else { return };
        self.checked[k] += 1;
        if !l.holds(x) {
            self.failed[k] += 1;
            if self.fails.len() < MAX_FAILS {
                self.fails.push((q, t0, t1, x));
            }
        }
    }
    pub fn counts(&self, q: Quantity) -> (u64, u64) {
        Self::slot(q).map_or((0, 0), |k| (self.checked[k], self.failed[k]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_typed() {
        assert_eq!(parse_value(Quantity::Period, "20us").unwrap(), Some(20e-6));
        assert_eq!(parse_value(Quantity::Period, " ").unwrap(), None);
        assert_eq!(parse_value(Quantity::Duty, "45 %").unwrap(), Some(0.45));
        assert_eq!(parse_value(Quantity::Duty, "0.5").unwrap(), Some(0.5));
        assert_eq!(parse_value(Quantity::Frequency, "50 kHz").unwrap(), Some(50e3));
        assert_eq!(parse_value(Quantity::Frequency, "2.5MHz").unwrap(), Some(2.5e6));
        assert_eq!(parse_value(Quantity::Max, "3.3 V").unwrap(), Some(3.3));
        assert!((parse_value(Quantity::Max, "300mV").unwrap().unwrap() - 0.3).abs() < 1e-12);
        assert!((parse_value(Quantity::Max, "300m").unwrap().unwrap() - 0.3).abs() < 1e-12);
        assert_eq!(parse_value(Quantity::Edges, "12").unwrap(), Some(12.0));
        assert_eq!(parse_value(Quantity::Max, "1e-3").unwrap(), Some(1e-3));
        assert!(parse_value(Quantity::Period, "abc").is_err());
        let l = Limit {
            min: Some(1.0),
            max: Some(2.0),
        };
        assert!(l.holds(1.0) && l.holds(2.0) && !l.holds(2.5) && !l.holds(0.5));
        assert!(
            Limit {
                min: Some(3.0),
                max: Some(2.0)
            }
            .check()
            .is_err()
        );
        // the setup as JSON: quantities by name
        let mut s = MeasureSetup::default();
        s.line_mut("clk").limits.insert(Quantity::HighShare, l);
        s.line_mut("clk").show = Some(vec![Quantity::Period]);
        let j = serde_json::to_value(&s).unwrap();
        assert_eq!(j["lines"]["clk"]["limits"]["high_share"]["min"], 1.0);
        assert_eq!(j["lines"]["clk"]["show"][0], "period");
        assert_eq!(serde_json::from_value::<MeasureSetup>(j).unwrap(), s);
    }
}
