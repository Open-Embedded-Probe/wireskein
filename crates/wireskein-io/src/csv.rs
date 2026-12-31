//! A recording's lines as CSV (docs/interface.md §2: `convert OUT.csv`; the GUI's *Save the lines as CSV*): a row
//! where any line changes or an analog line has a sample, as Logic 2's and DSView's exports - `time_s,tick,` then a
//! column a digital line (0 / 1) and a column an analog line (its value as Python's `repr(float)` writes it, the latest
//! sample at or before the row; empty before its first). The first row is at the range's start with each line's
//! level and value there, the last at its last tick. Python's `wireskein._engine.csvio` writes the same text.
//!
//! Rows at a fixed interval instead (`--every`, `lines_csv_every`): each line's level and value at each row's tick.
//!
//! Read back (`read`): such a CSV as a capture of one part - its ticks from the first row's, its tick rate from the
//! time and tick columns, a column of only `0` and `1` a logic line, any other an analog line (`name (unit)`, its
//! samples evenly spaced on the rows, or on those where it changes: `own_grid`). Python's `_engine.csvio.read_csv` reads the same.
//!
//! Other tools' CSV of lines too (their public documents; `Foreign`), read the same way once their rows have ticks:
//! - Logic 2's raw export: `Time [s],NAME,...` (digital: a row where a channel changes and one at the last sample,
//!   `0`, `1` or `X` - no data, the level before held, a column of only `X` left out) or `Trigger [s],Time [s],NAME,...`
//!   (analog: a row a sample, volts, empty where there is none). Times in seconds to the nanosecond: the tick is the
//!   largest whole number of nanoseconds every row's time from the first's is a multiple of.
//! - DSView's: `;` lines (`; Sample rate: 250 MHz` among them), then `Time(s), NAME, ...` (names after a space), a
//!   row a sample or where a channel changes. The tick a sample at that rate, each row's tick its time from the
//!   first's times the rate, rounded; without the rate as Logic 2's.
//!
//! A column of values not only 0 and 1 is an analog line, in volts for Logic 2's (`name (unit)` gives its unit).
//!
//! Any other table of numbers with a column of times first, an oscilloscope's say, is `table`'s.

use crate::pyfmt::repr_f64;
use crate::sound::TICKS_MAX;
use crate::{Analog, Capture, Kind, Line, Part};
use serde_json::{Map, Value, json};
use std::borrow::Cow;
use std::path::Path;

/// The most rows written: a range with more changes and samples is refused.
pub const ROWS_MAX: usize = 2_000_000;

/// A CSV field: quoted when it holds a comma, a quote or a line break (its quotes doubled).
pub fn field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// A digital line's column: its name, its level at the range's start and its changes inside the range (after its
/// start, before its end; in order).
pub struct DigitalCol<'a> {
    pub name: &'a str,
    pub level: u8,
    pub edges: &'a [i64],
}

/// An analog line's column: its head (`analog_head`), its value at the range's start (None: no sample yet) and its
/// samples inside the range (after its start, before its end; (tick, value) in order).
pub struct AnalogCol {
    pub head: String,
    pub before: Option<f64>,
    pub samples: Vec<(i64, f64)>,
}

/// An analog line's column head: `name (unit)`, the name alone without a unit.
pub fn analog_head(name: &str, unit: &str) -> String {
    if unit.is_empty() {
        name.to_string()
    } else {
        format!("{name} ({unit})")
    }
}

/// The CSV of these columns from tick `a` until before `b`: a row at `a`, at each change and sample, and at the last
/// tick, so that the text says how long the lines stay as they were left (`secs`: a tick's time in seconds, written
/// with 12 decimals).
pub fn lines_csv(
    digital: &[DigitalCol],
    analog: &[AnalogCol],
    a: i64,
    b: i64,
    secs: impl Fn(i64) -> f64,
) -> Result<String, String> {
    lines_csv_at(digital, analog, a, b, None, secs)
}

/// The CSV of these columns at a row every `step` ticks from `a` until before `b` (each line's level and value at
/// the row's tick, a change or sample at that tick counted).
pub fn lines_csv_every(
    digital: &[DigitalCol],
    analog: &[AnalogCol],
    a: i64,
    b: i64,
    step: i64,
    secs: impl Fn(i64) -> f64,
) -> Result<String, String> {
    lines_csv_at(digital, analog, a, b, Some(step), secs)
}

/// The ticks of an interval of `seconds` at `tick_hz` (rounded to whole ticks; refused under one).
pub fn every_ticks(seconds: f64, tick_hz: (i64, i64)) -> Result<i64, String> {
    let t = (seconds * (tick_hz.0 as f64 / tick_hz.1 as f64) + 0.5).floor();
    if !(t >= 1.0 && t.is_finite()) {
        return Err(format!("--every {}: shorter than a tick", repr_f64(seconds)));
    }
    Ok(t as i64)
}

fn lines_csv_at(
    digital: &[DigitalCol],
    analog: &[AnalogCol],
    a: i64,
    b: i64,
    every: Option<i64>,
    secs: impl Fn(i64) -> f64,
) -> Result<String, String> {
    if digital.is_empty() && analog.is_empty() {
        return Err("no line to write".into());
    }
    if let Some(step) = every {
        let step = step.max(1);
        let rows = ((b - a).max(1) + step - 1) / step;
        if rows > ROWS_MAX as i64 {
            return Err(format!(
                "more than {ROWS_MAX} rows in the range at that interval: choose a longer one"
            ));
        }
    }
    let n: usize =
        digital.iter().map(|d| d.edges.len()).sum::<usize>() + analog.iter().map(|x| x.samples.len()).sum::<usize>();
    if every.is_none() && n > ROWS_MAX {
        return Err(format!(
            "more than {ROWS_MAX} changes and samples in the range: choose a shorter one"
        ));
    }
    // (tick, column, value): a digital column's change, an analog column's sample
    let nd = digital.len();
    let mut ev: Vec<(i64, usize, f64)> = Vec::with_capacity(n);
    for (k, d) in digital.iter().enumerate() {
        ev.extend(d.edges.iter().map(|&t| (t, k, 0.0)));
    }
    for (k, x) in analog.iter().enumerate() {
        ev.extend(x.samples.iter().map(|&(t, v)| (t, nd + k, v)));
    }
    ev.sort_by_key(|e| e.0);
    let mut levels: Vec<u8> = digital.iter().map(|d| d.level).collect();
    let mut values: Vec<Option<f64>> = analog.iter().map(|x| x.before).collect();
    let mut out = String::with_capacity(32 * (ev.len() + 2));
    out.push_str("time_s,tick");
    for d in digital {
        out.push(',');
        out.push_str(&field(d.name));
    }
    for x in analog {
        out.push(',');
        out.push_str(&field(&x.head));
    }
    out.push('\n');
    let row = |out: &mut String, t: i64, levels: &[u8], values: &[Option<f64>]| {
        use std::fmt::Write;
        let _ = write!(out, "{:.12},{t}", secs(t));
        for l in levels {
            out.push(',');
            out.push(if *l == 1 { '1' } else { '0' });
        }
        for v in values {
            out.push(',');
            if let Some(v) = v {
                out.push_str(&repr_f64(*v));
            }
        }
        out.push('\n');
    };
    if let Some(step) = every {
        // a row at each interval: the changes and samples up to its tick put first
        let mut i = 0;
        let mut t = a;
        loop {
            while i < ev.len() && ev[i].0 <= t {
                let (_, k, v) = ev[i];
                if k < nd {
                    levels[k] ^= 1;
                } else {
                    values[k - nd] = Some(v);
                }
                i += 1;
            }
            row(&mut out, t, &levels, &values);
            t += step;
            if t >= b {
                break;
            }
        }
        return Ok(out);
    }
    row(&mut out, a, &levels, &values);
    let mut i = 0;
    while i < ev.len() {
        let t = ev[i].0;
        while i < ev.len() && ev[i].0 == t {
            let (_, k, v) = ev[i];
            if k < nd {
                levels[k] ^= 1;
            } else {
                values[k - nd] = Some(v);
            }
            i += 1;
        }
        row(&mut out, t, &levels, &values);
    }
    if ev.last().map_or(a, |e| e.0) < b - 1 {
        row(&mut out, b - 1, &levels, &values);
    }
    Ok(out)
}

