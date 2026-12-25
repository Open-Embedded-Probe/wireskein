//! The XY panel: one analog line against another over a range (an oscilloscope's XY mode: a Lissajous figure, a
//! component's curve, a phase between two sines). Each sample of the X line in the range (the selection's, the
//! view's while none is selected, or the whole part) with the Y line's sample nearest its time, as shown (the probe
//! and offset applied; a math line too), at most `POINTS_MAX` of them (every k-th sample when there are more: the
//! figure of a periodic signal stays, `XyView::step` says how many). Drawn joined in their order in both apps, on
//! axes from the least to the most of each; in one colour, or from the first point's colour to the last's
//! (`XySet::time_color`, `time_color`) so which way it goes and where a figure drifts shows. Two cursors (A and B,
//! `XySet::cursors`, in the lines' values) read a place each and the difference between them (`XyView::cursor_texts`).
//!
//! Worked out when it is asked for and kept until the lines, their samples or the range change (`Session::xy_view`).

use crate::session::Session;
use crate::stats::{Scope, scope_range};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};

/// The most points drawn (past it, every k-th sample of X).
pub const POINTS_MAX: usize = 4096;

/// The XY panel's settings (`Command::Xy`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct XySet {
    /// the X and Y lines (by name; None: the first analog line, the second)
    pub x: Option<String>,
    pub y: Option<String>,
    pub scope: Scope,
    /// the cursors A and B: an X and a Y value each, as shown (let go when the lines change; swapped with them)
    #[serde(default)]
    pub cursors: [Option<[f64; 2]>; 2],
    /// the points coloured by their time (the first one's colour to the last one's), not in one colour
    #[serde(default)]
    pub time_color: bool,
    /// whether a panel that is told of every change wants it (the web's, while it is shown)
    #[serde(default)]
    pub on: bool,
}

impl Default for XySet {
    fn default() -> Self {
        XySet {
            x: None,
            y: None,
            scope: Scope::Selection,
            cursors: [None, None],
            time_color: false,
            on: false,
        }
    }
}

/// What the XY panel is told to do.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum XyCmd {
    X(Option<String>),
    Y(Option<String>),
    /// X and Y swapped
    Swap,
    Scope(Scope),
    /// cursor A (0) or B (1) put at an X and a Y value, as shown (None: taken away)
    Cursor {
        which: usize,
        at: Option<[f64; 2]>,
    },
    /// cursor A (0) or B (1) put at a place across the plot (u, w from 0 to 1, as `XyView::unit_points`): on the point
    /// nearest it within `CURSOR_SNAP`, else there (a click on the plot, in both apps)
    CursorAt {
        which: usize,
        u: f64,
        w: f64,
    },
    /// the points coloured by their time or in one colour
    TimeColor(bool),
    On(bool),
}

/// How near a point (across the plot, 0 to 1) a cursor put by a click goes onto it.
pub const CURSOR_SNAP: f64 = 0.03;

/// The colours of the points by their time, at even steps from the first point (0) to the last (1): blue, teal,
/// yellow, red (seen on a dark and a light background alike, and in that order without a legend's help).
pub const TIME_COLORS: [[u8; 3]; 4] = [
    [0x4c, 0x6e, 0xf5],
    [0x20, 0xc9, 0x97],
    [0xfa, 0xb0, 0x05],
    [0xfa, 0x52, 0x52],
];

/// A point's colour by its time, `f` from 0 (the first point) to 1 (the last): between `TIME_COLORS`.
pub fn time_color(f: f64) -> [u8; 3] {
    let n = TIME_COLORS.len() - 1;
    let x = f.clamp(0.0, 1.0) * n as f64;
    let i = (x.floor() as usize).min(n - 1);
    let k = x - i as f64;
    let (a, b) = (TIME_COLORS[i], TIME_COLORS[i + 1]);
    [0, 1, 2].map(|c| (a[c] as f64 + (b[c] as f64 - a[c] as f64) * k).round() as u8)
}

