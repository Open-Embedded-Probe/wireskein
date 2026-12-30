//! Analog channels read as logic (Python's `wireskein._engine.analog`): a threshold in volts, one value or (low,
//! high) for hysteresis - the level goes high when a sample reaches `high`, low when one reaches `low`, and keeps its
//! level in between. Each edge is placed where the line between the two samples around it crosses the threshold,
//! rounded up to a tick; the channel's step is one analog sample.

use serde_json::{Value, json};
use wireskein_io::{Analog, Line};

/// (low, high) of a threshold; an error when low > high.
pub fn thresholds(low: f64, high: f64) -> Result<(f64, f64), String> {
    if low > high {
        return Err(format!(
            "threshold ({}, {}): low must be <= high",
            wireskein_io::pyfmt::repr_f64(low),
            wireskein_io::pyfmt::repr_f64(high)
        ));
    }
    Ok((low, high))
}

/// The level (0/1) of each sample with hysteresis; a NaN sample keeps the level (Python's `analog.schmitt`).
pub fn schmitt(v: &[f64], low: f64, high: f64) -> Vec<u8> {
    let state: Vec<Option<u8>> = v
        .iter()
        .map(|&x| {
            if x >= high {
                Some(1)
            } else if x <= low {
                Some(0)
            } else {
                None
            }
        })
        .collect();
    let Some(first) = state.iter().position(|s| s.is_some()) else {
        // never reached either threshold: the side of the middle it is on
        let fin: Vec<f64> = v.iter().copied().filter(|x| !x.is_nan()).collect();
        let mid = if v.iter().any(|x| x.is_finite()) && !fin.is_empty() {
            fin.iter().sum::<f64>() / fin.len() as f64
        } else {
            0.0
        };
        return vec![u8::from(mid >= (low + high) / 2.0); v.len()];
    };
    let mut out = Vec::with_capacity(v.len());
    let mut cur = state[first].unwrap();
    for s in &state {
        if let Some(x) = s {
            cur = *x;
        }
        out.push(cur);
    }
    // before the first decision: the level it settles to (already: cur started there)
    for o in out.iter_mut().take(first) {
        *o = state[first].unwrap();
    }
    out
}

/// Ticks a sample of the channel: tick_hz / rate_hz.
pub fn ticks_per_sample(tick_hz: (i64, i64), a: &Analog) -> f64 {
    let num = tick_hz.0 as i128 * a.rate_hz.1 as i128;
    let den = tick_hz.1 as i128 * a.rate_hz.0 as i128;
    num as f64 / den as f64
}

fn t0(a: &Analog) -> f64 {
    a.t0_ticks.0 as f64 / a.t0_ticks.1 as f64
}

/// Where a raw channel sat at an end of its converter: (low end V, high end V), or None when the file cannot tell
/// (Python's `analog.clipped`, its ends).
pub fn clip_ends(a: &Analog) -> Option<(f64, f64)> {
    let (Some(bits), Some(z), Some(s)) = (a.value_bits, a.zero, a.scale_nv) else {
        return None;
    };
    if a.encoding != "analog" || bits == 0 {
        return None;
    }
    let top = ((1i64 << bits) - 1) as f64;
    let to_v = |c: f64| (c - z) * s * 1e-9;
    Some(if s < 0.0 {
        (to_v(top), to_v(0.0))
    } else {
        (to_v(0.0), to_v(top))
    })
}

/// Levels per sample, crossing times in ticks, the new level at each.
pub type Crossings = (Vec<u8>, Vec<f64>, Vec<u8>);

