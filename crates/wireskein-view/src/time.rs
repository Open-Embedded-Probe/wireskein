//! Time as the screen shows it: the time base (where t = 0 is), times and frequencies as text, the ruler's ticks.
//!
//! Ticks are what the recording holds; seconds are ticks / tick_hz. A base moves the zero: the part's start, its
//! trigger (`meta.trigger_tick`), a marker, the probe's clock (`meta.start_ns`: tick 0 is that many ns after the
//! probe's boot), or the wall clock: a recording whose `meta.probe.clock` reading has the host's `unix_ns`
//! (wireskein-format §3.3) dates its part's tick 0 as unix_ns + (start_ns − uptime_ns), the probe's ns turned into
//! the host's by `rate_ppm` when given ([`crate::document::Document::wall_ns`]). Times of day are shown in UTC.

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
    /// the wall clock (UTC), when the recording's clock reading has the host's `unix_ns`
    Wall,
    /// the start of the range shown (a view narrowed, `Document::shown`; the part's start when it is not)
    Shown,
}

/// Ticks to seconds as text, under a base.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimeAxis {
    pub tick_hz: f64,
    /// the tick shown as 0 (the clock base: the part's start)
    pub origin: f64,
    /// the clock base: seconds at the origin (the wall clock: since the day's midnight, UTC)
    pub offset_s: f64,
    /// the wall clock: the day of the origin (days since 1970-01-01), times shown as times of day
    pub wall_day: Option<i64>,
}

impl TimeAxis {
    pub fn new(tick_hz: f64) -> Self {
        TimeAxis {
            tick_hz: tick_hz.max(1e-12),
            origin: 0.0,
            offset_s: 0.0,
            wall_day: None,
        }
    }
    /// The axis of a wall clock: tick 0 at `unix_ns` (ns since 1970-01-01 UTC).
    pub fn wall(tick_hz: f64, unix_ns: i64) -> Self {
        let day = unix_ns.div_euclid(86_400_000_000_000);
        let mut a = TimeAxis::new(tick_hz);
        a.offset_s = unix_ns.rem_euclid(86_400_000_000_000) as f64 * 1e-9;
        a.wall_day = Some(day);
        a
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
        if self.wall_day.is_some() {
            fmt_day_time(self.secs(t), 9)
        } else if self.offset_s != 0.0 {
            fmt_clock(self.secs(t))
        } else {
            fmt_time_to(self.secs(t), 1.0 / self.tick_hz)
        }
    }
    /// A length of `ticks` as text.
    pub fn duration(&self, ticks: f64) -> String {
        fmt_time_to(ticks / self.tick_hz, 1.0 / self.tick_hz)
    }
}

/// Seconds as text in the unit that fits (s, ms, µs, ns).
pub fn fmt_time(s: f64) -> String {
    fmt_time_to(s, 1e-6)
}