/// The tick of an analog channel's sample k: the first tick at or after it (t0_ticks + k * tick_hz / rate_hz, exact).
pub fn sample_tick(x: &Analog, tick_hz: (i64, i64), k: usize) -> i64 {
    sample_tick_at(x.t0_ticks, x.rate_hz, tick_hz, k)
}

/// `sample_tick` of a line whose first sample is at `t0_ticks` and that has `rate_hz` samples a second.
pub fn sample_tick_at(t0_ticks: (i64, i64), rate_hz: (i64, i64), tick_hz: (i64, i64), k: usize) -> i64 {
    // t0 = a / b, a sample = (tn * rd) / (td * rn) ticks
    let (a, b) = (t0_ticks.0 as i128, t0_ticks.1 as i128);
    let (tn, td) = (tick_hz.0 as i128, tick_hz.1 as i128);
    let (rn, rd) = (rate_hz.0 as i128, rate_hz.1 as i128);
    let num = a * td * rn + k as i128 * tn * rd * b;
    let den = b * td * rn;
    num.div_euclid(den) as i64 + (num.rem_euclid(den) != 0) as i64
}

/// The only part of a capture as CSV over its whole length (`convert OUT.csv`): its logic lines, then its analog ones
/// (in volts when they convert, else their raw values with the unit "raw"). Refused for lines kept as changes whose
/// quanta hide changes (no form in it, as in a .sr or a VCD).
pub fn capture_csv(cap: &Capture) -> Result<String, String> {
    capture_csv_every(cap, None)
}

/// An analog line as a viewer shows it (its channel layout's `probe`, `offset` and `unit`, wireskein-format §5.5):
/// its values × gain + offset, in its unit (None: its own).
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub gain: f64,
    pub offset: f64,
    pub unit: Option<String>,
}

/// The analog lines' `Shown` a view/layout.json gives (its channels' `probe` above 0, `offset`, `unit` not empty;
/// those with none of them left out); none when it is not one.
pub fn shown_of_layout(data: &[u8]) -> Vec<(String, Shown)> {
    let Some(l) = crate::markers::view_layout_of(data) else {
        return vec![];
    };
    use crate::j::J;
    let num = |j: &J| match j {
        J::Int(i) => Some(*i as f64),
        J::Float(f) => Some(*f),
        _ => None,
    };
    let mut out = vec![];
    for c in l.get("channels").list() {
        let (Some(key), J::Bool(true)) = (c.get("key").s(), c.get("analog")) else {
            continue;
        };
        let gain = num(c.get("probe")).filter(|g| g.is_finite() && *g > 0.0);
        let offset = num(c.get("offset")).filter(|o| o.is_finite());
        let unit = c.get("unit").s().filter(|u| !u.is_empty()).map(String::from);
        if gain.is_none() && offset.is_none() && unit.is_none() {
            continue;
        }
        out.push((
            key.to_string(),
            Shown {
                gain: gain.unwrap_or(1.0),
                offset: offset.unwrap_or(0.0),
                unit,
            },
        ));
    }
    out
}

/// A digital line a viewer makes from an analog one by a threshold (view/layout.json's `derived`, wireskein-format
/// §5.5): high once `from`'s value as shown rises above `high`, low once it falls below `low`.
#[derive(Clone, Debug, PartialEq)]
pub struct Threshold {
    pub name: String,
    pub from: String,
    pub low: f64,
    pub high: f64,
}

/// The thresholds a view/layout.json gives (its `derived`; those not read left out); none when it is not one.
pub fn thresholds_of_layout(data: &[u8]) -> Vec<Threshold> {
    let Some(l) = crate::markers::view_layout_of(data) else {
        return vec![];
    };
    use crate::j::J;
    let num = |j: &J| match j {
        J::Int(i) => Some(*i as f64),
        J::Float(f) => Some(*f),
        _ => None,
    };
    let mut out: Vec<Threshold> = vec![];
    for d in l.get("derived").list() {
        let (Some(name), Some(from)) = (d.get("name").s(), d.get("from").s()) else {
            continue;
        };
        let (Some(low), Some(high)) = (num(d.get("low")), num(d.get("high"))) else {
            continue;
        };
        if !(low.is_finite() && high.is_finite()) || name.is_empty() || out.iter().any(|t| t.name == name) {
            continue;
        }
        out.push(Threshold {
            name: name.into(),
            from: from.into(),
            low: low.min(high),
            high: low.max(high),
        });
    }
    out
}

/// A math line a viewer makes from analog lines by an expression (view/layout.json's `math`, wireskein-format §5.5;
/// `mathexpr`): its name and expression, on the values as shown.
#[derive(Clone, Debug, PartialEq)]
pub struct MathLine {
    pub name: String,
    pub expr: String,
}

/// The math lines a view/layout.json gives (its `math`, in order; those without a name or an expression left out);
/// none when it is not one.
pub fn math_of_layout(data: &[u8]) -> Vec<MathLine> {
    let Some(l) = crate::markers::view_layout_of(data) else {
        return vec![];
    };
    l.get("math")
        .list()
        .iter()
        .filter_map(|m| {
            let (name, expr) = (m.get("name").s()?, m.get("expr").s()?);
            (!name.is_empty() && !expr.trim().is_empty()).then(|| MathLine {
                name: name.into(),
                expr: expr.into(),
            })
        })
        .collect()
}

/// A threshold's line from its analog line's samples as shown (`vals`, each at its tick `tick(k)`): its level at
/// tick 0 and its changes in (0, `end`). It starts high when its first sample is above the middle of the two;
/// samples that are not numbers leave it as it is; two changes at one tick are none (the view's
/// `derived::threshold_line`, at the ticks CSV writes the samples at).
pub fn threshold_edges(th: &Threshold, vals: &[f64], tick: impl Fn(usize) -> i64, end: i64) -> (u8, Vec<i64>) {
    let mid = (th.low + th.high) / 2.0;
    let (mut level, mut initial, mut edges): (Option<u8>, u8, Vec<i64>) = (None, 0, vec![]);
    for (k, &v) in vals.iter().enumerate() {
        if !v.is_finite() {
            continue;
        }
        let Some(l) = level else {
            let l = (v > mid) as u8;
            level = Some(l);
            initial = l;
            continue;
        };
        let to = if l == 0 && v > th.high {
            1
        } else if l == 1 && v < th.low {
            0
        } else {
            continue;
        };
        level = Some(to);
        let t = tick(k);
        if t <= 0 {
            initial = to;
            continue;
        }
        if t >= end {
            break;
        }
        if edges.last().is_some_and(|&e| e >= t) {
            edges.pop();
        } else {
            edges.push(t);
        }
    }
    (initial, edges)
}

/// `capture_csv`, or with a row every `every` seconds (`--every`: rounded to whole ticks).
pub fn capture_csv_every(cap: &Capture, every: Option<f64>) -> Result<String, String> {
    capture_csv_shown(cap, every, &[])
}

