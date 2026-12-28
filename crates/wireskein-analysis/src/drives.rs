//! Motors by the lines that drive them or come back from them (docs/analysis-format.md §4.3; Python's
//! `_engine/drives.py`): the two halves of a bridge, the three Hall sensors of a brushless motor, a stepper driver's
//! STEP and DIR.

use serde_json::{Value, json};
use wireskein_io::Line;

/// The changes of a line looked at, from its first.
const MOST: usize = 100_000;
/// The two halves of a bridge: so many periods and more; both are off between them for this share of a period at most;
/// this share of the times one goes off the other comes on next.
const BRIDGE: (usize, f64, f64) = (20, 0.1, 0.9);
/// The three bridges of a motor's three phases: their frequencies this near.
const PHASES: f64 = 1.01;
/// Three Hall sensors: so many steps and more, this share of them to the next or the one before; changes this near (of a
/// step) are of one step.
const HALLS: (usize, f64, f64) = (18, 0.95, 0.2);
/// ... where in an electrical turn they are, a bit each.
const RING: [u8; 6] = [1, 3, 2, 6, 4, 5];
/// A stepper driver's lines by their names, and so many steps and more.
const STEP: [&str; 5] = ["step", "stp", "pulse", "puls", "pul"];
const DIR: [&str; 2] = ["direction", "dir"];
const STEPS: usize = 8;

fn edges(l: &Line) -> &[i64] {
    &l.edges[..l.edges.len().min(MOST)]
}

/// A time in s, to a ns.
fn s(ticks: i64, rate: f64) -> f64 {
    (ticks as f64 / rate * 1e9 + 0.5).floor() / 1e9
}

/// The changes of two lines in order: when, whose, and the levels after it.
fn together<'a>(a: &'a Line, b: &'a Line) -> impl Iterator<Item = (i64, bool, [u8; 2])> + 'a {
    let (ea, eb) = (edges(a), edges(b));
    let (mut i, mut j, mut at) = (0, 0, [a.initial & 1, b.initial & 1]);
    std::iter::from_fn(move || {
        let of_b = match (ea.get(i), eb.get(j)) {
            (Some(x), Some(y)) => y < x,
            (None, None) => return None,
            (x, _) => x.is_none(),
        };
        let t = if of_b { eb[j] } else { ea[i] };
        *(if of_b { &mut j } else { &mut i }) += 1;
        at[of_b as usize] ^= 1;
        Some((t, of_b, at))
    })
}

/// Where both halves of a bridge are on: from where to where. `on`: the level that is on.
pub(crate) fn both_on(a: &Line, b: &Line, on: u8) -> Vec<(i64, i64)> {
    let t: Vec<_> = together(a, b).collect();
    t.windows(2)
        .filter(|w| w[0].2 == [on; 2] && w[1].0 > w[0].0)
        .map(|w| (w[0].0, w[1].0))
        .collect()
}

/// The two halves of a bridge: one on while the other is off, both off for a while between (the dead time). On is high,
/// or low where they are never both high. How often, the least and the most dead time, and how often both were on.
fn bridge(a: &Line, b: &Line, rate: f64) -> Option<Value> {
    let (ea, eb) = (edges(a), edges(b));
    let n = ea.len().min(eb.len());
    if n < 2 * BRIDGE.0 || ea.len().abs_diff(eb.len()) as f64 > 0.1 * n as f64 {
        return None;
    }
    let end = ea[ea.len() - 1].min(eb[eb.len() - 1]);
    let t: Vec<_> = together(a, b).take_while(|x| x.0 <= end).collect();
    let turns = (ea.len() - 1) / 2;
    let period = (ea[2 * turns] - ea[0]) as f64 / turns as f64;
    for on in [1u8, 0] {
        let (mut gaps, mut dead, mut both) = (vec![], 0usize, 0usize);
        for (k, w) in t.windows(2).enumerate().filter(|(_, w)| w[1].0 > w[0].0) {
            both += (w[0].2 == [on; 2]) as usize;
            if k > 0 && w[0].2 == [1 - on; 2] {
                dead += 1;
                // (from one to the other: the changes about it are of two lines)
                if w[0].1 != w[1].1 {
                    gaps.push(w[1].0 - w[0].0);
                }
            }
        }
        gaps.sort_unstable();
        let m = gaps.len();
        if (m as f64) < BRIDGE.2 * n as f64 || (m as f64) < BRIDGE.2 * dead as f64 || 20 * both > m {
            continue;
        }
        if (gaps[(m - 1) / 2] + gaps[m / 2]) as f64 / 2.0 > BRIDGE.1 * period {
            continue;
        }
        // (a pulse left out leaves a longer one)
        let most = gaps[m - 1 - m / 50];
        return Some(json!({"does": "bridge", "freq_hz": rate / period, "on": on,
                           "dead_s": [s(gaps[0], rate), s(most, rate)], "both_on": both}));
    }
    None
}