/// The points worked out.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct XyView {
    pub x: String,
    pub y: String,
    pub x_unit: String,
    pub y_unit: String,
    /// the X line's samples in the range, and every how many of them a point was taken
    pub n: usize,
    pub step: usize,
    /// each point's X and Y, as shown, in the order of their times
    #[serde(skip)]
    pub points: Vec<(f64, f64)>,
    /// the least and most of X and of Y over the points
    pub x_range: [f64; 2],
    pub y_range: [f64; 2],
    /// the times (in ticks) of the first point and the last
    pub t_range: [f64; 2],
}

impl XyView {
    /// Each point across the plot, 0 to 1 from the least to the most (a line of one value in the middle); Y upward
    /// (0 at the least).
    pub fn unit_points(&self) -> impl Iterator<Item = (f64, f64)> + '_ {
        let u = |v: f64, [lo, hi]: [f64; 2]| if hi > lo { (v - lo) / (hi - lo) } else { 0.5 };
        self.points
            .iter()
            .map(move |&(x, y)| (u(x, self.x_range), u(y, self.y_range)))
    }
    /// A value of X and Y across the plot, as `unit_points` (outside 0 to 1 when outside the points' ranges).
    pub fn unit_of(&self, (x, y): (f64, f64)) -> (f64, f64) {
        let u = |v: f64, [lo, hi]: [f64; 2]| if hi > lo { (v - lo) / (hi - lo) } else { 0.5 };
        (u(x, self.x_range), u(y, self.y_range))
    }

    /// The values of X and Y at a place across the plot (`unit_of` turned round).
    pub fn value_of(&self, (u, w): (f64, f64)) -> (f64, f64) {
        let v = |f: f64, [lo, hi]: [f64; 2]| if hi > lo { lo + f * (hi - lo) } else { lo };
        (v(u, self.x_range), v(w, self.y_range))
    }

    /// The cursors read: "A: X …, Y …" for each one put, then, with both, "ΔX …, ΔY …" and the slope between them
    /// ("ΔY/ΔX …", in Y's unit over X's; left out where ΔX is 0).
    pub fn cursor_texts(&self, cursors: &[Option<[f64; 2]>; 2]) -> Vec<String> {
        let f = crate::stats::fmt_value;
        let mut out = vec![];
        for (name, c) in ["A", "B"].iter().zip(cursors) {
            if let Some([x, y]) = c {
                out.push(format!("{name}: {}", self.point_text((*x, *y))));
            }
        }
        if let [Some([x0, y0]), Some([x1, y1])] = cursors {
            let (dx, dy) = (x1 - x0, y1 - y0);
            let mut t = format!("ΔX {}, ΔY {}", f(dx, &self.x_unit), f(dy, &self.y_unit));
            if dx != 0.0 {
                let unit = match (self.x_unit.as_str(), self.y_unit.as_str()) {
                    (a, b) if a == b => String::new(),
                    ("", b) => b.to_string(),
                    (a, b) => format!("{b}/{a}"),
                };
                t += &format!(", ΔY/ΔX {}", f(dy / dx, &unit));
            }
            out.push(t);
        }
        out
    }

    /// The first point's and the last point's times as text (`tick_hz`: the recording's ticks a second), from the
    /// start of the recording.
    pub fn time_texts(&self, tick_hz: f64) -> [String; 2] {
        self.t_range.map(|t| crate::time::fmt_time(t / tick_hz))
    }

    /// The X and Y lines' ranges as text ("A0: -1.0000 V … 1.0000 V").
    pub fn range_texts(&self) -> [String; 2] {
        let f = crate::stats::fmt_value;
        [
            (&self.x, &self.x_unit, self.x_range),
            (&self.y, &self.y_unit, self.y_range),
        ]
        .map(|(n, u, [lo, hi])| format!("{n}: {} … {}", f(lo, u), f(hi, u)))
    }
    /// A point as text ("A0 0.5000 V, A1 -200.0000 mV").
    pub fn point_text(&self, (x, y): (f64, f64)) -> String {
        let f = crate::stats::fmt_value;
        format!("{} {}, {} {}", self.x, f(x, &self.x_unit), self.y, f(y, &self.y_unit))
    }
    /// The point nearest (u, v) across the plot (as `unit_points`), if it is within `within` of it: its index in
    /// `points` and where it is across the plot.
    pub fn nearest(&self, u: f64, v: f64, within: f64) -> Option<(usize, (f64, f64))> {
        self.unit_points()
            .enumerate()
            .map(|(i, (a, b))| ((a - u).hypot(b - v), i, (a, b)))
            .filter(|(d, _, _)| *d <= within)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, i, at)| (i, at))
    }
}