/// `capture_csv_every` with the analog lines as a viewer shows them (`shown_of_layout`).
pub fn capture_csv_shown(cap: &Capture, every: Option<f64>, shown: &[(String, Shown)]) -> Result<String, String> {
    capture_csv_view(cap, every, shown, &[], &[])
}

/// A line a math line may name (`make_math`): its name, its values as shown, its unit, the line its samples are
/// timed by (an index the caller gives meaning to), its first sample's time and the time between two in ticks, and
/// the seconds between two.
#[derive(Clone, Copy)]
pub struct MathSource<'v> {
    pub name: &'v str,
    pub values: &'v [f64],
    pub unit: &'v str,
    pub base: usize,
    pub t0: f64,
    pub dt: f64,
    pub dt_s: f64,
}

/// A math line worked out (`make_math`): its values at the samples of the line it is timed by (`base`, as its first
/// line's), its unit, and that line's timing.
#[derive(Clone, Debug)]
pub struct MadeMath {
    pub name: String,
    pub unit: String,
    pub values: Vec<f64>,
    pub base: usize,
    pub t0: f64,
    pub dt: f64,
    pub dt_s: f64,
}

/// An analog line's first sample's time and the time between two in ticks, and the seconds between two, as CSV and
/// math lines read them (each from the exact ratios, in f64).
pub fn analog_timing(t0_ticks: (i64, i64), rate_hz: (i64, i64), tick_hz: (i64, i64)) -> (f64, f64, f64) {
    let (tn, td) = (tick_hz.0 as i128, tick_hz.1 as i128);
    let (rn, rd) = (rate_hz.0 as i128, rate_hz.1 as i128);
    let t0 = t0_ticks.0 as f64 / t0_ticks.1 as f64;
    let dt = (tn * rd) as f64 / (td * rn) as f64;
    let dt_s = rd as f64 / rn as f64;
    (t0, dt, dt_s)
}

/// An analog line's values as shown: × gain, then + offset (each only when it changes them: a -0.0 stays so).
pub fn as_shown(vals: &mut [f64], gain: f64, offset: f64) {
    for v in vals {
        if gain != 1.0 {
            *v *= gain;
        }
        if offset != 0.0 {
            *v += offset;
        }
    }
}

/// The math lines in order (one may name those before it, and the lines of `src`), worked out in f64
/// (`mathexpr::eval_lines`, at the samples of the line each names first), each then shown as `shown` says of it
/// (its own probe, offset and unit, as any analog line's: what a viewer shows and what a later one reads). One named
/// as `taken` says or as an earlier one, one that does not read or names a line it may not, left out.
pub fn make_math(
    math: &[MathLine],
    src: &[MathSource],
    shown: &[(String, Shown)],
    taken: &dyn Fn(&str) -> bool,
) -> Vec<MadeMath> {
    let mut made: Vec<MadeMath> = vec![];
    for m in math {
        if taken(&m.name) || made.iter().any(|x| x.name == m.name) {
            continue;
        }
        let Ok(e) = crate::mathexpr::parse(&m.expr) else {
            continue;
        };
        // each line named, of `src` or made before
        let mut lines: Vec<MathSource> = vec![];
        for n in &e.lines {
            if let Some(s) = src.iter().find(|s| s.name == n) {
                lines.push(*s);
            } else if let Some(x) = made.iter().find(|x| x.name == *n) {
                lines.push(MathSource {
                    name: &x.name,
                    values: &x.values,
                    unit: &x.unit,
                    base: x.base,
                    t0: x.t0,
                    dt: x.dt,
                    dt_s: x.dt_s,
                });
            } else {
                break;
            }
        }
        if lines.len() != e.lines.len() {
            continue;
        }
        let srcs: Vec<crate::mathexpr::Source> = lines
            .iter()
            .map(|s| crate::mathexpr::Source {
                values: s.values,
                t0: s.t0,
                dt: s.dt,
            })
            .collect();
        let mut values = crate::mathexpr::eval_lines(&e, &srcs, lines[0].dt_s);
        let units: Vec<String> = lines.iter().map(|s| s.unit.to_string()).collect();
        let (base, t0, dt, dt_s) = (lines[0].base, lines[0].t0, lines[0].dt, lines[0].dt_s);
        let mut unit = e.node.unit(&units).unwrap_or_default();
        if let Some((_, s)) = shown.iter().find(|(n, _)| *n == m.name) {
            as_shown(&mut values, s.gain, s.offset);
            if let Some(u) = &s.unit {
                unit = u.clone();
            }
        }
        made.push(MadeMath {
            name: m.name.clone(),
            unit,
            values,
            base,
            t0,
            dt,
            dt_s,
        });
    }
    made
}

/// `capture_csv_shown` with the digital lines a viewer makes by a threshold (`thresholds_of_layout`) after the
/// recording's own, in the order of the analog lines they are made from, and the analog lines it makes by an expression (`math_of_layout`) after the recording's analog
/// ones (`mathexpr`, on the values as shown, at the samples of the line each names first, then shown as its own
/// row in `shown` says, as any analog line; a value that is not a number written `nan`). One named as a line of the recording or an earlier one, one that does not read or names a
/// line it may not (the recording's analog lines and the math lines before it), and a threshold from a line that is
/// none of these, left out.
pub fn capture_csv_view(
    cap: &Capture,
    every: Option<f64>,
    shown: &[(String, Shown)],
    thresholds: &[Threshold],
    math: &[MathLine],
) -> Result<String, String> {
    let [p] = cap.parts.as_slice() else {
        return Err(format!(
            "a CSV holds one gapless run, not {} parts: --part K writes one",
            cap.parts.len()
        ));
    };
    let hid: Vec<String> = p
        .events
        .iter()
        .filter(|t| t.hidden() > 0)
        .map(|t| t.name.clone())
        .collect();
    if !hid.is_empty() {
        return Err(format!(
            "a CSV has no form for lines kept as changes whose quanta hide changes: {} (keep it as a WireSkein file)",
            hid.join(", ")
        ));
    }
    let b = p.ticks;
    let mut digital: Vec<DigitalCol> = p
        .lines
        .iter()
        .map(|l| {
            let at0 = l.edges.partition_point(|&e| e <= 0);
            let end = l.edges.partition_point(|&e| e < b);
            DigitalCol {
                name: &l.name,
                level: l.initial ^ (at0 % 2) as u8,
                edges: &l.edges[at0..end.max(at0)],
            }
        })
        .collect();
    // the analog lines' values as shown, and their units
    let vals_of: Vec<(Vec<f64>, &str)> = p
        .analog
        .iter()
        .map(|x| {
            let (mut vals, mut unit) = match x.volts() {
                Some(v) => (v, x.unit.as_str()),
                None => (x.values.clone(), "raw"),
            };
            if let Some((_, s)) = shown.iter().find(|(n, _)| *n == x.name) {
                as_shown(&mut vals, s.gain, s.offset);
                if let Some(u) = &s.unit {
                    unit = u;
                }
            }
            (vals, unit)
        })
        .collect();
    let taken = |n: &str| p.lines.iter().any(|l| l.name == n) || p.analog.iter().any(|a| a.name == n);
    // the math lines, in order (one may name those before it)
    let src: Vec<MathSource> = p
        .analog
        .iter()
        .zip(&vals_of)
        .enumerate()
        .map(|(i, (x, (vals, unit)))| {
            let (t0, dt, dt_s) = analog_timing(x.t0_ticks, x.rate_hz, cap.tick_hz);
            MathSource {
                name: &x.name,
                values: vals,
                unit,
                base: i,
                t0,
                dt,
                dt_s,
            }
        })
        .collect();
    let maths = make_math(math, &src, shown, &taken);
    // the thresholds' lines, from their analog or math lines' values as shown
    let mut made: Vec<(&str, u8, Vec<i64>)> = vec![];
    let col = |name: &str, unit: &str, x: &Analog, vals: &[f64]| {
        let mut before = None;
        let mut samples = vec![];
        for (k, &v) in vals.iter().enumerate() {
            let t = sample_tick(x, cap.tick_hz, k);
            if t <= 0 {
                before = Some(v);
            } else if t < b {
                samples.push((t, v));
            }
        }
        AnalogCol {
            head: analog_head(name, unit),
            before,
            samples,
        }
    };
    let mut analog: Vec<AnalogCol> = vec![];
    for (x, (vals, unit)) in p.analog.iter().zip(&vals_of) {
        for th in thresholds.iter().filter(|t| t.from == x.name) {
            let (level, edges) = threshold_edges(th, vals, |k| sample_tick(x, cap.tick_hz, k), b);
            made.push((&th.name, level, edges));
        }
        analog.push(col(&x.name, unit, x, vals));
    }
    for m in &maths {
        for th in thresholds.iter().filter(|t| t.from == m.name) {
            let base = &p.analog[m.base];
            let (level, edges) = threshold_edges(th, &m.values, |k| sample_tick(base, cap.tick_hz, k), b);
            made.push((&th.name, level, edges));
        }
        analog.push(col(&m.name, &m.unit, &p.analog[m.base], &m.values));
    }
    // after the recording's lines, in the order of the lines they are made from (as a viewer's rows, each under its
    // own); a name of the recording's or a math line's left out
    for (name, level, edges) in &made {
        if !taken(name) && !maths.iter().any(|x| x.name == *name) {
            digital.push(DigitalCol {
                name,
                level: *level,
                edges,
            });
        }
    }
    let (num, den) = cap.tick_hz;
    let secs = |t: i64| (t as i128 * den as i128) as f64 / num as f64;
    match every {
        Some(s) => lines_csv_every(&digital, &analog, 0, b, every_ticks(s, cap.tick_hz)?, secs),
        None => lines_csv(&digital, &analog, 0, b, secs),
    }
}