/// The three Hall sensors of a brushless motor: a third of an electrical turn apart, one of them changing at each step.
/// The steps the way of most and back, the lines in the order they turn, the electrical turns a second.
fn halls(l: [&Line; 3], rate: f64) -> Option<Value> {
    let mut t: Vec<(i64, usize)> = vec![];
    for (k, l) in l.iter().enumerate() {
        t.extend(edges(l).iter().map(|e| (*e, k)));
    }
    if t.len() < HALLS.0 {
        return None;
    }
    t.sort_unstable();
    let mut gaps: Vec<i64> = t.windows(2).map(|w| w[1].0 - w[0].0).collect();
    gaps.sort_unstable();
    let near = HALLS.2 * gaps[gaps.len() / 2] as f64;
    let mut state = (0..3).fold(0u8, |x, k| x | (l[k].initial & 1) << k);
    let (mut states, mut at) = (vec![state], vec![]);
    for c in t.chunk_by(|a, b| (b.0 - a.0) as f64 <= near) {
        state = c.iter().fold(state, |x, e| x ^ 1 << e.1);
        states.push(state);
        at.push(c[0].0);
    }
    let place = |s: &u8| RING.iter().position(|x| x == s);
    let places: Vec<Option<usize>> = states.iter().map(place).collect();
    let by = |d: usize| {
        let step = |w: &&[Option<usize>]| matches!(w, [Some(a), Some(b)] if (b + 6 - a) % 6 == d);
        places.windows(2).filter(step).count()
    };
    let (on, back) = (by(1), by(5));
    if ((on + back) as f64) < HALLS.1 * (places.len() - 1) as f64
        || (0..6).any(|k| !places.contains(&Some(k)))
        || at.len() < HALLS.0
    {
        return None;
    }
    let order = if on >= back { [0, 1, 2] } else { [0, 2, 1] };
    let mut apart: Vec<i64> = at.windows(2).map(|w| w[1] - w[0]).collect();
    apart.sort_unstable();
    let few = apart.len() / 50;
    let turns = |x: i64| rate / (6 * x.max(1)) as f64;
    Some(
        json!({"does": "halls", "order": order.map(|k| l[k].name.clone()), "steps": [on.max(back), on.min(back)],
                "freq_hz": [turns(apart[apart.len() - 1 - few]), turns(apart[few])]}),
    )
}

/// What a name has before and after one of `words`, in small letters; None: none of them.
fn about(name: &str, words: &[&str]) -> Option<(String, String)> {
    let name = name.to_lowercase();
    words
        .iter()
        .filter_map(|w| Some((name.find(w)?, w.len())))
        .min_by_key(|(at, long)| (*at, usize::MAX - long))
        .map(|(at, long)| (name[..at].into(), name[at + long..].into()))
}

