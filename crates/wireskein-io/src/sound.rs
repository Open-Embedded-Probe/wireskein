//! What every capture read keeps to, whatever file it came from, so that nothing past the readers asks again: a rate
//! that is one, parts of a length time can have, each line's changes in order inside its part. A file with something
//! wrong in it (a tool's mistake, a download cut short, a damaged disk) is refused here with what is wrong, where a
//! number of it taken on trust would end the app, or keep it counting for ever.

use crate::{Capture, Part};
use serde_json::Value;

/// The longest a part can be, in ticks (over two years at 1 GHz), and the largest tick anything in a file may name:
/// sums and products of a few of them stay in an i64 or an i128.
pub const TICKS_MAX: i64 = 1 << 56;

/// A capture as read, or what is wrong with it.
pub fn sound(cap: Capture) -> Result<Capture, String> {
    rate(cap.tick_hz, "the tick rate")?;
    if cap.parts.is_empty() {
        return Err("no part in it".into());
    }
    for p in &cap.parts {
        part(p).map_err(|e| match cap.parts.len() {
            1 => e,
            _ => format!("part {}: {e}", p.part),
        })?;
    }
    Ok(cap)
}

/// A rate, up to a sample a femtosecond.
pub(crate) fn rate(r: (i64, i64), what: &str) -> Result<(), String> {
    match r.0 > 0 && r.1 > 0 && r.0 as f64 / r.1 as f64 <= 1e15 {
        true => Ok(()),
        false => Err(format!("{what} is {}/{} Hz", r.0, r.1)),
    }
}

/// A whole number WireSkein left in another format's file (None: none there).
pub(crate) fn whole(v: &Value, what: &str) -> Result<Option<i64>, String> {
    match v {
        Value::Null => Ok(None),
        _ => v.as_i64().map(Some).ok_or_else(|| format!("{what} is {v}")),
    }
}

/// A fraction WireSkein left there, `[numerator, denominator]`.
pub(crate) fn pair(v: &Value, what: &str) -> Result<Option<(i64, i64)>, String> {
    match v.as_array().map(Vec::as_slice) {
        None if v.is_null() => Ok(None),
        Some([n, d]) if n.is_i64() && d.as_i64().is_some_and(|d| d > 0) => {
            Ok(n.as_i64().zip(d.as_i64()).map(|(n, d)| crate::fraction(n, d)))
        }
        _ => Err(format!("{what} is {v}")),
    }
}

/// A part's length and start.
pub(crate) fn span(ticks: i64, tick0: Option<i64>) -> Result<(), String> {
    if !(0..=TICKS_MAX).contains(&ticks) {
        return Err(format!("{ticks} ticks long"));
    }
    match tick0 {
        Some(t) if t.unsigned_abs() > 1 << 61 => Err(format!("starts at tick {t}")),
        _ => Ok(()),
    }
}

fn part(p: &Part) -> Result<(), String> {
    span(p.ticks, p.tick0)?;
    let mut names = std::collections::HashSet::new();
    for n in p.lines.iter().map(|l| &l.name).chain(p.analog.iter().map(|a| &a.name)) {
        if !names.insert(n) {
            return Err(format!("two channels named {n:?}"));
        }
    }
    for l in &p.lines {
        let at = |e: String| Err(format!("{}: {e}", l.name));
        if l.initial > 1 {
            return at(format!("starts at level {}", l.initial));
        }
        grid(l.step, l.phase).or_else(at)?;
        if let Some(w) = l.edges.windows(2).find(|w| w[0] >= w[1]) {
            return at(format!("a change at tick {} after one at {}", w[1], w[0]));
        }
        if let Some(&t) = l.edges.first().filter(|&&t| t < 0) {
            return at(format!("a change at tick {t}"));
        }
        if let Some(&t) = l.edges.last().filter(|&&t| t >= p.ticks) {
            return at(format!("a change at tick {t}, in a part of {} ticks", p.ticks));
        }
    }
    for e in &p.events {
        grid(e.step, e.phase).map_err(|x| format!("{}: {x}", e.name))?;
    }
    for a in &p.analog {
        rate(a.rate_hz, &format!("{}: its sample rate", a.name))?;
        let (n, d) = a.t0_ticks;
        if d <= 0 || n.unsigned_abs() / d.unsigned_abs() > TICKS_MAX as u64 {
            return Err(format!("{}: its first sample is at tick {n}/{d}", a.name));
        }
    }
    Ok(())
}

/// A line's samples: one every `step` ticks from `phase` on.
pub(crate) fn grid(step: i64, phase: i64) -> Result<(), String> {
    match (1..=TICKS_MAX).contains(&step) && (0..=TICKS_MAX).contains(&phase) {
        true => Ok(()),
        false => Err(format!("samples every {step} ticks from tick {phase}")),
    }
}

/// `grid`, and the tick `n` samples of it end at in reach.
pub(crate) fn samples(n: i64, step: i64, phase: i64) -> Result<(), String> {
    grid(step, phase)?;
    match n >= 0 && n as i128 * step as i128 + phase as i128 <= 2 * TICKS_MAX as i128 {
        true => Ok(()),
        false => Err(format!("{n} samples, one every {step} ticks")),
    }
}