/// `capture_csv_view` written to a file.
pub fn write_csv_view(
    path: &Path,
    cap: &Capture,
    every: Option<f64>,
    shown: &[(String, Shown)],
    thresholds: &[Threshold],
    math: &[MathLine],
) -> Result<(), String> {
    let text = capture_csv_view(cap, every, shown, thresholds, math)?;
    crate::write::whole_or_not(path, |path| {
        std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
    })
}

/// `capture_csv_shown` written to a file.
pub fn write_csv_shown(
    path: &Path,
    cap: &Capture,
    every: Option<f64>,
    shown: &[(String, Shown)],
) -> Result<(), String> {
    let text = capture_csv_shown(cap, every, shown)?;
    crate::write::whole_or_not(path, |path| {
        std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
    })
}

/// `capture_csv` written to a file.
pub fn write_csv(path: &Path, cap: &Capture) -> Result<(), String> {
    write_csv_every(path, cap, None)
}

/// `capture_csv_every` written to a file.
pub fn write_csv_every(path: &Path, cap: &Capture, every: Option<f64>) -> Result<(), String> {
    let text = capture_csv_every(cap, every)?;
    crate::write::whole_or_not(path, |path| {
        std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
    })
}

/// Whether a file's first bytes are such a CSV's head (`time_s,tick`, after a byte order mark), or another tool's
/// (`Foreign`: Logic 2's `Time [s],` or `Trigger [s],Time [s],`, DSView's `Time(s),` after its `;` lines), or a table of
/// numbers with a column of times (`table`).
pub fn looks_like(head: &[u8]) -> bool {
    let head = &*crate::table::head_of(head);
    let mut h = head.strip_prefix(b"\xef\xbb\xbf").unwrap_or(head);
    if h.starts_with(b"time_s,tick") && matches!(h.get(11), None | Some(b',' | b'\r' | b'\n')) {
        return true;
    }
    if h.starts_with(b"Time [s],") || h.starts_with(b"Trigger [s],Time [s],") {
        return true;
    }
    // the comment lines before the head (DSView's)
    let mut dsview = false;
    while h.first() == Some(&b';')
        && let Some(i) = h.iter().position(|&c| c == b'\n')
    {
        dsview = true;
        h = &h[i + 1..];
    }
    dsview && h.starts_with(b"Time(s),") || crate::table::looks_like(head)
}

/// Another tool's CSV of lines (`read`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Foreign {
    /// Logic 2's raw export: digital (`Time [s],...`) or analog (`Trigger [s],Time [s],...`)
    Logic2,
    /// DSView's export (`;` lines, `Time(s),...`)
    DsView,
}

/// A rate as DSView's comment writes it ("250 MHz", "1.5 kHz", "10 Hz") as (numerator, denominator) hertz.
fn rate_of(text: &str) -> Option<(i64, i64)> {
    let t = text.trim();
    let (num, unit) = t.split_once(' ').unwrap_or((t, "Hz"));
    let mult: i128 = match unit.trim() {
        "Hz" => 1,
        "kHz" => 1_000,
        "MHz" => 1_000_000,
        "GHz" => 1_000_000_000,
        _ => return None,
    };
    // the number as a decimal written, exactly
    let (whole, frac) = num.split_once('.').unwrap_or((num, ""));
    if whole.is_empty() || !whole.bytes().all(|c| c.is_ascii_digit()) || !frac.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    if frac.len() > 9 || whole.len() > 12 {
        return None;
    }
    let n: i128 = format!("{whole}{frac}").parse().ok()?;
    let d: i128 = 10i128.pow(frac.len() as u32);
    (n > 0).then(|| reduced(n * mult, d))
}

/// Columns' cells, a row after the other: as the text has them, not copied (a row a sample is millions).
#[derive(Default)]
pub struct Cells<'a> {
    cells: Vec<Cow<'a, str>>,
    /// a row's cells, and which of them each column is
    width: usize,
    of: Vec<usize>,
}

impl<'a> Cells<'a> {
    /// None yet, of `width` columns and room for `rows`.
    pub fn new(width: usize, rows: usize) -> Self {
        Self {
            cells: Vec::with_capacity(width * rows),
            width,
            of: (0..width).collect(),
        }
    }

    /// The next cells.
    pub fn extend(&mut self, row: impl Iterator<Item = Cow<'a, str>>) {
        self.cells.extend(row);
    }

    pub fn columns(&self) -> usize {
        self.of.len()
    }

    /// Column `j`'s cell at row `i`.
    pub fn at(&self, j: usize, i: usize) -> &str {
        &self.cells[i * self.width + self.of[j]]
    }

    /// Column `j`'s cells.
    pub fn col(&self, j: usize) -> impl Iterator<Item = &str> {
        self.cells.iter().skip(self.of[j]).step_by(self.width).map(|c| &**c)
    }

    /// Whether column `j` is a logic line's.
    pub fn is_logic(&self, j: usize) -> bool {
        self.col(j).all(|x| x == "0" || x == "1")
    }
}

/// A CSV's records: their fields one after the other, and where in them each record ends.
type Records<'a> = (Vec<Cow<'a, str>>, Vec<usize>);