/// A stepper driver's STEP and DIR, by their names: the steps while DIR is high and while it is low, how fast the
/// fastest come.
fn step_and_dir(step: &Line, way: &Line, rate: f64) -> Option<Value> {
    if about(&step.name, &STEP)? != about(&way.name, &DIR)? {
        return None;
    }
    let e: Vec<i64> = edges(step)
        .iter()
        .skip((step.initial & 1) as usize)
        .step_by(2)
        .copied()
        .collect();
    if e.len() < STEPS || way.edges.len() > e.len() {
        return None;
    }
    let turns = edges(way);
    let high = (e.iter())
        .filter(|x| (turns.partition_point(|y| y <= x) as u8 ^ way.initial) & 1 == 1)
        .count();
    let mut d: Vec<i64> = e.windows(2).map(|w| w[1] - w[0]).collect();
    d.sort_unstable();
    Some(json!({"does": "steps", "steps": [high, e.len() - high],
                "most_hz": rate / d[d.len() / 50].max(1) as f64}))
}

/// How long DIR is to be still before a step: the chips on the small boards (DRV8825 650 ns, A4988 200 ns), and the
/// drivers in a case, with optocouplers at their inputs (DM542 5 us).
pub(crate) const DIR_STILL: [f64; 2] = [650e-9, 5e-6];

/// Where DIR changes so shortly before a step that a driver may take the step the other way: (the change, the step,
/// which of `DIR_STILL` is not kept). A step is the edge away from the level STEP rests at.
pub(crate) fn turned_late(step: &Line, way: &Line, rate: f64) -> Vec<(i64, i64, usize)> {
    let e = edges(step);
    let rests_high = step.initial & 1 == 1 && e.len().is_multiple_of(2);
    let skip = usize::from(step.initial & 1 == 1 && !rests_high);
    let steps: Vec<i64> = e.iter().skip(skip).step_by(2).copied().collect();
    // (a time of under five samples says nothing)
    let told = DIR_STILL.map(|s| (s * rate) as i64 >= 5 * step.step.max(way.step).max(1));
    let late = |&d: &i64| {
        let at = *steps.get(steps.partition_point(|&x| x < d))?;
        let k = (0..2).find(|&k| told[k] && ((at - d) as f64) < DIR_STILL[k] * rate)?;
        Some((d, at, k))
    };
    edges(way).iter().filter_map(late).collect()
}

/// Whether a line's name is a fan's tacho.
pub(crate) fn a_tacho(name: &str) -> bool {
    let name = name.to_lowercase();
    name.contains("tach") || name.contains("rpm") || name == "fg"
}

/// The mains' half waves (50 and 60 Hz) this near; so many of them at least, this share of them with one start of the
/// gate; the starts apart by this share of a half wave (two waves of a timer are so far apart always).
const MAINS: ([f64; 2], f64) = ([100.0, 120.0], 0.015);
const FIRED: (usize, f64, f64) = (12, 0.9, 0.02);

/// A dimmer: the mains' zero crossings, and a triac's gate fired some time after each.
fn dimmer(zero: &Line, gate: &Line, rate: f64) -> Option<Value> {
    let starts = |l: &Line| -> Vec<i64> { edges(l).iter().step_by(2).copied().collect() };
    let (z, g) = (starts(zero), starts(gate));
    if z.len() < FIRED.0 || g.len() < FIRED.0 / 2 {
        return None;
    }
    let mut per: Vec<i64> = z.windows(2).map(|w| w[1] - w[0]).collect();
    per.sort_unstable();
    let (half, least, most) = (per[per.len() / 2] as f64, per[0] as f64, per[per.len() - 1] as f64);
    let hz = rate / half;
    let mains = MAINS.0.iter().find(|m| (hz / **m - 1.0).abs() <= MAINS.1)?;
    if least < 0.95 * half || most > 1.05 * half {
        return None;
    }
    let (mut late, mut none) = (vec![], 0);
    for w in z.windows(2) {
        match g[g.partition_point(|&x| x < w[0])..g.partition_point(|&x| x < w[1])] {
            [x] => late.push((x - w[0]) as f64 / half),
            [] => none += 1,
            _ => return None,
        }
    }
    late.sort_by(f64::total_cmp);
    let (first, last) = (*late.first()?, *late.last()?);
    if (none as f64) > (1.0 - FIRED.1) * (z.len() - 1) as f64 || last - first < FIRED.2 {
        return None;
    }
    let power = |x: f64| {
        let p = 1.0 - x + (std::f64::consts::TAU * x).sin() / std::f64::consts::TAU;
        (p.clamp(0.0, 1.0) * 100.0).round() / 100.0
    };
    let delay = [first, last].map(|x| s((x * half).round() as i64, rate));
    Some(json!({"does": "dimmer", "mains_hz": (mains / 2.0) as u32,
                "delay_s": delay,
                "power": [power(last), power(first)]}))
}

