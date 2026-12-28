//! What a digital line's voltage tells beside its bits: the levels it rests at, how long it takes to rise, how far it
//! swings past its levels. From the samples the line was made of, once for a line; `findings` says which of it is worth
//! a look, with the bus the line is on.

use std::collections::BTreeMap;
use wireskein_io::{Analog, Line};

/// What a part's voltages tell.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Volts {
    /// the facts of each line made of a voltage, by the line's name
    pub lines: BTreeMap<String, Facts>,
    /// where a supply falls and comes back, in time order
    pub dips: Vec<Dip>,
    /// where a line goes up and down with the mains, in time order
    pub hums: Vec<Hum>,
}

/// A line that nobody drives, moved by the mains' field.
#[derive(Clone, Debug, PartialEq)]
pub struct Hum {
    pub line: String,
    pub at: (i64, i64),
    /// 50 or 60
    pub hz: u32,
}

/// The mains, this near; so many waves of it at least, each this near the others.
const MAINS: ([u32; 2], f64, usize, f64) = ([50, 60], 0.02, 4, 0.15);
/// A wave is this share of the time in the middle three fifths of its swing, or more (a sine 0.41, a square wave of an
/// output 0), and none of an alternating voltage's own: it stays above this many volts.
const WAVE: (f64, f64) = (0.15, -0.6);

/// Where a line's voltage goes up and down with the mains, and slowly: a pin that nothing drives.
pub fn hums(line: &str, x: &Samples, initial: u8, edges: &[i64], tick_hz: f64) -> Vec<Hum> {
    let rises: Vec<i64> = edges.iter().skip((initial & 1) as usize).step_by(2).copied().collect();
    let near = |w: &[i64], hz: u32, by: f64| ((w[1] - w[0]) as f64 * hz as f64 / tick_hz - 1.0).abs() <= by;
    let mut out: Vec<Hum> = vec![];
    let mut i = 0;
    while i + MAINS.2 < rises.len() && out.len() < DIPS {
        let found = MAINS.0.into_iter().find_map(|hz| {
            let n = rises[i..].windows(2).take_while(|w| near(w, hz, MAINS.3)).count();
            let whole = [0, (rises[i + n] - rises[i]) / n.max(1) as i64];
            (n >= MAINS.2 && near(&whole, hz, MAINS.1)).then_some((hz, n))
        });
        let Some((hz, n)) = found else {
            i += 1;
            continue;
        };
        let at = (rises[i], rises[i + n]);
        let of = |t: i64| (((t as f64 - x.t0) / x.per).round().max(0.0) as usize).min(x.n);
        let every = ((of(at.1) - of(at.0)) / SAMPLES).max(1);
        let mut v: Vec<f64> = (of(at.0)..of(at.1)).step_by(every).map(x.at).collect();
        v.sort_by(f64::total_cmp);
        if let [low, .., high] = v[..] {
            let share = |a: f64| v.partition_point(|&y| y < low + a * (high - low));
            if (share(0.8) - share(0.2)) as f64 >= WAVE.0 * v.len() as f64 && low > WAVE.1 {
                out.push(Hum {
                    line: line.to_string(),
                    at,
                    hz,
                });
            }
        }
        i += n;
    }
    out
}

/// A supply that falls for a while.
#[derive(Clone, Debug, PartialEq)]
pub struct Dip {
    pub line: String,
    /// from where it leaves its usual voltage to where it is back, in ticks
    pub at: (i64, i64),
    /// the lowest it gets, and what it is otherwise
    pub volts: f64,
    pub usual: f64,
}

/// A supply is back at this share of its usual voltage; fallen under the second (a chip of 3.3 V +-10 % is told to work
/// down to there).
const BACK: f64 = 0.96;
const FALLEN: f64 = 0.9;
/// The least a supply is, in volts; dips told of a line at most.
const SUPPLY: f64 = 1.0;
const DIPS: usize = 100;