/// A CSV's records (RFC 4180: fields quoted with their quotes doubled, a line break inside quotes kept); a line
/// ends at `\n` or `\r\n`. Empty lines are no record.
fn records(text: &str) -> Result<Records<'_>, String> {
    let b = text.as_bytes();
    let (mut out, mut ends) = (vec![], vec![]);
    // where the field starts, and the record
    let (mut at, mut from) = (0, 0);
    while at < b.len() {
        let mut quoted = None;
        if b[at] == b'"' {
            let mut f = String::new();
            loop {
                let n = text[at + 1..].find('"').ok_or("a quoted field not closed")?;
                f.push_str(&text[at + 1..at + 1 + n]);
                at += n + 2;
                if b.get(at) != Some(&b'"') {
                    break;
                }
                f.push('"');
            }
            quoted = Some(f);
        }
        let end = (b[at..].iter())
            .position(|&c| c == b',' || c == b'\n')
            .map_or(b.len(), |n| at + n);
        let line = b.get(end) == Some(&b'\n');
        let mut f = &text[at..end];
        if line {
            f = f.strip_suffix('\r').unwrap_or(f);
        }
        out.push(match quoted {
            Some(q) => Cow::Owned(q + f),
            None => Cow::Borrowed(f),
        });
        at = end + 1;
        if line {
            if out.len() == from + 1 && out[from].is_empty() {
                out.pop();
            } else {
                ends.push(out.len());
                from = out.len();
            }
        }
    }
    if b.last() == Some(&b',') {
        out.push(Cow::Borrowed(""));
    }
    if out.len() == from + 1 && out[from].is_empty() {
        out.pop();
    }
    if out.len() > from {
        ends.push(out.len());
    }
    Ok((out, ends))
}

pub(crate) fn gcd(a: i128, b: i128) -> i128 {
    if b == 0 { a.abs() } else { gcd(b, a % b) }
}

/// (n, d) reduced, d > 0; a term past an i64 is 0 (no rate, no start: `sound` refuses it).
pub(crate) fn reduced(n: i128, d: i128) -> (i64, i64) {
    let g = gcd(n, d).max(1) * if d < 0 { -1 } else { 1 };
    let term = |x: i128| i64::try_from(x).unwrap_or(0);
    match (term(n / g), term(d / g)) {
        (0, _) if n != 0 => (0, 0),
        r => r,
    }
}

/// The rows' ticks from the first row's, or why they are none.
fn from_first(ticks: &[i64]) -> Result<Vec<i64>, String> {
    let (a, b) = (ticks[0], ticks[ticks.len() - 1]);
    match b.checked_sub(a) {
        Some(d) if d < TICKS_MAX => Ok(ticks.iter().map(|t| t - a).collect()),
        _ => Err(format!(
            "its rows go from {a} to {b}: past any time a recording can have"
        )),
    }
}

/// The tick rate of rows `dt` ticks and `ds` seconds apart: a whole number of hertz when the times fit one to the
/// 12 decimals they are written with, else to a thousandth of a hertz.
fn tick_rate(dt: i64, ds: f64) -> (i64, i64) {
    let hz = dt as f64 / ds;
    let r = (hz + 0.5).floor();
    if r >= 1.0 && (dt as f64 / r - ds).abs() <= 1e-12 + 1e-9 * ds {
        return (r as i64, 1);
    }
    let m = (hz * 1000.0 + 0.5).floor().max(1.0);
    reduced(m as i128, 1000)
}

/// ceil(n / d), d > 0.
fn ceil_div(n: i128, d: i128) -> i128 {
    n.div_euclid(d) + (n.rem_euclid(d) != 0) as i128
}

/// An analog column's samples on the rows: ((count, span): a sample every span / count ticks, the first sample's
/// tick times count, the values). `ticks` the rows' (from 0), `cells` the column's, `dig` whether a logic column
/// changes at the row, `end` whether the last row is the end alone (`lines_csv`: nothing changes there).
#[allow(clippy::type_complexity)]
fn analog_grid(
    name: &str,
    ticks: &[i64],
    cells: &[Option<f64>],
    dig: &[bool],
    end: bool,
) -> Result<((i128, i128), i128, Vec<f64>), String> {
    let r: Vec<usize> = (1..ticks.len() - end as usize)
        .filter(|&i| cells[i].is_some())
        .collect();
    let mut t: Vec<usize> = r.iter().copied().filter(|&i| !dig[i]).collect();
    if t.len() < 2 {
        t = r;
    }
    // the value held at a tick: the last row's at or before it
    let held = |x: i128| -> Option<f64> {
        let k = ticks.partition_point(|&y| (y as i128) <= x);
        k.checked_sub(1).and_then(|k| cells[k])
    };
    match t.len() {
        0 => match cells[0] {
            Some(v) => Ok(((1, 1), 0, vec![v])),
            // (a line with no sample in the recording)
            None => Ok(((1, 1), 0, vec![])),
        },
        1 => {
            let x = ticks[t[0]] as i128;
            let v1 = cells[t[0]].unwrap_or(0.0);
            match cells[0] {
                Some(v) => Ok(((1, x), 0, vec![v, v1])),
                None => Ok(((1, 1), x, vec![v1])),
            }
        }
        _ => {
            let tt: Vec<i128> = t.iter().map(|&i| ticks[i] as i128).collect();
            let mut diffs: Vec<i128> = tt.windows(2).map(|w| w[1] - w[0]).collect();
            diffs.sort();
            let m = diffs[(diffs.len() - 1) / 2];
            let (t0, span) = (tt[0], tt[tt.len() - 1] - tt[0]);
            let count = ((2 * span + m) / (2 * m)).max(1);
            // (a few samples and then one far off: every one between them would have to be made up)
            let most = 64 * ticks.len() as i128 + ROWS_MAX as i128;
            let even = count <= most && on_grid(&tt, count);
            let (t0, span, count, last) = match even {
                true => (t0, span, count, tt[tt.len() - 1]),
                // rows of other analog columns' samples between its own
                false => own_grid(ticks, cells).ok_or_else(|| {
                    format!("{name}: an analog column whose samples are not evenly spaced on the rows")
                })?,
            };
            // back to the first on the grid after the first row (a row of a logic change may be one)
            let row = |c: i128| ticks.binary_search(&(ceil_div(c, count) as i64)).ok();
            let mut first = t0 * count;
            while row(first - span).is_some_and(|i| i > 0 && cells[i].is_some()) {
                first -= span;
            }
            let mut values = vec![];
            if let Some(v) = cells[0] {
                // the value at the first row: a sample at it or before (one step, when that is too many of them)
                let n = Some(ceil_div(first, span))
                    .filter(|n| (0..=most).contains(n))
                    .unwrap_or(1);
                first -= n * span;
                values.resize(n as usize, v);
            }
            let mut k = values.len() as i128;
            loop {
                let c = first + k * span;
                // (on past the last found while a row is there: one of a logic change too)
                if c > last * count && row(c).is_none() {
                    break;
                }
                values.push(held(ceil_div(c, count)).unwrap_or(0.0));
                k += 1;
            }
            Ok(((count, span), first, values))
        }
    }
}

/// Whether ticks (in order, two or more) are all samples of a grid of `count` steps from the first to the last:
/// sample k at ceil(first + k * span / count).
fn on_grid(tt: &[i128], count: i128) -> bool {
    let (t0, span) = (tt[0], tt[tt.len() - 1] - tt[0]);
    tt.iter().all(|&x| {
        let k = (2 * (x - t0) * count + span) / (2 * span);
        ceil_div(t0 * count + k * span, count) == x
    })
}