/// An entry for each of the lines that are such a set together.
pub(crate) fn find(lines: &[&Line], rate: f64) -> Vec<Value> {
    let free: Vec<&Line> = lines.iter().copied().filter(|l| !l.edges.is_empty()).collect();
    let mut out: Vec<Value> = vec![];
    fn told(out: &mut Vec<Value>, d: &Value, l: &Line, more: &[(&str, &str)]) {
        let mut d = d.clone();
        d["line"] = json!(l.name);
        more.iter().for_each(|(k, v)| d[*k] = json!(v));
        out.push(d);
    }
    let is_free = |out: &[Value], l: &Line| out.iter().all(|d| d["line"] != l.name.as_str());
    for (i, a) in free.iter().enumerate() {
        for (j, b) in free.iter().enumerate() {
            if i != j
                && is_free(&out, a)
                && is_free(&out, b)
                && let Some(d) = step_and_dir(a, b, rate)
            {
                told(&mut out, &d, a, &[("part", "step"), ("with", &b.name)]);
                told(&mut out, &d, b, &[("part", "dir"), ("with", &a.name)]);
            }
            if i != j
                && is_free(&out, a)
                && is_free(&out, b)
                && let Some(d) = dimmer(a, b, rate)
            {
                told(&mut out, &d, a, &[("part", "zero"), ("with", &b.name)]);
                told(&mut out, &d, b, &[("part", "gate"), ("with", &a.name)]);
            }
        }
    }
    for (i, a) in free.iter().enumerate() {
        for (j, b) in free.iter().enumerate().skip(i + 1) {
            for c in &free[j + 1..] {
                let n = [a, b, c].map(|l| l.edges.len());
                let (least, most) = (n[0].min(n[1]).min(n[2]), n[0].max(n[1]).max(n[2]));
                if (most - least) as f64 <= (0.1 * most as f64).max(2.0)
                    && [a, b, c].iter().all(|l| is_free(&out, l))
                    && let Some(d) = halls([a, b, c], rate)
                {
                    [a, b, c].iter().for_each(|l| told(&mut out, &d, l, &[]));
                }
            }
        }
    }
    for (i, a) in free.iter().enumerate() {
        for b in &free[i + 1..] {
            if is_free(&out, a)
                && is_free(&out, b)
                && let Some(d) = bridge(a, b, rate)
            {
                told(&mut out, &d, a, &[("with", &b.name)]);
                told(&mut out, &d, b, &[("with", &a.name)]);
            }
        }
    }
    phases(&mut out);
    out
}

/// Three bridges at one frequency, no more and no fewer: a three-phase motor's, each told which of them it is.
fn phases(out: &mut [Value]) {
    let hz = |d: &Value| d["freq_hz"].as_f64().filter(|_| d["does"] == "bridge");
    let all: Vec<f64> = out.iter().filter_map(hz).collect();
    let (least, most) = (all.iter()).fold((f64::MAX, 0f64), |(a, b), x| (a.min(*x), b.max(*x)));
    if all.len() == 6 && most <= PHASES * least {
        let bridges = out.iter_mut().filter(|d| d["does"] == "bridge");
        bridges.enumerate().for_each(|(k, d)| d["phase"] = json!(k / 2 + 1));
    }
}