/// (levels per sample, crossing times in ticks, the new level at each) (Python's `analog.crossings`).
pub fn crossings(a: &Analog, tick_hz: (i64, i64), low: f64, high: f64) -> Result<Crossings, String> {
    let v = a
        .volts()
        .ok_or_else(|| format!("{}: no conversion to volts, so no threshold in volts applies", a.name))?;
    let (low, high) = thresholds(low, high)?;
    if let Some((lo, hi)) = clip_ends(a)
        && !(lo < low && low <= high && high < hi)
    {
        return Err(format!(
            "{}: threshold {}..{} V is not inside the frontend's range {lo:.3}..{hi:.3} V (the ends clip, so they \
             say only 'at or beyond')",
            a.name,
            wireskein_io::pyfmt::g(low, 6),
            wireskein_io::pyfmt::g(high, 6)
        ));
    }
    let lv = schmitt(&v, low, high);
    let per = ticks_per_sample(tick_hz, a);
    let t0 = t0(a);
    let (mut times, mut new) = (vec![], vec![]);
    for k in 1..lv.len() {
        if lv[k] == lv[k - 1] {
            continue;
        }
        let th = if lv[k] == 1 { high } else { low };
        let (before, after) = (v[k - 1], v[k]);
        let f = (th - before) / (after - before);
        let f = if f.is_nan() { f } else { f.clamp(0.0, 1.0) };
        let f = if f.is_finite() { f } else { 1.0 };
        times.push(t0 + ((k - 1) as f64 + f) * per);
        new.push(lv[k]);
    }
    Ok((lv, times, new))
}

/// The analog channel as a logic line (Python's `analog.to_logic`): its acquisition with `threshold_v`.
pub fn to_logic(a: &Analog, tick_hz: (i64, i64), low: f64, high: f64) -> Result<Line, String> {
    let (lv, times, new) = crossings(a, tick_hz, low, high)?;
    let per = ticks_per_sample(tick_hz, a);
    let t0 = t0(a);
    let mut edges: Vec<i64> = times.iter().map(|t| (t - 1e-9).ceil() as i64).collect();
    if edges.len() > 1 && edges.windows(2).any(|w| w[1] <= w[0]) {
        // an ADC faster than the ticks: the last level at each tick
        let keep: Vec<usize> = (0..edges.len())
            .filter(|&i| i + 1 == edges.len() || edges[i + 1] > edges[i])
            .collect();
        let (e, l): (Vec<i64>, Vec<u8>) = keep.iter().map(|&i| (edges[i], new[i])).unzip();
        edges = (0..e.len())
            .filter(|&i| if i == 0 { l[0] != lv[0] } else { l[i] != l[i - 1] })
            .map(|i| e[i])
            .collect();
    }
    let mut acq = a.acquisition.clone();
    acq.insert("threshold_v".into(), json!([low, high]));
    Ok(Line {
        name: a.name.clone(),
        initial: lv.first().copied().unwrap_or(0),
        edges,
        step: wireskein_io::pyfmt::round(per).max(1),
        phase: (t0.floor() as i64).max(0),
        reduction: None,
        acquisition: acq,
    })
}

/// A threshold as given: "V" or "LOW,HIGH" (the CLI's NAME=V|NAME=LOW,HIGH after the name).
pub fn threshold_of(text: &str) -> Result<(f64, f64), String> {
    let vs: Result<Vec<f64>, _> = text.split(',').map(|x| x.trim().parse::<f64>()).collect();
    match vs.map_err(|e| format!("threshold {text:?}: {e}"))?.as_slice() {
        [v] => Ok((*v, *v)),
        [lo, hi] => thresholds(*lo, *hi),
        _ => Err(format!("threshold {text:?}: V or LOW,HIGH")),
    }
}

/// Which analog channels are read as logic too, and at what: those given a threshold, and of the others those that
/// are digital signals (`auto_logic`), unless told not to. The default: all that are digital signals.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Cuts {
    /// (name, low, high) in volts
    pub at: Vec<(String, f64, f64)>,
    /// not read, whatever they are
    pub off: Vec<String>,
    /// none read but those of `at`
    pub only: bool,
}

impl Default for &Cuts {
    fn default() -> Self {
        static NONE: Cuts = Cuts {
            at: vec![],
            off: vec![],
            only: false,
        };
        &NONE
    }
}