/// Whether a line is a supply by its name: `3V3`, `+5V`, `3.3V`, `VCC`, `VDD_IO`, `VBAT`, `A0 VCC` (nothing else in it: a
/// `5V OUTPUT` is an output).
pub fn a_supply(name: &str) -> bool {
    let name = name.to_uppercase();
    let volts = |w: &str| {
        let w = w.trim_start_matches('+');
        w.matches('V').count() == 1
            && w.starts_with(|c: char| c.is_ascii_digit())
            && w.chars().all(|c| c.is_ascii_digit() || c == 'V' || c == '.')
    };
    const RAILS: [&str; 13] = [
        "VCC", "VDD", "VBAT", "VBUS", "VIN", "VSYS", "VMOT", "VM", "AVDD", "DVDD", "AVCC", "IOVDD", "SUPPLY",
    ];
    const BESIDE: [&str; 4] = ["RAIL", "IO", "CORE", "POWER"];
    let input = |w: &str| {
        let n = w.trim_start_matches(|c: char| c.is_ascii_alphabetic());
        n.len() < w.len() && !n.is_empty() && n.len() <= 2 && n.chars().all(|c| c.is_ascii_digit())
    };
    let words = || {
        name.split([' ', '_', '-', ':', '(', ')', '/'])
            .filter(|w| !w.is_empty())
    };
    let rail = |w: &str| {
        volts(w)
            || RAILS
                .iter()
                .any(|r| w.strip_prefix(r).is_some_and(|n| n.chars().all(|c| c.is_ascii_digit())))
    };
    words().any(rail) && words().all(|w| rail(w) || BESIDE.contains(&w) || input(w))
}

/// Where a supply falls and comes back. (One that never comes back was switched off, one not yet there on.)
pub fn dips(line: &str, x: &Samples) -> Vec<Dip> {
    let most = (0..x.n).map(x.at).filter(|v| v.is_finite()).fold(0.0, f64::max);
    // (what it is while it is on, a sample of many)
    let every = (x.n / SAMPLES).max(1);
    let mut on: Vec<f64> = (0..x.n).step_by(every).map(x.at).filter(|&v| v > most / 2.0).collect();
    let Some(usual) = median(&mut on).filter(|&u| u >= SUPPLY) else {
        return vec![];
    };
    let tick = |i: usize| (x.t0 + i as f64 * x.per).round() as i64;
    let (mut out, mut left, mut lowest): (Vec<Dip>, Option<usize>, f64) = (vec![], None, usual);
    for i in 0..x.n {
        let v = (x.at)(i);
        if v >= BACK * usual {
            if let Some(s) = left
                && lowest < FALLEN * usual
            {
                out.push(Dip {
                    line: line.to_string(),
                    at: (tick(s), tick(i)),
                    volts: lowest,
                    usual,
                });
                if out.len() == DIPS {
                    break;
                }
            }
            (left, lowest) = (Some(i), usual);
        } else {
            lowest = lowest.min(v);
        }
    }
    out
}

/// A line's samples: sample i at `t0 + i * per` ticks.
pub struct Samples<'a> {
    pub n: usize,
    pub at: &'a dyn Fn(usize) -> f64,
    pub t0: f64,
    pub per: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Facts {
    /// the levels it rests at when low and when high: the middle one of its runs' last halves
    pub low: f64,
    pub high: f64,
    /// some of its lows, and of its highs, at a level of their own on the way to the other (another output against them)
    pub apart: [Option<Apart>; 2],
    /// where its longest whole run at that low and at that high is, in ticks
    pub low_at: (i64, i64),
    pub high_at: (i64, i64),
    /// its rises, from 30 to 70 % of the way between the levels (None: too few samples in one to tell)
    pub rise: Option<Rise>,
    /// it rings: after an edge it swings past its level and back (None: by less than `RINGS` in all)
    pub ringing: Option<Ringing>,
}