/// A line as `xy_of` reads it: its name and unit, the tick of its sample 0 and the ticks a sample, how many samples,
/// and sample k as shown.
pub struct Samples<'a> {
    pub name: &'a str,
    pub unit: &'a str,
    pub t0: f64,
    pub dt: f64,
    pub len: usize,
    pub value: &'a dyn Fn(usize) -> f64,
}

/// `x` against `y`: X's samples `k0..k1`, each with Y's sample nearest its time (left out where Y has none), every
/// `step`-th when there are more than `POINTS_MAX`.
pub fn xy_of(x: &Samples, y: &Samples, k0: usize, k1: usize) -> XyView {
    let k1 = k1.min(x.len);
    let n = k1.saturating_sub(k0);
    let step = n.div_ceil(POINTS_MAX).max(1);
    let mut points = Vec::with_capacity(n / step + 1);
    let mut t_range = [f64::NAN; 2];
    let mut k = k0;
    while k < k1 {
        let t = x.t0 + k as f64 * x.dt;
        let j = ((t - y.t0) / y.dt).round();
        if j >= 0.0 && (j as usize) < y.len {
            let at = ((x.value)(k), (y.value)(j as usize));
            // (a sample without a value makes no point)
            if at.0.is_finite() && at.1.is_finite() {
                points.push(at);
                if points.len() == 1 {
                    t_range[0] = t;
                }
                t_range[1] = t;
            }
        }
        k += step;
    }
    let span = |f: fn(&(f64, f64)) -> f64| {
        let lo = points.iter().map(f).fold(f64::INFINITY, f64::min);
        let hi = points.iter().map(f).fold(f64::NEG_INFINITY, f64::max);
        if lo.is_finite() { [lo, hi] } else { [0.0, 0.0] }
    };
    let (x_range, y_range) = (span(|p| p.0), span(|p| p.1));
    XyView {
        x: x.name.into(),
        y: y.name.into(),
        x_unit: x.unit.into(),
        y_unit: y.unit.into(),
        n,
        step,
        points,
        x_range,
        y_range,
        t_range,
    }
}

/// What the points were worked out from.
#[derive(Clone, Debug, PartialEq)]
struct Key {
    lines: (u64, u64),
    x: String,
    y: String,
    maps: [(u64, u64); 2],
    range: (i64, i64),
}

/// The last points worked out, kept until what they were made from changes.
#[derive(Default)]
pub struct Cache(Mutex<Option<(Key, Arc<XyView>)>>);

// ---------------------------------------------------------------------------------------------------------------
// the session's side

impl Session {
    /// The XY panel's X and Y lines: the ones chosen while they are there, else the first analog line and the second
    /// (the first other than X).
    pub fn xy_lines(&self) -> (Option<&crate::analog::AnalogLine>, Option<&crate::analog::AnalogLine>) {
        let Some(d) = self.doc.as_ref() else {
            return (None, None);
        };
        // a line chosen that is no longer there (a math line let go, another recording): as if none was chosen
        // and one not chosen not the other one
        let by = |n: &Option<String>| n.as_ref().and_then(|n| d.analog.iter().find(|a| &a.name == n));
        let other =
            |o: Option<&crate::analog::AnalogLine>| d.analog.iter().find(move |a| o.is_none_or(|o| o.name != a.name));
        let x = by(&self.xy.x).or_else(|| other(by(&self.xy.y)));
        let y = by(&self.xy.y).or_else(|| other(x));
        (x, y)
    }