impl Cuts {
    /// Whether channel `name` is read at a threshold found from its samples, if it is a digital signal.
    pub fn finds(&self, name: &str) -> bool {
        !self.only && !self.off.iter().any(|x| x == name) && !self.at.iter().any(|x| x.0 == name)
    }
}

/// The thresholds as JSON, in their order: {name: V | [LOW, HIGH] | null (not read)}, "*": null for none but those
/// given.
pub fn thresholds_of(v: &Value) -> Result<Cuts, String> {
    let mut out = Cuts::default();
    for (k, x) in v.as_object().into_iter().flatten() {
        let (lo, hi) = match x {
            Value::Null if k == "*" => {
                out.only = true;
                continue;
            }
            Value::Null => {
                out.off.push(k.clone());
                continue;
            }
            Value::Array(a) if a.len() == 2 => (
                a[0].as_f64().ok_or("a threshold in volts")?,
                a[1].as_f64().ok_or("a threshold in volts")?,
            ),
            x => {
                let v = x.as_f64().ok_or("a threshold in volts")?;
                (v, v)
            }
        };
        let (lo, hi) = thresholds(lo, hi)?;
        out.at.push((k.clone(), lo, hi));
    }
    Ok(out)
}

/// An analog channel as a logic line at the threshold found from its samples (`auto_threshold`; `to_logic`, its
/// acquisition with `threshold_found`), or None: not a digital signal, no conversion to volts, or the signal of one
/// of the recording's logic lines (`own`), which is read already.
pub fn auto_logic(a: &Analog, tick_hz: (i64, i64), own: &[Line]) -> Option<Line> {
    let v = a.volts()?;
    let (low, high) = auto_threshold(v.iter().copied(), least_swing(&a.unit))?;
    let mut l = to_logic(a, tick_hz, low, high).ok()?;
    let sample = ticks_per_sample(tick_hz, a);
    if own.iter().any(|o| same_signal(&l, o, sample)) {
        return None;
    }
    l.acquisition.insert("threshold_found".into(), json!(true));
    Some(l)
}

/// The thresholds found for lines (`auto_logic`): {name: [low, high]}, as `thresholds_of` takes them.
pub fn found(lines: &[Line]) -> serde_json::Map<String, Value> {
    lines
        .iter()
        .filter(|l| l.acquisition.get("threshold_found") == Some(&json!(true)))
        .map(|l| (l.name.clone(), l.acquisition["threshold_v"].clone()))
        .collect()
}

/// The bins the split of `auto_threshold` is looked for in.
const BINS: usize = 256;
/// The least swing taken for a digital signal in volts: a supply's ripple is less (a probe's x10 not set still more).
pub const LEAST_SWING_V: f64 = 0.25;

/// The least swing of a digital signal in this unit: a current's is none (a board that sleeps and wakes draws two
/// levels of it, and says nothing by them); a unit that says nothing: any.
pub fn least_swing(unit: &str) -> f64 {
    match unit {
        "V" => LEAST_SWING_V,
        "A" => f64::INFINITY,
        _ => 0.0,
    }
}
/// The share of the values' spread that is between the two levels, from which they are two levels (a UART with a
/// noise of 15 % of its swing 0.92; a sine 0.81, a ramp 0.75, noise 0.64) ...
const TWO_LEVELS: f64 = 0.87;
/// ... or from which they are, with a rest at one of them of at least `REST` of the time within 5 % of the swing: an
/// open drain whose slow rises never get to the top (0.82 to 0.85; a sine rests 14 % of the time).
const TWO_LEVELS_RESTING: f64 = 0.78;
const REST: f64 = 0.4;
/// ... or, resting there for `REST_ROUNDED` of it: a busy clock whose slow rises never level off (a sine: 0.81 and 0.10;
/// four levels: 0.80; a clock through a weak pull-up: 0.84-0.86 and 0.29-0.38).
const TWO_LEVELS_ROUNDED: f64 = 0.83;
const REST_ROUNDED: f64 = 0.25;
/// The least changes of a line worth having (a supply switched on is one).
const LEAST_CHANGES: usize = 4;
/// Fewer are enough (a select's one window) for a line of two levels this plainly ...
const FEW_CHANGES: usize = 2;
const FEW_LEVELS: f64 = 0.95;
/// ... the low one this share of the high one or less (no supply that dips), in volts.
const FEW_LOW: f64 = 1.0 / 3.0;
/// A line seldom at one of its levels, the other wandering (its supply sags): the split the most alike within is
/// through the one that wanders. Two levels all the same where next to nothing is between them: the bins under the
/// first and from the second on are the two (0.3 and 0.7 of the range), ...
const APART: (usize, usize) = (77, 179);
/// ... each this share of the way between them about its middle at most (its deviation), ...
const APART_WANDERS: f64 = 0.1;
/// ... and this many samples a change between them at most.
const APART_BETWEEN: u64 = 2;
/// Looked for where that split tells no two levels plainly, or two under this share of the range apart.
const APART_SWING: f64 = 0.6;