/// The lows (or highs) of a line that rest away from its others.
#[derive(Clone, Debug, PartialEq)]
pub struct Apart {
    /// their level: the middle one
    pub volts: f64,
    pub runs: usize,
    /// the most of them with none of the usual ones between, in ticks
    pub at: (i64, i64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Rise {
    /// the middle one, in ticks
    pub ticks: f64,
    /// where the slowest is, in ticks
    pub at: (i64, i64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Ringing {
    /// after how many of its edges
    pub edges: usize,
    /// the widest swing, in volts: from the furthest past the level to the furthest back
    pub volts: f64,
    /// where that is: from the edge to where it stays near its level
    pub at: (i64, i64),
}

/// Ringing counts from this share of the way between the levels, past one and back together: a good line on a scope's
/// probe swings by a fifth. (An input's protection holds the swing past a level to 0.7 V; the way back it does not.)
pub const RINGS: f64 = 0.4;
/// The least of it past the level: a dip alone is something else.
const PAST: f64 = 0.1;
/// Changes at one edge at most: more are not its ringing.
const CROSSINGS: usize = 24;
/// Settled: within this share of its level.
const SETTLED: f64 = 0.15;
/// Runs looked at in a line at most, spread over it; samples of one at most.
const RUNS: usize = 4000;
/// Lows (or highs) rest away from the others from this share of the swing on, each of them level within this much, and
/// so many of them at least.
const APART: f64 = 0.15;
const LEVEL: f64 = 0.05;
const APARTS: usize = 3;
const SAMPLES: usize = 4096;
/// Samples a run needs to tell its level; samples a rise needs to tell its time.
const LEAST_RUN: usize = 4;
const LEAST_RISE: f64 = 3.0;

fn median(v: &mut [f64]) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    let k = v.len() / 2;
    Some(*v.select_nth_unstable_by(k, f64::total_cmp).1)
}

/// The middle of `v` ((value, weight)) by weight.
fn weighted(v: &mut [(f64, f64)]) -> Option<f64> {
    v.sort_by(|a, b| a.0.total_cmp(&b.0));
    let half = v.iter().map(|x| x.1).sum::<f64>() / 2.0;
    let mut sum = 0.0;
    v.iter()
        .find(|x| {
            sum += x.1;
            sum >= half
        })
        .map(|x| x.0)
}

/// The facts of a line that changes at `edges` (ticks) from `initial`; None where it does not rest at two levels long
/// enough to tell them.
pub fn facts(x: &Samples, initial: u8, edges: &[i64]) -> Option<Facts> {
    let index = |t: i64| (((t as f64 - x.t0) / x.per).ceil().max(0.0) as usize).min(x.n);
    let tick = |i: f64| x.t0 + i * x.per;
    // the runs between the edges: (its first sample, one past its last, its level)
    let runs = edges.len() + 1;
    let run = |k: usize| {
        let a = if k == 0 { 0 } else { index(edges[k - 1]) };
        let b = edges.get(k).map_or(x.n, |&e| index(e));
        (a, b.max(a), (initial as usize + k) % 2)
    };
    let step = runs.div_ceil(RUNS).max(1);
    // (an odd step, so highs and lows are both met)
    let step = step + usize::from(step > 1 && step.is_multiple_of(2));
    let looked = || (0..runs).step_by(step);

    // where it rests, by how long it does: a run too short to get there says little
    let mut rests: [Vec<(f64, f64)>; 2] = [vec![], vec![]];
    let mut longest = [(0i64, 0i64); 2];
    // (each run's level, and how far it moves while it rests, by the run)
    let mut flat: [Vec<(f64, f64, usize)>; 2] = [vec![], vec![]];
    for k in looked() {
        let (a, b, l) = run(k);
        if b - a < LEAST_RUN {
            continue;
        }
        // (its last half, 64 samples spread over it: its very end may be on the way to the next level already)
        let half = a + (b - a) / 2;
        let mut v: Vec<f64> = (half..b)
            .step_by((b - half).div_ceil(64))
            .map(x.at)
            .filter(|v| v.is_finite())
            .collect();
        let (least, most) = (v.iter()).fold((f64::INFINITY, f64::NEG_INFINITY), |r, &x| (r.0.min(x), r.1.max(x)));
        if let Some(v) = median(&mut v) {
            rests[l].push((v, (b - a) as f64));
            flat[l].push((v, most - least, k));
        }
        if k > 0 && k < edges.len() && edges[k] - edges[k - 1] > longest[l].1 - longest[l].0 {
            longest[l] = (edges[k - 1], edges[k]);
        }
    }
    let [lows, highs] = &mut rests;
    let (low, high) = (weighted(lows)?, weighted(highs)?);
    let swing = high - low;
    if swing <= 0.0 {
        return None;
    }
    // (lows at two levels: the lower one is what a low is, however long the others are; of highs the higher one)
    let further = |l: usize, usual: f64| {
        let off = |v: f64| if l == 0 { usual - v } else { v - usual };
        let rests = flat[l].iter().filter(|f| f.1 <= LEVEL * swing);
        let mut there: Vec<f64> = rests.map(|f| f.0).filter(|&v| off(v) >= APART * swing).collect();
        if there.len() < APARTS { None } else { median(&mut there) }
    };
    let (low, high) = (further(0, low).unwrap_or(low), further(1, high).unwrap_or(high));
    let swing = high - low;

    let bounds = |k: usize| {
        let tick = |i: usize| (x.t0 + i as f64 * x.per).round() as i64;
        let from = if k == 0 { tick(0) } else { edges[k - 1] };
        (from, edges.get(k).copied().unwrap_or_else(|| tick(x.n)))
    };
    // (its longest run at that level)
    let at_level = |l: usize| {
        let near = |v: f64| (v - [low, high][l]).abs() <= APART / 2.0 * swing;
        flat[l]
            .iter()
            .filter(|f| near(f.0) && f.2 > 0 && f.2 < edges.len())
            .map(|f| bounds(f.2))
            .max_by_key(|at| (at.1 - at.0, -at.0))
            .unwrap_or(longest[l])
    };
    let apart = [0, 1].map(|l: usize| {
        let off = |v: f64| if l == 0 { v - low } else { high - v };
        let mut volts = vec![];
        let (mut now, mut best): (Vec<usize>, Vec<usize>) = (vec![], vec![]);
        for &(v, moves, k) in &flat[l] {
            if off(v) < APART * swing {
                now.clear();
            } else if moves <= LEVEL * swing {
                volts.push(v);
                now.push(k);
                if now.len() > best.len() {
                    best.clone_from(&now);
                }
            }
        }
        let at = (bounds(*best.first()?).0, bounds(*best.last()?).1);
        let runs = volts.len();
        let volts = median(&mut volts)?;
        (best.len() >= APARTS).then_some(Apart { volts, runs, at })
    });

    // a run that settles: most of it near its level (one of ringing passes through)
    let settles = |k: usize| {
        let (a, b, l) = run(k);
        let level = [low, high][l];
        let n = (b - a).min(SAMPLES);
        let near = (b - n..b).filter(|&i| ((x.at)(i) - level).abs() <= SETTLED * swing);
        n >= 2 * LEAST_RUN && 2 * near.count() >= n
    };

    let mut rises = vec![];
    let mut slowest: Option<(f64, (i64, i64))> = None;
    let mut ringing: Option<Ringing> = None;
    for k in looked() {
        let (a, b, l) = run(k);
        if k == 0 || b <= a {
            continue;
        }
        if l == 1 {
            let from = run(k - 1).0;
            let (l30, l70) = (low + 0.3 * swing, low + 0.7 * swing);
            // back from the edge to the last sample under 30 %, on to the first over 70 %; each crossing between two
            let under = (from..a).rev().take(SAMPLES).find(|&i| (x.at)(i) <= l30);
            let over = (a..b).take(SAMPLES).find(|&i| (x.at)(i) >= l70);
            if let (Some(u), Some(o)) = (under, over)
                && o > u
            {
                let crossing = |i: usize, level: f64| {
                    let (p, q) = ((x.at)(i - 1), (x.at)(i));
                    (i - 1) as f64 + ((level - p) / (q - p)).clamp(0.0, 1.0)
                };
                let (p, q) = (crossing(u + 1, l30), crossing(o, l70));
                let ticks = (q - p) * x.per;
                rises.push(ticks);
                if slowest.is_none_or(|s| ticks > s.0) {
                    slowest = Some((ticks, (tick(p).round() as i64, tick(q).round() as i64)));
                }
            }
        }
        // from a level it rests at to the next it rests at: how far past that one and back it swings on the way (the
        // changes between are the threshold crossed again)
        if !settles(k - 1) {
            continue;
        }
        let Some(end) = (k..runs.min(k + CROSSINGS)).find(|&m| settles(m)) else {
            continue;
        };
        let (z, b, l) = run(end);
        if 2 * (z - a) > b - z {
            continue;
        }
        let (level, sign) = if l == 1 { (high, 1.0) } else { (low, -1.0) };
        let (mut far, mut back, mut until) = (0.0f64, 0.0f64, a);
        // (the last samples of the run are on their way to the next level)
        for i in (a..b - (b - z) / 4).take(SAMPLES) {
            let off = ((x.at)(i) - level) * sign;
            far = far.max(off);
            if far > PAST * swing {
                back = back.max(-off);
            }
            if off.abs() > SETTLED * swing {
                until = i;
            }
        }
        if far > PAST * swing && far + back > RINGS * swing {
            let p = ringing.get_or_insert(Ringing {
                edges: 0,
                volts: 0.0,
                at: (0, 0),
            });
            p.edges += 1;
            if far + back > p.volts {
                p.volts = far + back;
                p.at = (edges[k - 1], tick(until as f64).round() as i64);
            }
        }
    }
    let rise = median(&mut rises)
        .filter(|r| *r >= LEAST_RISE * x.per)
        .zip(slowest)
        .map(|(ticks, (_, at))| Rise { ticks, at });
    Some(Facts {
        low,
        high,
        apart,
        low_at: at_level(0),
        high_at: at_level(1),
        rise,
        ringing,
    })
}

/// The facts of the lines made of a recording's voltages (`analog::to_logic`: by the channels' names), those in volts.
pub fn of_lines(lines: &[Line], analog: &[Analog], tick_hz: (i64, i64)) -> Volts {
    let mut out = Volts::default();
    for a in analog.iter().filter(|a| a.unit == "V") {
        let per = crate::analog::ticks_per_sample(tick_hz, a);
        let t0 = a.t0_ticks.0 as f64 / a.t0_ticks.1 as f64;
        if a_supply(&a.name)
            && let Some(v) = a.volts()
        {
            out.dips.extend(dips(
                &a.name,
                &Samples {
                    n: v.len(),
                    at: &|i| v[i],
                    t0,
                    per,
                },
            ));
        }
        let Some(l) = lines
            .iter()
            .find(|l| l.name == a.name && l.acquisition.contains_key("threshold_v"))
        else {
            continue;
        };
        let Some(v) = a.volts() else { continue };
        let x = Samples {
            n: v.len(),
            at: &|i| v[i],
            t0,
            per,
        };
        let rate = tick_hz.0 as f64 / tick_hz.1 as f64;
        out.hums.extend(hums(&l.name, &x, l.initial, &l.edges, rate));
        if let Some(f) = facts(&x, l.initial, &l.edges) {
            out.lines.insert(l.name.clone(), f);
        }
    }
    out.dips.sort_by_key(|d| d.at);
    out.hums.sort_by_key(|h| h.at);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_supply_that_falls() {
        for n in [
            "3V3", "+5V", "3.3V", "VCC", "vdd_io", "A0 VCC", "VCC2", "VBAT", "5V RAIL", "CH1 12V",
        ] {
            assert!(a_supply(n), "{n}");
        }
        for n in [
            "5V OUTPUT",
            "V",
            "VIDEO",
            "VSYNC",
            "3.3V PIN",
            "OUT",
            "A0",
            "VOUT",
            "SDA",
            "WITH 1k + 2k",
            "",
        ] {
            assert!(!a_supply(n), "{n}");
        }
        // on at sample 100; to 2.4 V, to 3.1 V (nothing), to 2.9 V; off at 900
        let v = |i: usize| match i {
            0..100 | 900.. => 0.0,
            300..310 => 2.4,
            400..410 => 3.1,
            500..530 => 2.9,
            _ => 3.3,
        };
        let x = Samples {
            n: 1000,
            at: &v,
            t0: 5.0,
            per: 2.0,
        };
        let d = dips("3V3", &x);
        assert_eq!(
            d.iter().map(|d| (d.at, d.volts)).collect::<Vec<_>>(),
            [((603, 625), 2.4), ((1003, 1065), 2.9)]
        );
        assert_eq!(d[0].usual, 3.3);
    }

    #[test]
    fn a_pin_that_nothing_drives() {
        // (1 kHz: 50 Hz for 10 waves, then held low)
        let wave = |i: usize| (i as f64 / 1000.0 * 50.0 * std::f64::consts::TAU).sin();
        let of = |v: &dyn Fn(usize) -> f64| {
            let up = |i: usize| v(i) > 1.6;
            let edges: Vec<i64> = (1..300).filter(|&i| up(i) != up(i - 1)).map(|i| i as i64).collect();
            let x = Samples {
                n: 300,
                at: v,
                t0: 0.0,
                per: 1.0,
            };
            hums("BUTTON", &x, up(0) as u8, &edges, 1000.0)
        };
        let loose = of(&|i| if i < 200 { 1.65 + 1.3 * wave(i) } else { 0.0 });
        assert_eq!((loose.len(), loose[0].hz), (1, 50));
        assert!(loose[0].at.0 < 25 && loose[0].at.1 > 175, "{loose:?}");
        // a servo's pulses, a square wave of 50 Hz, the mains itself
        assert!(of(&|i| if i % 20 < 2 { 3.3 } else { 0.0 }).is_empty());
        assert!(of(&|i| if i % 20 < 10 { 3.3 } else { 0.0 }).is_empty());
        assert!(of(&|i| 5.0 * wave(i)).is_empty());
    }

    /// A square wave of 100 samples a level, `shape(k)` its way from one level to the other k samples after an edge
    /// (0: still at the last, 1: at the new).
    fn wave(low: f64, high: f64, shape: impl Fn(usize) -> f64) -> (Vec<f64>, Vec<i64>) {
        let v = (0..1000)
            .map(|i| {
                let (from, to) = if (i / 100) % 2 == 1 { (low, high) } else { (high, low) };
                if i < 100 {
                    low
                } else {
                    from + (to - from) * shape(i % 100)
                }
            })
            .collect::<Vec<f64>>();
        // where it is past the middle
        let mid = (low + high) / 2.0;
        let edges = (1..1000)
            .filter(|&i| (v[i] > mid) != (v[i - 1] > mid))
            .map(|i| i as i64 * 10);
        let edges = edges.collect();
        (v, edges)
    }
    fn of(w: &(Vec<f64>, Vec<i64>)) -> Facts {
        let x = Samples {
            n: w.0.len(),
            at: &|i| w.0[i],
            t0: 0.0,
            per: 10.0,
        };
        facts(&x, 0, &w.1).unwrap()
    }

    #[test]
    fn lows_that_another_output_pulls_up() {
        // twenty runs of 100 samples, high and low in turn; the lows of the runs 7 to 13 at 1.27 V
        let v: Vec<f64> = (0..2000)
            .map(|i| match i / 100 {
                k if k % 2 == 0 => 3.3,
                7..=13 => 1.27,
                _ => 0.0,
            })
            .collect();
        let edges: Vec<i64> = (1..20).map(|k| k * 1000).collect();
        let x = Samples {
            n: v.len(),
            at: &|i| v[i],
            t0: 0.0,
            per: 10.0,
        };
        let f = facts(&x, 1, &edges).unwrap();
        let [low, high] = f.apart;
        assert_eq!((f.low, high), (0.0, None));
        let low = low.unwrap();
        assert_eq!((low.volts, low.runs, low.at), (1.27, 4, (7000, 14_000)));
        // the same where it is low there for most of the time, and one of the good lows is the longest
        let (mut v, mut edges) = (vec![], vec![]);
        for (low, n) in [
            (1.27, 200),
            (1.27, 200),
            (1.27, 200),
            (1.27, 200),
            (0.0, 100),
            (0.0, 300),
            (0.0, 100),
        ] {
            v.extend([3.3; 100]);
            edges.push(v.len() as i64);
            v.extend(vec![low; n]);
            edges.push(v.len() as i64);
        }
        v.extend([3.3; 100]);
        let x = Samples {
            n: v.len(),
            at: &|i| v[i],
            t0: 0.0,
            per: 1.0,
        };
        let f = facts(&x, 1, &edges).unwrap();
        assert_eq!((f.low, f.low_at), (0.0, (1500, 1800)));
        assert_eq!(
            f.apart[0].as_ref().map(|a| (a.volts, a.runs, a.at)),
            Some((1.27, 4, (100, 1200)))
        );
    }

    #[test]
    fn levels_a_slow_rise_and_a_swing_past_them() {
        // at once from level to level: no rise to tell, nothing past
        let f = of(&wave(0.0, 3.3, |_| 1.0));
        assert_eq!((f.low, f.high, f.rise, f.ringing), (0.0, 3.3, None, None));
        assert_eq!(f.low_at.1 - f.low_at.0, 1000);
        // a resistor and a capacitor of 10 samples: 30 to 70 % in ln(7/3) of them
        let f = of(&wave(0.2, 3.3, |k| 1.0 - (-(k as f64) / 10.0).exp()));
        let r = f.rise.unwrap();
        assert!((r.ticks / 100.0 - (7.0f64 / 3.0).ln()).abs() < 0.02, "{r:?}");
        assert!((f.low - 0.2).abs() < 0.05 && (f.high - 3.3).abs() < 0.05 && f.ringing.is_none());
        // ringing: 60 % past at first, gone in a few turns
        let ring = |k: usize| 1.0 - (-(k as f64) / 12.0).exp() * (k as f64 / 2.0).cos();
        let p = of(&wave(0.0, 3.3, ring)).ringing.unwrap();
        assert!(p.edges == 9 && p.volts > 2.5 && p.volts < 3.5, "{p:?}");
        assert!(p.at.1 - p.at.0 > 100 && p.at.1 - p.at.0 < 400, "{p:?}");
        // held to 0.7 V past the levels by the input, and crossing the threshold again on its way back
        let mut w = wave(0.0, 3.3, |k| 1.0 - (-(k as f64) / 20.0).exp() * (k as f64 / 2.0).cos());
        w.0.iter_mut().for_each(|v| *v = v.clamp(-0.7, 4.0));
        assert!(w.1.len() > 9);
        let f = of(&w);
        assert!((f.low.abs(), (f.high - 3.3).abs()) < (0.1, 0.1), "{f:?}");
        assert_eq!(f.ringing.unwrap().edges, 9);
        // a probe's swing of a fifth is none, nor is a line too slow to get to its high in most of its runs
        let little = |k: usize| 1.0 - (-(k as f64) / 3.0).exp() * (k as f64 / 2.0).cos();
        assert_eq!(of(&wave(0.0, 3.3, little)).ringing, None);
        let (mut v, mut edges, mut at) = (vec![], vec![], 0.0f64);
        for (i, long) in [400, 60, 30, 60, 30, 60, 30, 60, 30, 400].into_iter().enumerate() {
            for _ in 0..long {
                let was = at;
                at = if i % 2 == 0 { at + (3.3 - at) / 40.0 } else { 0.05 };
                if (was > 1.65) != (at > 1.65) {
                    edges.push(v.len() as i64 * 10);
                }
                v.push(at);
            }
        }
        let f = of(&(v, edges));
        assert!(f.low < 0.3 && f.high > 3.0 && f.ringing.is_none(), "{f:?}");
        // finely sampled, the way up through the threshold as long as 200 samples: its low is where it rests
        let v: Vec<f64> = (0..9000)
            .map(|i| match i % 3000 {
                k if k < 1000 => 3.3 * (1.0 - (-(k as f64) / 300.0).exp()),
                _ => 0.1,
            })
            .collect();
        let edges = (1..9000)
            .filter(|&i| (v[i] > 1.65) != (v[i - 1] > 1.65))
            .map(|i| i as i64 * 10);
        let edges = edges.collect();
        assert_eq!(of(&(v, edges)).low, 0.1);
        // a line that never changes tells nothing
        let flat = Samples {
            n: 100,
            at: &|_| 3.3,
            t0: 0.0,
            per: 1.0,
        };
        assert_eq!(facts(&flat, 1, &[]), None);
    }
}