/// The samples of a column among rows that are other columns' too (analog lines each at a time or a rate of their
/// own): the longest even steps that every change of its value is on, a row at each. (first tick, span, count, last
/// tick); None: no such steps.
fn own_grid(ticks: &[i64], cells: &[Option<f64>]) -> Option<(i128, i128, i128, i128)> {
    // (its first value after none is a change too)
    let mut t: Vec<usize> = (1..ticks.len()).filter(|&i| cells[i] != cells[i - 1]).collect();
    match t.as_slice() {
        // held all along: the first row and the last; one change: the first row and its own, or its own alone
        [] => t = vec![0, ticks.len() - 1],
        &[i] if cells[0].is_some() => t = vec![0, i],
        &[i] => return Some((ticks[i] as i128, 1, 1, ticks[i] as i128)),
        _ => {}
    }
    let tt: Vec<i128> = t.iter().map(|&i| ticks[i] as i128).collect();
    let mut diffs: Vec<i128> = tt.windows(2).map(|w| w[1] - w[0]).collect();
    diffs.sort();
    // the step from the shortest on: each longer one a whole number of it, which then tells it closer
    let (mut sum, mut count) = (0i128, 0i128);
    for d in diffs {
        let n = match count {
            0 => 1,
            _ => (2 * d * count + sum) / (2 * sum),
        };
        (sum, count) = (sum + d, count + n);
    }
    let (t0, last) = (tt[0], tt[tt.len() - 1]);
    let rows = |k: i128| {
        ticks
            .binary_search(&(ceil_div(t0 * count + k * sum, count) as i64))
            .is_ok()
    };
    (sum > 0 && count < ticks.len() as i128 && on_grid(&tt, count) && (0..=count).all(rows))
        .then_some((t0, sum, count, last))
}

/// A CSV as `lines_csv` writes it, or another tool's (`Foreign`), read back as a capture of one part (module doc).
pub fn read(text: &str) -> Result<Capture, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    // the comment lines before the head (DSView's): kept for its rate
    let mut comments = vec![];
    let mut rest = text;
    while rest.starts_with(';') {
        let (line, after) = rest.split_once('\n').unwrap_or((rest, ""));
        comments.push(line.trim_end_matches('\r'));
        rest = after;
    }
    let mut first = rest.split('\n').next().unwrap_or("").split(',');
    let first = (first.next().unwrap_or(""), first.next().unwrap_or("").trim());
    let known = matches!(first.0, "Time [s]" | "Trigger [s]")
        || !comments.is_empty() && first.0 == "Time(s)"
        || (first.0.trim(), first.1) == ("time_s", "tick");
    if !known && let Some(t) = crate::table::read(text)? {
        return build(&t.heads, &t.cols, t.ticks, t.tick_hz);
    }
    let (mut cells, ends) = records(rest)?;
    let Some(&width) = ends.first() else {
        return Err("an empty CSV".into());
    };
    let (head, rows): (Vec<String>, _) = (cells[..width].iter().map(|f| f.to_string()).collect(), ends.len() - 1);
    let foreign = if head.len() >= 2 && head[0] == "time_s" && head[1] == "tick" {
        None
    } else if !comments.is_empty() && head.first().is_some_and(|h| h == "Time(s)") {
        Some(Foreign::DsView)
    } else if comments.is_empty() && head.first().is_some_and(|h| h == "Time [s]" || h == "Trigger [s]") {
        Some(Foreign::Logic2)
    } else {
        return Err(
            "not a CSV of lines: its head is not time_s,tick,... (nor Logic 2's or DSView's), and it is no table of \
             numbers with their times first"
                .into(),
        );
    };
    if rows == 0 {
        return Err("a CSV of no rows".into());
    }
    if let Some(i) = ends.windows(2).position(|w| w[1] - w[0] != width) {
        let n = ends[i + 1] - ends[i];
        return Err(format!("line {}: {n} fields, the head has {width}", i + 2));
    }
    if rows < 2 {
        return Err("a CSV of one row: no time to tell its tick rate from".into());
    }
    drop(ends);
    let Some(foreign) = foreign else {
        return read_ours(&head, cells);
    };
    // the time column: Logic 2's analog export has the time from its trigger first
    let tc = (head[0] == "Trigger [s]") as usize;
    if tc == 1 && head.get(1).is_none_or(|h| h != "Time [s]") {
        return Err("not a CSV of lines: Trigger [s] without Time [s] after it".into());
    }
    let mut times = Vec::with_capacity(rows);
    for (i, r) in cells.chunks_exact(width).skip(1).enumerate() {
        let s: f64 = r[tc]
            .trim()
            .parse()
            .ok()
            .filter(|s: &f64| s.is_finite())
            .ok_or_else(|| format!("line {}: time {:?} is no number", i + 2, r[tc]))?;
        if times.last().is_some_and(|&p| s <= p) {
            return Err(format!("line {}: time {s} not after the row before's", i + 2));
        }
        times.push(s);
    }
    let rate = comments
        .iter()
        .find_map(|c| c.trim_start_matches(';').trim().strip_prefix("Sample rate:"))
        .map(|r| rate_of(r).ok_or_else(|| format!("a sample rate not read: {}", r.trim())))
        .transpose()?;
    let (tick_hz, ticks) = match rate {
        Some(hz) => {
            let f = hz.0 as f64 / hz.1 as f64;
            let ticks: Vec<i64> = times
                .iter()
                .map(|t| ((t - times[0]) * f + 0.5).floor() as i64)
                .collect();
            if let Some(i) = (1..ticks.len()).find(|&i| ticks[i] <= ticks[i - 1]) {
                return Err(format!(
                    "line {}: its time falls on the tick of the row before's at {} Hz (times written too coarsely)",
                    i + 2,
                    f
                ));
            }
            (hz, from_first(&ticks)?)
        }
        None => {
            // to the nanosecond: the largest tick every row's time from the first's is a whole number of
            let ns: Vec<i64> = times.iter().map(|t| (t * 1e9 + 0.5).floor() as i64).collect();
            let d = from_first(&ns)?;
            if let Some(i) = (1..d.len()).find(|&i| d[i] <= d[i - 1]) {
                return Err(format!(
                    "line {}: its time is the row before's to the nanosecond",
                    i + 2
                ));
            }
            let g = d.iter().fold(0i128, |g, &x| gcd(g, x as i128)).max(1) as i64;
            (reduced(1_000_000_000, g as i128), d.iter().map(|x| x / g).collect())
        }
    };
    // the value columns, names trimmed (DSView's come after a space); Logic 2's X: the level before held
    let (mut names, mut of) = (vec![], vec![]);
    for (j, name) in head.iter().enumerate().skip(tc + 1) {
        let col = || (1..=rows).map(|i| i * width + j);
        for k in col() {
            if let t = cells[k].trim()
                && t.len() < cells[k].len()
            {
                cells[k] = Cow::Owned(t.to_string());
            }
        }
        if foreign == Foreign::Logic2 {
            let Some(mut before) = col().map(|k| &cells[k]).find(|c| *c != "X").cloned() else {
                continue;
            };
            for k in col() {
                if cells[k] == "X" {
                    cells[k].clone_from(&before);
                } else {
                    before.clone_from(&cells[k]);
                }
            }
        }
        names.push(name.trim().to_string());
        of.push(j);
    }
    cells.drain(..width);
    let cols = Cells { cells, width, of };
    let unit = if foreign == Foreign::Logic2 { "V" } else { "" };
    build(&heads_of(&names, &cols, unit), &cols, ticks, tick_hz)
}

