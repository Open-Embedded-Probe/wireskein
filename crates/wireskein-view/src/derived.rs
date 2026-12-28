//! Lines made from others: a digital line from an analog one by a threshold with hysteresis (Logic 2's MSO and
//! PicoScope's decoding threshold; DSView has none). The definitions are kept in the layout (`Layout::derived`,
//! view/layout.json, wireskein-format §5.5) in the unit the analog line is shown in; the session turns them into
//! the samples' own (`raw`) and the document makes the lines (`Document::set_derived`), put after the recording's
//! own so that analyze, decode, the pattern search, the measurements and CSV read them as any line. They are not
//! part of the recording: a range written as a recording leaves them out.

use crate::Tick;
use crate::analog::AnalogLine;
use serde::{Deserialize, Serialize};

/// A digital line made from an analog one: high once its value rises above `high`, low once it falls below
/// `low` (`low` ≤ `high`; the same: one threshold, no hysteresis).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Derived {
    /// its name (a line of its own: not one of the recording's)
    pub name: String,
    /// the analog line it is made from (its name in the recording)
    pub from: String,
    pub low: f64,
    pub high: f64,
    /// found from the samples when the recording was opened (`auto`), not set by the user
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub auto: bool,
}

/// The digital line an analog line `a` is read as without being asked: the threshold its samples ask for when they
/// are a digital signal's (`wireskein_analysis::analog::auto_threshold`), on its values as shown. None for any other
/// signal.
pub fn auto(a: &AnalogLine) -> Option<Derived> {
    use wireskein_analysis::analog::{LEAST_SWING_V, auto_threshold};
    let least = if a.unit == "V" { LEAST_SWING_V } else { 0.0 };
    let (g, o) = a.map64;
    let (low, high) = auto_threshold(a.values.iter().map(|&v| v as f64 * g + o), least)?;
    Some(Derived {
        name: Derived::default_name(&a.name),
        from: a.name.clone(),
        low,
        high,
        auto: true,
    })
}

impl Derived {
    /// The name a line made from `from` gets when none is given.
    pub fn default_name(from: &str) -> String {
        format!("{from}_d")
    }
    /// Whether it has that name.
    pub fn default_named(&self) -> bool {
        self.name == Derived::default_name(&self.from)
    }
    /// The thresholds as typed back ("1.65", "1.4..1.9").
    pub fn threshold_text(&self) -> String {
        if self.low == self.high {
            format!("{}", self.high)
        } else {
            format!("{}..{}", self.low, self.high)
        }
    }
    /// The same thresholds on the samples as they are, from the values shown (v × gain + offset, gain above 0).
    pub fn raw(&self, gain: f64, offset: f64) -> Derived {
        let f = |v: f64| (v - offset) / gain;
        Derived {
            name: self.name.clone(),
            from: self.from.clone(),
            low: f(self.low),
            high: f(self.high),
            auto: self.auto,
        }
    }
}

/// Thresholds as typed: "1.65" (one, no hysteresis) or "LO..HI" (either order: falls below the lower, rises above
/// the higher); `Some(None)` when empty (no line), None when not so.
pub fn parse_threshold(text: &str) -> Option<Option<(f64, f64)>> {
    let t = text.trim();
    if t.is_empty() {
        return Some(None);
    }
    let num = |x: &str| x.trim().parse::<f64>().ok().filter(|v| v.is_finite());
    let (a, b) = match t.split_once("..") {
        Some((a, b)) => (num(a)?, num(b)?),
        None => {
            let v = num(t)?;
            (v, v)
        }
    };
    Some(Some((a.min(b), a.max(b))))
}

