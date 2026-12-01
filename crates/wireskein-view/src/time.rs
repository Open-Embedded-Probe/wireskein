//! Time as the screen shows it: the time base (where t = 0 is), times and frequencies as text, the ruler's ticks.
//!
//! Ticks are what the recording holds; seconds are ticks / tick_hz. A base moves the zero: the part's start, its
//! trigger (`meta.trigger_tick`), a marker, or the probe's clock (`meta.start_ns`: tick 0 is that many ns after the
//! probe's boot). The format holds no wall-clock time of day (wireskein-format §3.3: `start_ns` and
//! `meta.probe.clock` are monotonic clocks), so the clock base shows the probe's clock.

use crate::Viewport;
use crate::markers::MarkerId;
use serde::{Deserialize, Serialize};

/// Where t = 0 is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum TimeBase {
    /// the part's first tick
    #[default]
    Start,
    /// the part's trigger (`meta.trigger_tick`; the start when there is none)
    Trigger,
    /// a marker's tick
    Marker(MarkerId),
    /// the probe's clock (`meta.start_ns`; the start when it is not known)
    Clock,
}

/// Ticks to seconds as text, under a base.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimeAxis {
    pub tick_hz: f64,
    /// the tick shown as 0 (the clock base: the part's start)
    pub origin: f64,
    /// the clock base: seconds at the origin
    pub offset_s: f64,
}

impl TimeAxis {
    pub fn new(tick_hz: f64) -> Self {
        TimeAxis {
            tick_hz: tick_hz.max(1e-12),
            origin: 0.0,
            offset_s: 0.0,
        }
    }
    /// Seconds at tick t.
    pub fn secs(&self, t: f64) -> f64 {
        (t - self.origin) / self.tick_hz + self.offset_s
    }
    /// A tick at `s` seconds.
    pub fn tick(&self, s: f64) -> f64 {
        (s - self.offset_s) * self.tick_hz + self.origin
    }
    /// The time at tick t as text.
    pub fn label(&self, t: f64) -> String {
        if self.offset_s != 0.0 {
            fmt_clock(self.secs(t))
        } else {
            fmt_time(self.secs(t))
        }
    }
    /// A length of `ticks` as text.
    pub fn duration(&self, ticks: f64) -> String {
        fmt_time(ticks / self.tick_hz)
    }
}

/// Seconds as text in the unit that fits (s, ms, µs, ns).
pub fn fmt_time(s: f64) -> String {
    let a = s.abs();
    if a == 0.0 {
        "0 s".into()
    } else if a >= 1.0 {
        format!("{s:.6} s")
    } else if a >= 1e-3 {
        format!("{:.4} ms", s * 1e3)
    } else if a >= 1e-6 {
        format!("{:.4} µs", s * 1e6)
    } else {
        format!("{:.2} ns", s * 1e9)
    }
}

/// Seconds on a clock (to the ns).
pub fn fmt_clock(s: f64) -> String {
    format!("{s:.9} s")
}

/// A frequency as text (Hz, kHz, MHz).
pub fn fmt_freq(f: f64) -> String {
    if !f.is_finite() {
        "–".into()
    } else if f >= 1e6 {
        format!("{:.4} MHz", f / 1e6)
    } else if f >= 1e3 {
        format!("{:.4} kHz", f / 1e3)
    } else {
        format!("{f:.3} Hz")
    }
}

/// The smallest of 1, 2, 5 × 10^k at least `min`.
pub fn nice_step(min: f64) -> f64 {
    let min = min.max(1e-15);
    let p = 10f64.powf(min.log10().floor());
    for m in [1.0, 2.0, 5.0, 10.0] {
        if p * m >= min * (1.0 - 1e-12) {
            return p * m;
        }
    }
    p * 10.0
}

/// A ruler's label: `s` in the unit of `step`, with the digits the step needs.
pub fn fmt_ruler(s: f64, step: f64) -> String {
    let (div, unit) = if step >= 1.0 {
        (1.0, "s")
    } else if step >= 1e-3 {
        (1e-3, "ms")
    } else if step >= 1e-6 {
        (1e-6, "µs")
    } else {
        (1e-9, "ns")
    };
    let digits = ((div / step).log10().ceil().max(0.0)) as usize;
    format!("{:.*} {unit}", digits, s / div)
}

/// A tick of the ruler.
#[derive(Clone, Debug, PartialEq)]
pub struct RulerTick {
    pub x: f32,
    /// a labelled tick (the others are minor, a fifth of the step)
    pub major: bool,
    pub label: String,
}

/// The ruler of a view: labelled ticks at least `min_px` apart (1, 2, 5 × 10^k seconds), four minor ones between.
pub fn ruler(vp: &Viewport, axis: &TimeAxis, min_px: f32) -> Vec<RulerTick> {
    let mut out = vec![];
    if vp.width <= 0.0 || vp.tpp <= 0.0 {
        return out;
    }
    let s_per_px = vp.tpp / axis.tick_hz;
    let step = nice_step(s_per_px * min_px.max(8.0) as f64);
    let minor = step / 5.0;
    let (s0, s1) = (axis.secs(vp.t0), axis.secs(vp.t1()));
    let mut k = (s0 / minor).floor() as i64;
    let end = (s1 / minor).ceil() as i64;
    while k <= end && out.len() < 4096 {
        let s = k as f64 * minor;
        let x = vp.x_of(axis.tick(s));
        if (0.0..=vp.width).contains(&x) {
            let major = k.rem_euclid(5) == 0;
            let label = if major { fmt_ruler(s, step) } else { String::new() };
            out.push(RulerTick { x, major, label });
        }
        k += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steps_and_labels() {
        assert_eq!(nice_step(0.3), 0.5);
        assert_eq!(nice_step(1.0), 1.0);
        assert_eq!(nice_step(1.2e-6), 2e-6);
        assert_eq!(fmt_time(1.5e-6), "1.5000 µs");
        assert_eq!(fmt_freq(100e3), "100.0000 kHz");
        assert_eq!(fmt_ruler(2e-3, 1e-3), "2 ms");
    }

    #[test]
    fn ruler_ticks_follow_the_base() {
        // 1 MHz ticks, 1000 px over 1000 ticks (1 ms): majors every 100 µs at least 80 px apart
        let vp = Viewport::new(0.0, 1.0, 1000.0);
        let mut axis = TimeAxis::new(1e6);
        let r = ruler(&vp, &axis, 80.0);
        let majors: Vec<_> = r.iter().filter(|t| t.major).collect();
        assert_eq!(majors.first().unwrap().label, "0 µs");
        assert!(majors.len() >= 5);
        // t = 0 at tick 500: the label at x = 500 is 0
        axis.origin = 500.0;
        let r = ruler(&vp, &axis, 80.0);
        let zero = r.iter().find(|t| t.major && (t.x - 500.0).abs() < 0.01).unwrap();
        assert_eq!(zero.label, "0 µs");
        assert!(axis.label(0.0).starts_with('-'));
    }
}