/// The two levels of a line seldom at one of them, the other wandering (`APART`), in volts.
fn apart(
    v: impl Iterator<Item = f64>,
    bins: &[u64; BINS],
    mid_of: impl Fn(usize) -> f64,
    (lo, hi): (f64, f64),
) -> Option<(f64, f64)> {
    let (a, z) = APART;
    let side = |of: std::ops::Range<usize>| {
        let n: f64 = of.clone().map(|k| bins[k] as f64).sum();
        let m = of.clone().map(|k| bins[k] as f64 * mid_of(k)).sum::<f64>() / n;
        let square = of.map(|k| bins[k] as f64 * mid_of(k) * mid_of(k)).sum::<f64>() / n;
        (n > 0.0).then(|| (m, (square - m * m).max(0.0).sqrt()))
    };
    let ((base, d0), (top, d1)) = (side(0..a)?, side(z..BINS)?);
    if base > FEW_LOW * top || d0.max(d1) > APART_WANDERS * (top - base) {
        return None;
    }
    let at = |k: usize| lo + (hi - lo) * k as f64 / BINS as f64;
    let (x0, x1) = (at(a), at(z));
    let (mut level, mut changes) = (None, 0u64);
    for x in v.filter(|&x| x >= x1 || x <= x0) {
        changes += level.replace(x >= x1).is_some_and(|l| l != (x >= x1)) as u64;
    }
    (bins[a..z].iter().sum::<u64>() <= APART_BETWEEN * changes).then_some((base, top))
}