/// A digital line of `n_ticks` ticks from `a`'s samples as they are (`d` in their own values, `Derived::raw`): a
/// change at the tick of the first sample past a threshold (rounded to the nearest tick). It starts high when its
/// first sample is above the middle of the two. Samples that are not numbers leave it as it is. Two changes at one
/// tick (samples closer than a tick) are none.
pub fn threshold_line(a: &AnalogLine, d: &Derived, n_ticks: Tick) -> wireskein_io::Line {
    let mid = (d.low + d.high) / 2.0;
    let mut level: Option<u8> = None;
    let mut initial = 0u8;
    let mut edges: Vec<Tick> = vec![];
    for (i, &v) in a.values.iter().enumerate() {
        if !v.is_finite() {
            continue;
        }
        let v = v as f64;
        let Some(l) = level else {
            let l = (v > mid) as u8;
            level = Some(l);
            initial = l;
            continue;
        };
        let to = if l == 0 && v > d.high {
            1
        } else if l == 1 && v < d.low {
            0
        } else {
            continue;
        };
        level = Some(to);
        let t = (a.t0 + i as f64 * a.dt).round() as Tick;
        if t <= 0 {
            initial = to;
            continue;
        }
        if t >= n_ticks {
            break;
        }
        if edges.last().is_some_and(|&e| e >= t) {
            edges.pop();
        } else {
            edges.push(t);
        }
    }
    wireskein_io::Line {
        name: d.name.clone(),
        initial,
        edges,
        step: 1,
        phase: 0,
        reduction: None,
        acquisition: Default::default(),
    }
}

/// What the voltage of `a` tells beside the bits of `l`, the digital line made of it, and where it moves with the
/// mains.
pub fn volts_of(
    a: &AnalogLine,
    l: &wireskein_io::Line,
    tick_hz: f64,
) -> (
    Option<wireskein_analysis::volts::Facts>,
    Vec<wireskein_analysis::volts::Hum>,
) {
    let (gain, offset) = a.map64;
    let x = wireskein_analysis::volts::Samples {
        n: a.values.len(),
        at: &|i| a.values[i] as f64 * gain + offset,
        t0: a.t0,
        per: a.dt,
    };
    (
        wireskein_analysis::volts::facts(&x, l.initial, &l.edges),
        wireskein_analysis::volts::hums(&l.name, &x, l.initial, &l.edges, tick_hz),
    )
}

/// Where the voltage of `a`, a supply by its name, falls and comes back (none: it is no supply).
pub fn dips_of(a: &AnalogLine) -> Vec<wireskein_analysis::volts::Dip> {
    if a.unit != "V" || !wireskein_analysis::volts::a_supply(&a.name) {
        return vec![];
    }
    let (gain, offset) = a.map64;
    let x = wireskein_analysis::volts::Samples {
        n: a.values.len(),
        at: &|i| a.values[i] as f64 * gain + offset,
        t0: a.t0,
        per: a.dt,
    };
    wireskein_analysis::volts::dips(&a.name, &x)
}

/// The derived lines a job's request carries (`"derived"`: the definitions on the samples as they are), none when
/// it has none.
pub fn of_request(request: &serde_json::Value) -> Vec<Derived> {
    request
        .get("derived")
        .and_then(|v| serde_json::from_value(v.clone()).ok())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thresholds_typed() {
        assert_eq!(parse_threshold(" 1.65 "), Some(Some((1.65, 1.65))));
        assert_eq!(parse_threshold("1.9..1.4"), Some(Some((1.4, 1.9))));
        assert_eq!(parse_threshold(""), Some(None));
        assert_eq!(parse_threshold("high"), None);
    }

    #[test]
    fn a_noisy_square_wave_with_and_without_hysteresis() {
        // 0 / 3.3 V a sample every 10 ticks from tick 5, 0.3 V of ripple either way: one threshold at 0.2 chatters
        // on the low side's ripple, 1.0..2.0 does not
        let mut vals = vec![];
        for k in 0..40 {
            let base = if (k / 10) % 2 == 1 { 3.3 } else { 0.0 };
            let ripple = if k % 2 == 0 { 0.3 } else { -0.3 };
            vals.push(base + ripple);
        }
        let a = AnalogLine::new("A0", "V", 5.0, 10.0, vals);
        let d = Derived {
            name: "A0_d".into(),
            from: "A0".into(),
            low: 1.0,
            high: 2.0,
            auto: false,
        };
        let l = threshold_line(&a, &d, 400);
        assert_eq!((l.initial, &l.edges[..]), (0, &[105, 205, 305][..]));
        let one = Derived {
            low: 0.2,
            high: 0.2,
            ..d.clone()
        };
        let l = threshold_line(&a, &one, 400);
        assert_eq!(l.initial, 1);
        assert!(l.edges.len() > 10, "{:?}", l.edges);
        // past the end: left out
        let l = threshold_line(&a, &d, 300);
        assert_eq!(l.edges, [105, 205]);
        // the raw thresholds of a ×10 probe and 1 V on top
        let r = d.raw(10.0, 1.0);
        assert_eq!((r.low, r.high), (0.0, 0.1));
    }
}