/// `read` of a CSV as `lines_csv` writes it (`time_s,tick,...`): the head's fields and all the records', it too.
fn read_ours(head: &[String], mut cells: Vec<Cow<str>>) -> Result<Capture, String> {
    let width = head.len();
    let rows = cells.len() / width - 1;
    let mut times = Vec::with_capacity(rows);
    let mut ticks = Vec::with_capacity(rows);
    for (i, r) in cells.chunks_exact(width).skip(1).enumerate() {
        let at = i + 2;
        let s: f64 = r[0]
            .trim()
            .parse()
            .map_err(|_| format!("line {at}: time_s {:?} is no number", r[0]))?;
        let t: i64 = r[1]
            .trim()
            .parse()
            .map_err(|_| format!("line {at}: tick {:?} is no whole number", r[1]))?;
        if ticks.last().is_some_and(|&p| t <= p) {
            return Err(format!("line {at}: tick {t} not after the row before's"));
        }
        times.push(s);
        ticks.push(t);
    }
    let ticks = from_first(&ticks)?;
    let (dt, ds) = (ticks[ticks.len() - 1], times[times.len() - 1] - times[0]);
    if ds.is_nan() || ds <= 0.0 {
        return Err("its times do not go forward: no tick rate".into());
    }
    let tick_hz = tick_rate(dt, ds);
    cells.drain(..width);
    let of = (2..width).collect();
    let cols = Cells { cells, width, of };
    build(&heads_of(&head[2..], &cols, ""), &cols, ticks, tick_hz)
}

/// Each column's name and unit: an analog one's from its name (`name (unit)`), else `unit`.
fn heads_of(names: &[String], cols: &Cells, unit: &str) -> Vec<(String, String)> {
    (names.iter().enumerate())
        .map(
            |(j, name)| match name.strip_suffix(')').and_then(|n| n.rsplit_once(" (")) {
                Some((n, u)) if !u.contains(['(', ')']) && !cols.is_logic(j) => (n.to_string(), u.to_string()),
                _ => (name.clone(), unit.to_string()),
            },
        )
        .collect()
}