/// The threshold (low, high) an analog channel's samples ask for when they are a digital signal's, else None: the
/// split into two sides the most alike within (Otsu's), the middle of their two levels with a hysteresis of four
/// times the noise around it, a tenth of the swing at least. `least_swing`: a smaller one is none (`least_swing`
/// of its unit).
pub fn auto_threshold(v: impl Iterator<Item = f64> + Clone, least_swing: f64) -> Option<(f64, f64)> {
    let fin = v.filter(|x| x.is_finite());
    let (mut lo, mut hi, mut n) = (f64::INFINITY, f64::NEG_INFINITY, 0u64);
    for x in fin.clone() {
        (lo, hi, n) = (lo.min(x), hi.max(x), n + 1);
    }
    if n < 8 || hi - lo < least_swing || hi <= lo {
        return None;
    }
    let width = (hi - lo) / BINS as f64;
    let mut bins = [0u64; BINS];
    for x in fin.clone() {
        bins[(((x - lo) / width) as usize).min(BINS - 1)] += 1;
    }
    let mid_of = |k: usize| lo + (k as f64 + 0.5) * width;
    let n = n as f64;
    let sum: f64 = (0..BINS).map(|k| bins[k] as f64 * mid_of(k)).sum();
    let square: f64 = (0..BINS).map(|k| bins[k] as f64 * mid_of(k) * mid_of(k)).sum();
    let all = square / n - (sum / n).powi(2);
    // the best split (of a run of equal ones, bins with nothing in them, its middle does not matter: only the two
    // sides' means are used)
    let (mut n0, mut s0) = (0.0, 0.0);
    let mut best = (0.0, 0.0, 0.0);
    for (k, &b) in bins.iter().enumerate().take(BINS - 1) {
        n0 += b as f64;
        s0 += b as f64 * mid_of(k);
        let n1 = n - n0;
        if n0 == 0.0 || n1 == 0.0 {
            continue;
        }
        let (m0, m1) = (s0 / n0, (sum - s0) / n1);
        let between = n0 * n1 * (m1 - m0).powi(2) / (n * n);
        if between > best.0 {
            best = (between, m0, m1);
        }
    }
    let (between, mut base, mut top) = best;
    if all <= 0.0 {
        return None;
    }
    let mut share = between / all;
    let mut swing = top - base;
    let mut plain = swing >= least_swing && swing > 0.0;
    if plain && share < TWO_LEVELS {
        // resting at a level: the fullest 5 % of the swing
        let w = ((0.05 * swing / width).ceil() as usize).clamp(1, BINS);
        let rest = bins.windows(w).map(|b| b.iter().sum::<u64>()).max().unwrap_or(0) as f64 / n;
        plain = share >= TWO_LEVELS_RESTING && rest >= REST || share >= TWO_LEVELS_ROUNDED && rest >= REST_ROUNDED;
    }
    let split = plain && swing >= APART_SWING * (hi - lo);
    if !split || share < FEW_LEVELS {
        if least_swing > 0.0
            && let Some(two) = apart(fin.clone(), &bins, mid_of, (lo, hi))
        {
            share = 1.0;
            if !split {
                (base, top) = two;
            }
            swing = top - base;
        } else if !plain {
            return None;
        }
    }
    let few = least_swing > 0.0 && share >= FEW_LEVELS && base <= FEW_LOW * top;
    let least = if few { FEW_CHANGES } else { LEAST_CHANGES };
    // the noise: the middle of the steps from sample to sample (most are within a level), in bins of a 2000th of the
    // swing
    let mut steps = vec![0u64; 2001];
    let mut before = None;
    let mut m = 0u64;
    for x in fin.clone() {
        if let Some(b) = before.replace(x) {
            steps[((f64::abs(x - b) / swing * 2000.0) as usize).min(2000)] += 1;
            m += 1;
        }
    }
    let mut seen = 0;
    let median = steps
        .iter()
        .position(|&s| {
            seen += s;
            2 * seen >= m
        })
        .unwrap_or(0) as f64
        / 2000.0;
    let noise = 1.4826 * median / std::f64::consts::SQRT_2;
    let half = (4.0 * noise).clamp(0.1, 0.3) * swing;
    // (three digits of the swing are enough, and read well)
    let step = 10f64.powi(swing.log10().floor() as i32 - 2);
    let round = |x: f64| {
        let r = (x / step).round() * step;
        format!("{r:.9}").parse().unwrap_or(r)
    };
    let (low, high) = (round((base + top) / 2.0 - half), round((base + top) / 2.0 + half));
    let (mut level, mut changes) = (None, 0);
    for x in fin {
        let to = match x {
            x if x >= high => true,
            x if x <= low => false,
            _ => continue,
        };
        if level.replace(to).is_some_and(|l| l != to) {
            changes += 1;
            if changes >= least {
                return Some((low, high));
            }
        }
    }
    None
}