    /// The XY panel's points (None: not two analog lines, or none of X's samples in the range); worked out again
    /// only when what they are made from changes.
    pub fn xy_view(&self) -> Option<Arc<XyView>> {
        let d = self.doc.as_ref()?;
        let (Some(x), Some(y)) = self.xy_lines() else {
            return None;
        };
        let (t0, t1) = scope_range(self, self.xy.scope).or_else(|| match self.xy.scope {
            Scope::Selection => scope_range(self, Scope::View),
            _ => None,
        })?;
        if x.values.is_empty() || y.values.is_empty() || x.dt <= 0.0 || y.dt <= 0.0 {
            return None;
        }
        let n = x.values.len();
        let k = |t: i64| (((t as f64 - x.t0) / x.dt).ceil().max(0.0) as usize).min(n);
        let (k0, k1) = (k(t0), k(t1));
        if k1 <= k0 {
            return None;
        }
        let key = Key {
            lines: d.lines_id(),
            x: x.name.clone(),
            y: y.name.clone(),
            maps: [x.map64, y.map64].map(|(g, o)| (g.to_bits(), o.to_bits())),
            range: (k0 as i64, k1 as i64),
        };
        let mut g = self.xy_cache.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((k, v)) = g.as_ref()
            && *k == key
        {
            return Some(v.clone());
        }
        let shown = |a: &crate::analog::AnalogLine, i: usize| a.values[i] as f64 * a.map64.0 + a.map64.1;
        let (xv, yv) = (|i: usize| shown(x, i), |i: usize| shown(y, i));
        fn of<'a>(a: &'a crate::analog::AnalogLine, value: &'a dyn Fn(usize) -> f64) -> Samples<'a> {
            Samples {
                name: &a.name,
                unit: &a.unit,
                t0: a.t0,
                dt: a.dt,
                len: a.values.len(),
                value,
            }
        }
        let v = Arc::new(xy_of(&of(x, &xv), &of(y, &yv), k0, k1));
        *g = Some((key, v.clone()));
        Some(v)
    }