/// The same with the digits that tell one tick (`tick` seconds) from the next, to the ns: two edges a tick apart, far
/// from 0, read apart.
pub fn fmt_time_to(s: f64, tick: f64) -> String {
    let a = s.abs();
    let digits = |unit: f64, least: usize, most: usize| {
        // (1e-8 is eight digits, whatever its logarithm is rounded to)
        ((unit / tick).log10() - 1e-9).ceil().clamp(least as f64, most as f64) as usize
    };
    if a == 0.0 {
        "0 s".into()
    } else if a >= 1.0 {
        format!("{s:.*} s", digits(1.0, 6, 9))
    } else if a >= 1e-3 {
        format!("{:.*} ms", digits(1e-3, 4, 6), s * 1e3)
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

impl TimeAxis {
    /// The date and time of day (UTC) at tick t, when the axis is a wall clock ("2026-12-01 09:30:00.000000000").
    pub fn date_label(&self, t: f64) -> Option<String> {
        let day = self.wall_day?;
        let s = self.secs(t);
        let d = day + s.div_euclid(86_400.0) as i64;
        let (y, m, dd) = civil(d);
        Some(format!("{y:04}-{m:02}-{dd:02} {} UTC", fmt_day_time(s, 9)))
    }
}

/// Days since 1970-01-01 to (year, month, day) (Howard Hinnant's algorithm).
pub fn civil(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + i64::from(m <= 2), m, d)
}

/// Seconds since midnight as a time of day ("09:30:00.000"), `digits` after the second.
pub fn fmt_day_time(s: f64, digits: usize) -> String {
    let s = s.rem_euclid(86_400.0);
    let scale = 10f64.powi(digits as i32);
    let total = (s * scale).round() as i64;
    let whole = total / scale as i64;
    let frac = total % scale as i64;
    let (h, m, sec) = (whole / 3600 % 24, whole / 60 % 60, whole % 60);
    if digits == 0 {
        format!("{h:02}:{m:02}:{sec:02}")
    } else {
        format!("{h:02}:{m:02}:{sec:02}.{frac:0digits$}")
    }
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

/// A bus's speed as text: four significant digits at most, the zeros after them left out ("100 kHz",
/// "99.96 kHz", "1 MHz"): a speed measured over many clocks, not to a tick.
pub fn fmt_speed(f: f64) -> String {
    if !f.is_finite() || f <= 0.0 {
        return "–".into();
    }
    let (v, unit) = if f >= 1e6 {
        (f / 1e6, "MHz")
    } else if f >= 1e3 {
        (f / 1e3, "kHz")
    } else {
        (f, "Hz")
    };
    let decimals = (3 - v.log10().floor() as i32).clamp(0, 3) as usize;
    let mut t = format!("{v:.decimals$}");
    if t.contains('.') {
        t = t.trim_end_matches('0').trim_end_matches('.').to_string();
    }
    format!("{t} {unit}")
}

/// A time typed, in seconds: a number with a unit (s, ms, us / µs, ns, ps; none: seconds; spaces between allowed,
/// as `fmt_time` and the ruler write it), or with `wall`, also a time of day ("09:30:01.25": seconds since midnight,
/// as a wall clock's axis counts them).
pub fn parse_secs(s: &str, wall: bool) -> Option<f64> {
    let s = s.trim().replace('\u{2212}', "-");
    if s.is_empty() {
        return None;
    }
    if wall && s.contains(':') {
        let parts: Vec<&str> = s.split(':').collect();
        if parts.len() > 3 {
            return None;
        }
        let mut v = 0.0;
        for p in &parts {
            let x: f64 = p.trim().parse().ok()?;
            v = v * 60.0 + x;
        }
        return Some(v * 60f64.powi(3 - parts.len() as i32));
    }
    let split = s
        .char_indices()
        .find(|&(i, c)| {
            c.is_alphabetic()
                && !((c == 'e' || c == 'E')
                    && s[i + 1..].starts_with(|d: char| d.is_ascii_digit() || d == '-' || d == '+'))
        })
        .map(|(i, _)| i)
        .unwrap_or(s.len());
    let (num, unit) = s.split_at(split);
    let x: f64 = num.trim().parse().ok()?;
    let div = match unit.trim() {
        "" | "s" | "sec" => 1.0,
        "ms" => 1e3,
        "us" | "µs" | "μs" => 1e6,
        "ns" => 1e9,
        "ps" => 1e12,
        _ => return None,
    };
    let v = x / div;
    v.is_finite().then_some(v)
}

/// A time span typed as `parse_span` reads it: (start, end, width) in seconds, each when given.
pub type Span = (Option<f64>, Option<f64>, Option<f64>);

/// A time span typed: "a..b" (start and end), "a+w" (a start and a width), "w" (a width), "a.." (a start), "..b"
/// (an end); each time as `parse_secs` reads it. (start, end, width) in seconds.
pub fn parse_span(text: &str, wall: bool) -> Result<Span, String> {
    let t = text.trim();
    let bad = || format!("not a time span: {t} (as 1ms..2ms, 1ms+500us, 10us)");
    let one = |s: &str| parse_secs(s, wall).ok_or_else(bad);
    if let Some((a, b)) = t.split_once("..") {
        let (a, b) = (a.trim(), b.trim());
        return match (a.is_empty(), b.is_empty()) {
            (true, true) => Err(bad()),
            (false, true) => Ok((Some(one(a)?), None, None)),
            (true, false) => Ok((None, Some(one(b)?), None)),
            (false, false) => Ok((Some(one(a)?), Some(one(b)?), None)),
        };
    }
    // a '+' that is not an exponent's sign, past the first character
    let plus = t
        .char_indices()
        .skip(1)
        .find(|&(i, c)| c == '+' && !t[..i].ends_with(['e', 'E']))
        .map(|(i, _)| i);
    if let Some(i) = plus {
        return Ok((Some(one(&t[..i])?), None, Some(one(&t[i + 1..])?)));
    }
    Ok((None, None, Some(one(t)?)))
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

/// A ruler's label: `s` in the unit of `step`, or in a larger one where the ruler's numbers would run to five digits
/// (`most`: the furthest from 0 on it: "634.5 µs", not "634500 ns"), with the digits the step needs.
pub fn fmt_ruler(s: f64, step: f64, most: f64) -> String {
    const UNITS: [(f64, &str); 4] = [(1e-9, "ns"), (1e-6, "µs"), (1e-3, "ms"), (1.0, "s")];
    let own = UNITS.iter().rposition(|u| step >= u.0).unwrap_or(0);
    let (div, unit) = UNITS[own..]
        .iter()
        .find(|u| most.abs() / u.0 < 9999.5)
        .copied()
        .unwrap_or(UNITS[3]);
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
    let most = s0.abs().max(s1.abs());
    let mut k = (s0 / minor).floor() as i64;
    let end = (s1 / minor).ceil() as i64;
    while k <= end && out.len() < 4096 {
        let s = k as f64 * minor;
        let x = vp.x_of(axis.tick(s));
        if (0.0..=vp.width).contains(&x) {
            let major = k.rem_euclid(5) == 0;
            let label = match (major, axis.wall_day) {
                (false, _) => String::new(),
                (true, Some(_)) => fmt_day_time(s, (-step.log10()).ceil().max(0.0) as usize),
                (true, None) => fmt_ruler(s, step, most),
            };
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
        // to a tick: 100 MHz, 24 MHz, 1 MHz, a tick a ms, and no finer than the ns
        assert_eq!(fmt_time_to(1.234_567_89, 1e-8), "1.23456789 s");
        assert_eq!(fmt_time_to(12.345_67e-3, 1e-8), "12.34567 ms");
        assert_eq!(fmt_time_to(1.0, 1.0 / 24e6), "1.00000000 s");
        assert_eq!(fmt_time_to(1.5, 1e-6), "1.500000 s");
        assert_eq!(fmt_time_to(0.25, 1e-3), "250.0000 ms");
        assert_eq!(fmt_time_to(2.0, 1e-12), "2.000000000 s");
        let far = TimeAxis::new(100e6);
        assert_ne!(far.label(123_456_789.0), far.label(123_456_790.0));
        assert_eq!(fmt_freq(100e3), "100.0000 kHz");
        assert_eq!(fmt_ruler(2e-3, 1e-3, 2e-3), "2 ms");
        // the step's own unit while its numbers are short, one for the whole ruler
        assert_eq!(fmt_ruler(800e-9, 200e-9, 1.4e-6), "800 ns");
        assert_eq!(fmt_ruler(634.5e-6, 500e-9, 637.5e-6), "634.5 µs");
        assert_eq!(fmt_ruler(-9.98e-6, 20e-9, 12e-6), "-9.98 µs");
        assert_eq!(fmt_ruler(12.345678, 1e-6, 12.4), "12.345678 s");
        assert_eq!(fmt_ruler(20000.0, 1e4, 1e5), "20000 s");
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

    #[test]
    fn wall_clock_times_of_day() {
        // 2026-12-01 09:30:00.5 UTC at tick 0, 1 MHz ticks
        let ns = 1_796_117_400_500_000_000i64;
        let a = TimeAxis::wall(1e6, ns);
        assert_eq!(civil(ns.div_euclid(86_400_000_000_000)), (2026, 12, 1));
        assert_eq!(a.label(0.0), "09:30:00.500000000");
        assert_eq!(a.label(250_000.0), "09:30:00.750000000");
        assert_eq!(a.date_label(0.0).unwrap(), "2026-12-01 09:30:00.500000000 UTC");
        let vp = Viewport::new(0.0, 1000.0, 1000.0); // 1 s across
        let r = ruler(&vp, &a, 80.0);
        let first = r.iter().find(|t| t.major).unwrap();
        assert!(
            first.label.starts_with("09:30:00.") || first.label.starts_with("09:30:01"),
            "{}",
            first.label
        );
        assert_eq!(fmt_day_time(3661.25, 2), "01:01:01.25");
    }
}