/// Whether line `made` (an analog channel read as logic) is the signal a logic line of the recording already has:
/// about as many changes, and nearly each at one of its, the same way; or at the same level nearly all the time (a
/// signal that rings or bounces at its thresholds: how many changes that makes hangs on where they are). Reading both
/// would tell a bus twice. `sample`: the ticks of a sample of the analog channel.
pub fn same_signal(made: &Line, own: &Line, sample: f64) -> bool {
    if together(made, own) >= TOGETHER {
        return true;
    }
    let (a, b) = (&made.edges, &own.edges);
    if a.len() < 2 || a.len().abs_diff(b.len()) > a.len().max(b.len()) / 10 + 2 {
        return false;
    }
    // the thresholds differ: on a slow edge the two change apart, by no more than a quarter of a usual width
    let mut gaps: Vec<i64> = a.windows(2).map(|w| w[1] - w[0]).collect();
    let mid = gaps.len() / 2;
    let usual = *gaps.select_nth_unstable(mid).1;
    let near = (usual as f64 / 4.0).max(4.0 * sample).ceil() as i64;
    let mut k = 0;
    let mut found = 0;
    for (i, &t) in a.iter().enumerate() {
        let to = made.initial ^ (i as u8 & 1);
        while k < b.len() && b[k] < t - near {
            k += 1;
        }
        found += (k..b.len())
            .take_while(|&j| b[j] <= t + near)
            .any(|j| own.initial ^ (j as u8 & 1) == to) as usize;
    }
    found * 10 >= a.len() * 9
}

/// The share of the time two lines are at a level together from which they are one signal (`together`).
const TOGETHER: f64 = 0.9;