/// A capture of one part from the value columns (their names and units `heads`) at the rows' ticks
/// (from 0).
fn build(heads: &[(String, String)], cols: &Cells, ticks: Vec<i64>, tick_hz: (i64, i64)) -> Result<Capture, String> {
    let n_rows = ticks.len();
    let n_ticks = ticks[n_rows - 1] + 1;
    let is_dig: Vec<bool> = (0..cols.columns()).map(|j| cols.is_logic(j)).collect();
    let mut dig = vec![false; n_rows];
    let changes = |j: usize, i: usize| cols.at(j, i) != cols.at(j, i - 1);
    for (i, d) in dig.iter_mut().enumerate().skip(1) {
        *d = (0..).zip(&is_dig).any(|(j, &g)| g && changes(j, i));
    }
    let end = n_rows > 1 && !(0..cols.columns()).any(|j| changes(j, n_rows - 1));
    let mut lines = vec![];
    let mut traces = vec![];
    let mut skipped = vec![];
    let mut heads = heads.to_vec();
    crate::distinct(heads.iter_mut().map(|h| &mut h.0));
    for ((name, unit), (j, &g)) in heads.into_iter().zip(is_dig.iter().enumerate()) {
        if g {
            let initial = (cols.at(j, 0) == "1") as u8;
            let edges = (1..n_rows).filter(|&i| changes(j, i)).map(|i| ticks[i]).collect();
            lines.push(Line {
                name,
                initial,
                edges,
                step: 1,
                phase: 0,
                reduction: None,
                acquisition: Map::new(),
            });
            continue;
        }
        let mut cells = Vec::with_capacity(n_rows);
        let mut seen = false;
        for (i, c) in cols.col(j).enumerate() {
            let c = c.trim();
            if c.is_empty() {
                if seen {
                    return Err(format!("line {}: {name} is empty after a value", i + 2));
                }
                cells.push(None);
                continue;
            }
            seen = true;
            let v: f64 = c
                .parse()
                .map_err(|_| format!("line {}: {name}: {c:?} is no number", i + 2))?;
            cells.push(Some(v));
        }
        let ((count, span), first, values) = analog_grid(&name, &ticks, &cells, &dig, end)?;
        // samples a second = tick_hz * count / span; the first at first / count ticks
        let rate_hz = reduced(tick_hz.0 as i128 * count, tick_hz.1 as i128 * span);
        skipped.push(json!({"name": name, "encoding": "csv", "analog": true}));
        traces.push(Analog {
            name,
            encoding: "analog-f32".into(),
            rate_hz,
            t0_ticks: reduced(first, count),
            width: 32,
            value_bits: None,
            zero: None,
            scale_nv: None,
            unit,
            values,
            acquisition: Map::new(),
        });
    }
    let meta: Map<String, Value> = Map::new();
    crate::sound::sound(Capture {
        kind: Kind::Csv,
        tick_hz,
        id: None,
        complete: true,
        lost: vec![],
        layout: "timeline".into(),
        n_parts: 1,
        meta: meta.clone(),
        parts: vec![Part {
            part: 0,
            parts: None,
            ticks: n_ticks,
            tick0: Some(0),
            meta,
            lines,
            events: vec![],
            analog: traces,
            skipped,
        }],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_at_an_interval() {
        let d = [DigitalCol {
            name: "A",
            level: 0,
            edges: &[3, 5],
        }];
        let x = [AnalogCol {
            head: analog_head("V", "V"),
            before: None,
            samples: vec![(2, 0.5)],
        }];
        let got = lines_csv_every(&d, &x, 0, 7, 2, |t| t as f64 * 1e-3).unwrap();
        assert_eq!(
            got,
            "time_s,tick,A,V (V)\n0.000000000000,0,0,\n0.002000000000,2,0,0.5\n\
             0.004000000000,4,1,0.5\n0.006000000000,6,0,0.5\n"
        );
        assert_eq!(every_ticks(1e-6, (1_000_000, 1)), Ok(1));
        assert!(every_ticks(4e-7, (1_000_000, 1)).is_err());
    }

    #[test]
    fn read_back_as_written() {
        let d = [DigitalCol {
            name: "A,1",
            level: 1,
            edges: &[3, 5, 6],
        }];
        let x = [AnalogCol {
            head: analog_head("V", "V"),
            before: Some(0.25),
            samples: (1..8).map(|k| (k * 2, k as f64 * 0.5)).collect(),
        }];
        let text = lines_csv(&d, &x, 0, 18, |t| t as f64 * 1e-6).unwrap();
        let cap = read(&text).unwrap();
        assert_eq!(cap.tick_hz, (1_000_000, 1));
        let p = &cap.parts[0];
        assert_eq!(p.ticks, 18);
        assert_eq!((p.lines[0].name.as_str(), p.lines[0].initial), ("A,1", 1));
        assert_eq!(p.lines[0].edges, [3, 5, 6]);
        let a = &p.analog[0];
        assert_eq!((a.name.as_str(), a.unit.as_str()), ("V", "V"));
        assert_eq!((a.rate_hz, a.t0_ticks), ((500_000, 1), (0, 1)));
        assert_eq!(a.values, [0.25, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 3.5]);
        // written again: the same text
        let again = capture_csv(&cap).unwrap();
        assert_eq!(again, text);
        assert!(read("time_s,tick,A\n0,0,1\n").is_err());
        assert!(read("a,b\n0,0\n").is_err());
        assert!(looks_like(b"time_s,tick,A\n") && !looks_like(b"time_s,ticks"));
    }

    #[test]
    fn analog_lines_each_at_its_own_times_read_back() {
        // a converter's two channels in turn, a third at another rate, a supply that never moves, one step
        let every = |t0: i64, dt: f64, n: usize, v: &dyn Fn(usize) -> f64| -> Vec<(i64, f64)> {
            (0..n)
                .map(|k| ((t0 as f64 + k as f64 * dt).ceil() as i64, v(k)))
                .collect()
        };
        let wave = |k: usize| ((k * k) % 17) as f64 / 8.0;
        let columns = [
            every(3, 10.0, 60, &wave),
            every(7, 10.0, 59, &|k| (k / 3) as f64),
            every(0, 52.08, 11, &|k| wave(k + 3)),
            every(5, 100.0, 6, &|_| 3.3),
            every(5, 100.0, 6, &|k| (k > 2) as u8 as f64 * 1.2),
        ];
        let x: Vec<AnalogCol> = (columns.into_iter().enumerate())
            .map(|(k, s)| AnalogCol {
                head: analog_head(&format!("A{k}"), "V"),
                before: s.first().filter(|s| s.0 == 0).map(|s| s.1),
                samples: s.into_iter().filter(|s| s.0 > 0).collect(),
            })
            .collect();
        let d = [DigitalCol {
            name: "D",
            level: 0,
            edges: &[4, 23, 27, 590],
        }];
        let text = lines_csv(&d, &x, 0, 640, |t| t as f64 * 1e-6).unwrap();
        let cap = read(&text).unwrap();
        assert_eq!(cap.parts[0].ticks, 640);
        let a = &cap.parts[0].analog;
        assert_eq!(
            (a[0].rate_hz, a[0].t0_ticks, a[0].values.len()),
            ((100_000, 1), (3, 1), 60)
        );
        assert_eq!(a[0].values, (0..60).map(wave).collect::<Vec<_>>());
        // (three samples of a value: what can be told is a sample each time it changes)
        assert_eq!(a[1].rate_hz.0 as f64 / a[1].rate_hz.1 as f64, 1e6 / 30.0);
        assert!(a[3].values.iter().all(|&v| v == 3.3));
        // each line's value at every row is the one written
        for r in text.lines().skip(1) {
            let r: Vec<&str> = r.split(',').collect();
            let t: i64 = r[1].parse().unwrap();
            for (x, cell) in a.iter().zip(&r[3..]) {
                let k = (0..x.values.len()).take_while(|&k| sample_tick(x, cap.tick_hz, k) <= t);
                let held = k.last().map(|k| x.values[k]);
                assert_eq!(held, cell.parse().ok(), "{} at {t}", x.name);
            }
        }
    }

    #[test]
    fn logic2s_and_dsviews() {
        // Logic 2's digital export (its documents' example): a row a change, X no data, the last row at the end
        let text = "Time [s],Channel 0,Channel 1,Ch2\n0.000000000,0,1,X\n0.125000000,0,0,X\n0.250000000,1,1,X\n\
                    0.500000000,0,0,1\n0.625000000,1,1,0\n0.750000000,0,1,0\n0.875000000,1,0,1\n1.000000000,X,X,X\n";
        assert!(looks_like(text.as_bytes()));
        let cap = read(text).unwrap();
        assert_eq!(cap.tick_hz, (8, 1));
        let p = &cap.parts[0];
        assert_eq!(p.ticks, 9);
        let l: Vec<(&str, u8, &[i64])> = p
            .lines
            .iter()
            .map(|l| (l.name.as_str(), l.initial, &l.edges[..]))
            .collect();
        assert_eq!(
            l,
            [
                ("Channel 0", 0, &[2, 4, 5, 6, 7][..]),
                ("Channel 1", 1, &[1, 2, 4, 5, 7][..]),
                ("Ch2", 1, &[5, 7][..]),
            ]
        );
        // its analog export: a row a sample, volts
        let text = "Trigger [s],Time [s],Ch0,Ch1\n-0.5,0.000000000,0.25,\n-0.499999,0.000001000,0.5,3.3\n\
                    -0.499998,0.000002000,0.75,3.2\n";
        let cap = read(text).unwrap();
        assert_eq!(cap.tick_hz, (1_000_000, 1));
        let a = &cap.parts[0].analog;
        assert_eq!((a[0].name.as_str(), a[0].unit.as_str()), ("Ch0", "V"));
        assert_eq!(a[0].values, [0.25, 0.5, 0.75]);
        assert_eq!((a[1].values.len(), a[1].t0_ticks), (2, (1, 1)));
        // DSView's: its rate from the comment, its names after a space
        let text = "; CSV, generated by libsigrok4DSL 0.2.0 on 2024-07-24 18:28:57\n; Channels (2/16)\n\
                    ; Sample rate: 250 MHz\n; Sample count: 5 Samples\nTime(s), SCK, 1\n0,0,1\n4e-09,1,1\n\
                    8e-09,1,0\n1.2e-08,0,0\n1.6e-08,0,0\n";
        assert!(looks_like(text.as_bytes()));
        let cap = read(text).unwrap();
        assert_eq!(cap.tick_hz, (250_000_000, 1));
        let l: Vec<(&str, u8, &[i64])> = cap.parts[0]
            .lines
            .iter()
            .map(|l| (l.name.as_str(), l.initial, &l.edges[..]))
            .collect();
        assert_eq!(l, [("SCK", 0, &[1, 3][..]), ("1", 1, &[2][..])]);
        assert_eq!(cap.parts[0].ticks, 5);
        assert_eq!(rate_of("1.5 kHz"), Some((1500, 1)));
        assert_eq!(rate_of("12.5 MHz"), Some((12_500_000, 1)));
        assert!(rate_of("fast").is_none());
        // refused: times going back, a DSView rate too coarse for its times
        assert!(read("Time [s],A\n0.1,0\n0.0,1\n").is_err());
        assert!(read("; Sample rate: 1 kHz\nTime(s),A\n0,0\n0.0001,1\n").is_err());
        assert!(!looks_like(b"; x\nTime [s],A\n") && !looks_like(b"Time(s),A\n"));
    }

    #[test]
    fn rows_where_anything_changes_or_is_sampled() {
        let d = [DigitalCol {
            name: "A,1",
            level: 1,
            edges: &[3, 5],
        }];
        let x = [AnalogCol {
            head: analog_head("V", "V"),
            before: None,
            samples: vec![(2, 0.5), (5, 1e-7)],
        }];
        let got = lines_csv(&d, &x, 0, 9, |t| t as f64 * 1e-3).unwrap();
        assert_eq!(
            got,
            "time_s,tick,\"A,1\",V (V)\n0.000000000000,0,1,\n0.002000000000,2,1,0.5\n\
             0.003000000000,3,0,0.5\n0.005000000000,5,1,1e-07\n0.008000000000,8,1,1e-07\n"
        );
    }

    #[test]
    fn math_lines_after_the_analog_ones() {
        // V at 1 kHz: 0, 1, 2, 3 V
        let cap = read("time_s,tick,V (V)\n0,0,0\n0.001,1,1\n0.002,2,2\n0.003,3,3\n").unwrap();
        let m = |name: &str, expr: &str| MathLine {
            name: name.into(),
            expr: expr.into(),
        };
        let math = [
            m("D", "V * 2"),
            m("I", "integ(V)"),
            m("E", "deriv(D)"),
            m("V", "V"),       // a name of the recording's: left out
            m("X", "V +"),     // does not read: left out
            m("Y", "nope(V)"), // a function that is not one: left out
            m("Z", "Q"),       // a line that is not one: left out
        ];
        let th = [Threshold {
            name: "H".into(),
            from: "D".into(),
            low: 1.0,
            high: 3.0,
        }];
        let got = capture_csv_view(&cap, None, &[], &th, &math).unwrap();
        assert_eq!(
            got,
            "time_s,tick,H,V (V),D (V),I (V·s),E (V/s)\n0.000000000000,0,0,0.0,0.0,0.0,2000.0\n\
             0.001000000000,1,0,1.0,2.0,0.0005,2000.0\n0.002000000000,2,1,2.0,4.0,0.002,2000.0\n\
             0.003000000000,3,1,3.0,6.0,0.0045000000000000005,2000.0\n"
        );
        let layout = br#"{"format": "wireskein-view-layout/1",
            "layout": {"math": [{"name": "D", "expr": "V*2"}, {"name": "", "expr": "V"}]}}"#;
        assert_eq!(math_of_layout(layout), [m("D", "V*2")]);
    }
}