    pub(crate) fn apply_xy(&mut self, c: XyCmd) -> Result<(), String> {
        let check = |s: &Session, l: &Option<String>| -> Result<(), String> {
            if let Some(n) = l {
                let d = s.doc.as_ref().ok_or("no recording open")?;
                if !d.analog.iter().any(|a| &a.name == n) {
                    return Err(format!("no analog line {n}"));
                }
            }
            Ok(())
        };
        match c {
            XyCmd::X(l) => {
                check(self, &l)?;
                if l != self.xy.x {
                    self.xy.cursors = [None, None];
                }
                self.xy.x = l;
            }
            XyCmd::Y(l) => {
                check(self, &l)?;
                if l != self.xy.y {
                    self.xy.cursors = [None, None];
                }
                self.xy.y = l;
            }
            XyCmd::Swap => {
                let (x, y) = self.xy_lines();
                let (x, y) = (x.map(|a| a.name.clone()), y.map(|a| a.name.clone()));
                self.xy.x = y;
                self.xy.y = x;
                // the cursors stay on the same places of the figure, turned over with it
                for c in self.xy.cursors.iter_mut().flatten() {
                    c.swap(0, 1);
                }
            }
            XyCmd::Scope(s) => self.xy.scope = s,
            XyCmd::Cursor { which, at } => {
                if which > 1 {
                    return Err(format!("no cursor {which}"));
                }
                if at.is_some_and(|[x, y]| !(x.is_finite() && y.is_finite())) {
                    return Err(format!("not a place: {at:?}"));
                }
                self.xy.cursors[which] = at;
            }
            XyCmd::CursorAt { which, u, w } => {
                if which > 1 {
                    return Err(format!("no cursor {which}"));
                }
                if !(u.is_finite() && w.is_finite()) {
                    return Err(format!("not a place: {u}, {w}"));
                }
                let v = self
                    .xy_view()
                    .ok_or_else(|| crate::text::tr("xy.none", self.lang).to_string())?;
                let (x, y) = match v.nearest(u, w, CURSOR_SNAP) {
                    Some((i, _)) => v.points[i],
                    None => v.value_of((u.clamp(0.0, 1.0), w.clamp(0.0, 1.0))),
                };
                self.xy.cursors[which] = Some([x, y]);
            }
            XyCmd::TimeColor(on) => self.xy.time_color = on,
            XyCmd::On(on) => self.xy.on = on,
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_circle_from_a_sine_and_a_cosine() {
        // a sine against a cosine of the same period (1000 ticks), X a sample every 2 ticks, Y every tick: a circle
        // of radius 1, from its top
        let tau = std::f64::consts::TAU;
        let xs = |k: usize| (tau * k as f64 * 2.0 / 1000.0).sin();
        let ys = |j: usize| (tau * j as f64 / 1000.0).cos();
        let line = |name, dt, len, value| Samples {
            name,
            unit: "V",
            t0: 0.0,
            dt,
            len,
            value,
        };
        let v = xy_of(&line("A", 2.0, 500, &xs), &line("B", 1.0, 2000, &ys), 0, 500);
        assert_eq!((v.n, v.step, v.points.len()), (500, 1, 500));
        assert!(v.points.iter().all(|&(x, y)| (x.hypot(y) - 1.0).abs() < 1e-9));
        assert!((v.x_range[0] + 1.0).abs() < 1e-3 && (v.y_range[1] - 1.0).abs() < 1e-3);
        let (u, w) = v.unit_points().next().unwrap();
        assert!((u - 0.5).abs() < 1e-3 && (w - 1.0).abs() < 1e-3);
        assert_eq!(v.nearest(0.5, 1.0, 0.01).map(|(i, _)| i), Some(0));
        assert_eq!(v.nearest(0.5, 0.5, 0.01), None);
        // more than the most: every k-th; Y past its end left out
        let v = xy_of(&line("A", 1.0, 10_000, &xs), &line("B", 1.0, 5000, &ys), 0, 10_000);
        assert_eq!((v.step, v.points.len()), (3, 1667));
        // the first point's time and the last's (the last with Y: 4998)
        assert_eq!(v.t_range, [0.0, 4998.0]);
    }

    #[test]
    fn cursors_read_and_their_difference() {
        let one = |_: usize| 0.0;
        let line = |name, unit| Samples {
            name,
            unit,
            t0: 0.0,
            dt: 1.0,
            len: 10,
            value: &one,
        };
        let mut v = xy_of(&line("I", "A"), &line("U", "V"), 0, 10);
        (v.x_range, v.y_range) = ([0.0, 2.0], [-1.0, 1.0]);
        assert_eq!(v.unit_of((1.0, 0.0)), (0.5, 0.5));
        assert_eq!(v.value_of((0.25, 1.0)), (0.5, 1.0));
        let f = crate::stats::fmt_value;
        assert!(v.cursor_texts(&[None, None]).is_empty());
        let t = v.cursor_texts(&[None, Some([0.5, 0.25])]);
        assert_eq!(t, vec![format!("B: I {}, U {}", f(0.5, "A"), f(0.25, "V"))]);
        // both: the difference and the slope, in volts over amperes
        let t = v.cursor_texts(&[Some([0.5, 0.25]), Some([1.5, 1.25])]);
        assert_eq!(t.len(), 3);
        assert_eq!(
            t[2],
            format!("ΔX {}, ΔY {}, ΔY/ΔX {}", f(1.0, "A"), f(1.0, "V"), f(1.0, "V/A"))
        );
        // a ΔX of 0: no slope
        let t = v.cursor_texts(&[Some([0.5, 0.25]), Some([0.5, 1.25])]);
        assert!(!t[2].contains("ΔY/ΔX"));
    }

    #[test]
    fn colours_by_time_from_the_first_to_the_last() {
        assert_eq!(time_color(0.0), TIME_COLORS[0]);
        assert_eq!(time_color(1.0), TIME_COLORS[3]);
        assert_eq!(time_color(1.0 / 3.0), TIME_COLORS[1]);
        assert_eq!(time_color(-1.0), TIME_COLORS[0]);
        assert_eq!(time_color(1.0 / 6.0), [0x36, 0x9c, 0xc6]);
    }
}