/// Of the time either line is at a level, the share both are, from the first change of the two to the last: the lower
/// of the two levels' (0: a line that does not change).
fn together(x: &Line, y: &Line) -> f64 {
    let (a, b) = (&x.edges, &y.edges);
    if a.len() < 2 || b.len() < 2 {
        return 0.0;
    }
    let (mut i, mut j) = (0, 0);
    let mut t = a[0].min(b[0]);
    // the time both are low, both high, and apart
    let mut n = [0i64; 3];
    while i < a.len() || j < b.len() {
        let next = match (a.get(i), b.get(j)) {
            (Some(&p), Some(&q)) => p.min(q),
            (Some(&p), None) => p,
            (None, q) => *q.expect("one of the two goes on"),
        };
        let (p, q) = (x.initial ^ (i as u8 & 1), y.initial ^ (j as u8 & 1));
        n[if p == q { p as usize } else { 2 }] += next - t;
        t = next;
        i += (a.get(i) == Some(&next)) as usize;
        j += (b.get(j) == Some(&next)) as usize;
    }
    let share = |k: usize| n[k] as f64 / (n[k] + n[2]).max(1) as f64;
    share(0).min(share(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small generator (xorshift): the tests' noise and bits, the same each time.
    struct Rng(u64);
    impl Rng {
        fn unit(&mut self) -> f64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 >> 11) as f64 / (1u64 << 53) as f64
        }
        /// about normal, of deviation 1
        fn normal(&mut self) -> f64 {
            (0..12).map(|_| self.unit()).sum::<f64>() - 6.0
        }
    }
    /// 1000 bits of 20 samples, 0 and 1.
    fn bits(r: &mut Rng) -> Vec<f64> {
        (0..1000).flat_map(|_| [f64::from(r.unit() < 0.5); 20]).collect()
    }
    fn auto(v: &[f64]) -> Option<(f64, f64)> {
        auto_threshold(v.iter().copied(), LEAST_SWING_V)
    }

    #[test]
    fn a_digital_signal_gets_its_threshold() {
        let mut r = Rng(9);
        let b = bits(&mut r);
        let inside = |v: &[f64], lo: f64, hi: f64, what: &str| {
            let (a, b) = auto(v).unwrap_or_else(|| panic!("{what}: none"));
            assert!(lo < a && a <= b && b < hi, "{what}: {a}..{b}");
        };
        assert_eq!(auto(&b.iter().map(|x| x * 3.3).collect::<Vec<_>>()), Some((1.32, 1.98)));
        for (noise, what) in [(0.1, "3 %"), (0.26, "8 %"), (0.5, "15 %")] {
            let v: Vec<f64> = b.iter().map(|x| x * 3.3 + r.normal() * noise).collect();
            inside(&v, 0.4, 2.9, what);
        }
        // RS-485's difference, a CAN line on 2.5 V, a x10 probe not told of
        inside(
            &b.iter().map(|x| x * 4.0 - 2.0).collect::<Vec<_>>(),
            -1.0,
            1.0,
            "RS-485",
        );
        inside(&b.iter().map(|x| x + 2.5).collect::<Vec<_>>(), 2.6, 3.4, "CAN_H");
        inside(&b.iter().map(|x| x * 0.33).collect::<Vec<_>>(), 0.05, 0.28, "x10");
        // one short byte in a long idle, and a few spikes of 10 V
        let mut v = vec![3.3; 100_000];
        for (i, x) in b[..200].iter().enumerate() {
            v[50_000 + i] = x * 3.3;
        }
        inside(&v, 0.5, 2.8, "a byte");
        let mut v: Vec<f64> = b.iter().map(|x| x * 3.3).collect();
        for i in (0..v.len()).step_by(1999) {
            v[i] += 7.0;
        }
        inside(&v, 0.5, 2.8, "spikes");
        // an open drain with a weak pull-up: the clock's rises get to 78 % and 57 % of the supply
        for (tau, top) in [(6.6, 2.5), (12.0, 1.8)] {
            let mut x = 0.0;
            let v: Vec<f64> = (0..20_000)
                .map(|i| {
                    let up = (i / 10) % 2 == 1;
                    x += if up { (3.3 - x) / tau } else { -x * 0.95 };
                    x
                })
                .collect();
            inside(&v, 0.1, top, "a weak pull-up");
        }
        // a busy clock whose rises never level off, and a chip select's one window: two changes
        let mut x = 0.0;
        let v: Vec<f64> = (0..20_000)
            .map(|i| {
                x += if (i / 50) % 2 == 1 { (3.3 - x) / 30.0 } else { -x * 0.3 };
                x + r.normal() * 0.03
            })
            .collect();
        inside(&v, 0.3, 2.0, "slow rises");
        let v: Vec<f64> = (0..20_000)
            .map(|i| if i / 3000 == 2 { 0.0 } else { 3.3 } + r.normal() * 0.03)
            .collect();
        inside(&v, 1.0, 2.3, "a select");
        // its supply sagging by 15 % now and then, low for a twentieth or a third of the time
        for (short, what) in [(1, "a word while the supply sags"), (6, "words while it does")] {
            let v: Vec<f64> = (0..20_000)
                .map(|i| {
                    let up = if i % 4000 < 200 * short { b[i % 4000] } else { 1.0 };
                    let top = if (i / 2500) % 2 == 1 { 2.8 } else { 3.3 };
                    up * top + r.normal() * 0.03
                })
                .collect();
            inside(&v, 0.8, 2.4, what);
        }
        let v: Vec<f64> = (0..20_000)
            .map(|i| match (i / 1500, (i / 2500) % 2) {
                (2, _) => 0.0,
                (_, 1) => 2.8,
                _ => 3.3,
            })
            .collect();
        inside(&v, 0.8, 2.4, "a select while it does");
    }

    #[test]
    fn what_is_no_digital_signal_gets_none() {
        let mut r = Rng(5);
        let n = 20_000;
        let of = |f: &mut dyn FnMut(f64) -> f64| (0..n).map(|i| f(i as f64)).collect::<Vec<f64>>();
        for (what, v) in [
            ("a sine", of(&mut |t| 1.65 + 1.65 * (t / 50.0).sin())),
            ("a triangle", of(&mut |t| 3.3 * ((t % 200.0) / 100.0 - 1.0).abs())),
            ("a ramp", of(&mut |t| 3.3 * (t % 200.0) / 200.0)),
            (
                "a sound",
                of(&mut |t| (t / 13.0).sin() + (t / 29.0).sin() + (t / 57.0).sin()),
            ),
            ("a supply", of(&mut |_| 3.3)),
            (
                "a ripple of 50 mV",
                of(&mut |t| 3.3 + if t % 40.0 < 20.0 { 0.05 } else { 0.0 }),
            ),
            (
                "a supply switched on",
                of(&mut |t| 3.3 * (1.0 - (-(t - 5000.0).max(0.0) / 800.0).exp())),
            ),
            (
                "a supply that dips",
                of(&mut |t| if (5000.0..7000.0).contains(&t) { 2.2 } else { 3.3 }),
            ),
            ("noise", of(&mut |_| r.normal())),
            ("four levels", of(&mut |t| ((t / 20.0).floor() * 7.0 % 4.0).floor())),
        ] {
            assert_eq!(auto(&v), None, "{what}");
        }
    }

    #[test]
    fn a_line_of_the_recording_is_known_again() {
        let own = Line {
            name: "SCL".into(),
            initial: 1,
            edges: (1..100).map(|i| i * 100).collect(),
            step: 1,
            phase: 0,
            reduction: None,
            acquisition: Default::default(),
        };
        let made = |edges: Vec<i64>, initial| Line {
            edges,
            initial,
            ..own.clone()
        };
        // each change a little later (another threshold), one lost at the end
        assert!(same_signal(
            &made((1..99).map(|i| i * 100 + 12).collect(), 1),
            &own,
            1.0
        ));
        // the other way up, another rate, a line that does not change
        assert!(!same_signal(&made(own.edges.clone(), 0), &own, 1.0));
        assert!(!same_signal(&made((1..100).map(|i| i * 137).collect(), 1), &own, 1.0));
        assert!(!same_signal(&made(vec![], 1), &own, 1.0));
        // it rings: each change there and back once more, on either of the two
        let ringing = made((1..100).flat_map(|i| [i * 100, i * 100 + 3, i * 100 + 5]).collect(), 1);
        assert!(same_signal(&ringing, &own, 1.0) && same_signal(&own, &ringing, 1.0));
        // a line that rings as much and is another's: a third of a half period later, the other way up
        let late = made(ringing.edges.iter().map(|e| e + 33).collect(), 1);
        assert!(!same_signal(&late, &own, 1.0));
        assert!(!same_signal(&made(ringing.edges.clone(), 0), &own, 1.0));
    }

    fn trace(values: Vec<f64>) -> Analog {
        Analog {
            name: "A0".into(),
            encoding: "analog-f32".into(),
            rate_hz: (1_000_000, 1),
            t0_ticks: (0, 1),
            width: 32,
            value_bits: None,
            zero: None,
            scale_nv: None,
            unit: "V".into(),
            values,
            acquisition: Default::default(),
        }
    }

    #[test]
    fn a_current_is_no_digital_signal() {
        // a board that sleeps and wakes: two levels of what it draws
        let mut a = trace((0..4000).map(|k| if k / 100 % 2 == 0 { 0.4 } else { 3.1 }).collect());
        assert!(auto_logic(&a, (1_000_000, 1), &[]).is_some());
        a.unit = "A".into();
        assert!(auto_logic(&a, (1_000_000, 1), &[]).is_none());
    }

    #[test]
    fn hysteresis_makes_one_edge_of_a_noisy_slow_one() {
        let a = trace(vec![0.0, 0.0, 1.0, 1.6, 1.4, 1.7, 2.5, 3.3, 3.3, 1.0, 0.2, 0.0]);
        let l = to_logic(&a, (10_000_000, 1), 0.8, 2.0).unwrap();
        // 1.7 -> 2.5 crosses 2.0 at 3/8 of a sample (tick 53.75); 1.0 -> 0.2 crosses 0.8 at 1/4 (tick 92.5)
        assert_eq!((l.initial, l.edges.clone(), l.step, l.phase), (0, vec![54, 93], 10, 0));
        assert_eq!(schmitt(&[1.0, 1.0], 0.8, 2.0), vec![0, 0]);
    }
}
