//! Lines that go with a bus and are none of its own: a pulse at each of its transfers (a shift register's latch or
//! load), a level held while it is busy (an RS-485 driver's enable) or while it waits (RTS / CTS). The Python engine
//! has the same (`beside.py`).

use serde_json::{Value, json};

use wireskein_io::Line;

/// Transfers at least; changes of the clock in each (a byte's); a rest this many times its middle run ends one.
const TRANSFERS: usize = 4;
const CHANGES: usize = 16;
const REST: i64 = 4;
/// The pulse takes this share of the rest at most.
const PULSE: f64 = 0.5;
/// Times it is held at least, the other line busy this share of them (the middle one).
const HELD: usize = 3;
const BUSY: f64 = 0.5;
/// A character is so many of the data's shortest runs; so many more may come when told to wait, or before it goes on.
const CHAR: i64 = 12;
const LATE: i64 = 3;
/// Times it is stopped at least, half of them in the middle of a character.
const STOPS: usize = 3;

fn within(e: &[i64], a: i64, b: i64) -> &[i64] {
    &e[e.partition_point(|&x| x < a)..e.partition_point(|&x| x < b)]
}

fn middle(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// A clock's transfers (its first and last change), of as many changes each.
fn transfers(clock: &Line) -> Option<Vec<(i64, i64)>> {
    let e = &clock.edges;
    if e.len() < TRANSFERS * CHANGES {
        return None;
    }
    let mut runs: Vec<i64> = e.windows(2).map(|w| w[1] - w[0]).collect();
    runs.sort_unstable();
    let rest = REST * runs[runs.len() / 2];
    let all: Vec<&[i64]> = e.chunk_by(|a, b| b - a <= rest).collect();
    let n = all[0].len();
    (all.len() >= TRANSFERS && n >= CHANGES && all.iter().all(|t| t.len() == n))
        .then(|| all.iter().map(|t| (t[0], t[n - 1])).collect())
}

/// A pulse of a line between every two of a clock's transfers: how many, how long, low or high, and which it is by.
fn latch(l: &Line, clock: &Line, rate: f64) -> Option<Value> {
    if l.edges.len() < 2 * (TRANSFERS - 1) || l.edges.len() > clock.edges.len() / 4 {
        return None;
    }
    let t = transfers(clock)?;
    if t.iter().any(|&(a, b)| !within(&l.edges, a, b).is_empty()) {
        return None;
    }
    let pulses: Vec<[i64; 4]> = (t.windows(2))
        .map(|g| match *within(&l.edges, g[0].1, g[1].0) {
            [a, b] if (b - a) as f64 <= PULSE * (g[1].0 - g[0].1) as f64 => Some([g[0].1, a, b, g[1].0]),
            _ => None,
        })
        .collect::<Option<_>>()?;
    let of = |f: fn(&[i64; 4]) -> i64| middle(pulses.iter().map(|p| f(p) as f64).collect());
    let changes = l.edges.partition_point(|&x| x <= pulses[0][1]);
    let low = (l.initial as usize + changes).is_multiple_of(2);
    let before = of(|p| p[3] - p[2]) < of(|p| p[1] - p[0]);
    Some(
        json!({"line": l.name, "does": "latch", "with": clock.name, "pulses": l.edges.len() / 2, "low": low,
                "width_s": of(|p| p[2] - p[1]) / rate, "when": if before { "before" } else { "after" }}),
    )
}

/// A line at one level whenever another is busy, and only then: how many times, and which level.
fn enable(l: &Line, busy: &Line) -> Option<Value> {
    if l.edges.len() < 2 * HELD || l.edges.len() > busy.edges.len() / 2 {
        return None;
    }
    let first = l.edges[0];
    // (its level after its first change held, or the one after its second)
    let held = |from: usize| -> Option<usize> {
        let w: Vec<(i64, i64)> = (l.edges[from..].as_chunks::<2>().0.iter())
            .map(|w| (w[0], w[1]))
            .collect();
        // (after the last change it is let go, or held on to the capture's end)
        let let_go = (l.edges.len() - from).is_multiple_of(2);
        let end = if let_go { i64::MAX } else { w.last()?.1 };
        let inside: Vec<&[i64]> = w.iter().map(|&(a, b)| within(&busy.edges, a, b)).collect();
        let all: usize = inside.iter().map(|x| x.len()).sum();
        let share = |(x, w): (&&[i64], &(i64, i64))| match x {
            [a, .., b] => (b - a) as f64 / (w.1 - w.0) as f64,
            _ => 0.0,
        };
        let shares: Vec<f64> = inside.iter().zip(&w).map(share).collect();
        // (between the times it rests longer than it does while busy: no clock's own beat)
        let longest = |x: &&[i64]| x.windows(2).map(|r| r[1] - r[0]).max().unwrap_or(0) as f64;
        let rest = |g: &[&[i64]]| Some((g[1].first()? - g[0].last()?) as f64);
        let rests: Vec<f64> = inside.windows(2).filter_map(rest).collect();
        let fits = w.len() >= HELD
            && all == within(&busy.edges, if from == 0 { i64::MIN } else { first }, end).len()
            && shares.iter().all(|s| *s > 0.0)
            && middle(shares) >= BUSY
            && middle(rests) > middle(inside.iter().map(longest).collect());
        fits.then_some(w.len())
    };
    let (from, times) = [0, 1].into_iter().find_map(|k| Some((k, held(k)?)))?;
    // (the level after the change each time it is held begins with)
    let low = (l.initial == 1) == (from == 0);
    Some(json!({"line": l.name, "does": "enable", "with": busy.name, "count": times, "low": low}))
}

/// A line that makes a bus's data wait at one level (RTS / CTS): it stops soon after, and goes on soon after.
fn waits(l: &Line, data: &Line) -> Option<Value> {
    if l.edges.len() < 2 * STOPS || data.edges.len() < 2 * STOPS * CHANGES {
        return None;
    }
    let mut runs: Vec<i64> = data.edges.windows(2).map(|w| w[1] - w[0]).collect();
    runs.sort_unstable();
    let late = LATE * CHAR * runs[data.edges.len() / 20];
    let moves = |a: i64, b: i64| !within(&data.edges, a, b).is_empty();
    // (how many times it stops the data, held from this change of its on; None where data comes all the same)
    let held = |from: usize| -> Option<usize> {
        let (mut stops, mut cut) = (0, 0);
        for &[a, b] in l.edges[from..].as_chunks::<2>().0 {
            if a + late < b && moves(a + late, b) {
                return None;
            }
            if b - a > 2 * late && moves(a - late, a) && moves(b, b + late) {
                stops += 1;
                cut += usize::from(moves(a, a + late));
            }
        }
        // (it goes on for more than a few characters: no line that is let go at each transfer)
        let goes: Vec<f64> = (l.edges[from + 1..].as_chunks::<2>().0.iter())
            .map(|w| (w[1] - w[0]) as f64)
            .collect();
        (stops >= STOPS && 2 * cut >= stops && middle(goes) > 2.0 * late as f64).then_some(stops)
    };
    let (from, times) = [0, 1].into_iter().find_map(|k| Some((k, held(k)?)))?;
    let low = (l.initial == 1) == (from == 0);
    Some(json!({"line": l.name, "does": "flow", "with": data.name, "count": times, "low": low}))
}

/// What the `free` lines do beside those of the buses.
pub fn find(free: &[&Line], buses: &[&Line], rate: f64) -> Vec<Value> {
    (free.iter())
        .filter_map(|l| {
            let latched = buses.iter().find_map(|b| latch(l, b, rate));
            (latched.or_else(|| buses.iter().find_map(|b| enable(l, b))))
                .or_else(|| buses.iter().find_map(|b| waits(l, b)))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(name: &str, initial: u8, edges: Vec<i64>) -> Line {
        Line {
            name: name.into(),
            initial,
            edges,
            step: 1,
            phase: 0,
            reduction: None,
            acquisition: Default::default(),
        }
    }

    #[test]
    fn a_latch_and_a_driver_s_enable() {
        let at = |k: i64| 1000 + 5000 * k;
        let clock = line(
            "CLK",
            0,
            (0..6).flat_map(|k| (0..16).map(move |i| at(k) + 10 * i)).collect(),
        );
        let latch = line("ST", 0, (0..6).flat_map(|k| [at(k) + 170, at(k) + 190]).collect());
        let load = line("PL", 1, (0..6).flat_map(|k| [at(k) - 30, at(k) - 10]).collect());
        let held = line("DE", 0, (0..6).flat_map(|k| [at(k) - 20, at(k) + 180]).collect());
        // (one held from the capture's start on, and one that lets go too soon)
        let early = line("EN", 1, held.edges[1..].to_vec());
        let short = line("X", 0, (0..6).flat_map(|k| [at(k) - 20, at(k) + 100]).collect());
        // (one that goes with the clock's own beat)
        let beat = line(
            "MISO",
            0,
            (0..4).flat_map(|k| [at(0) + 40 * k - 5, at(0) + 40 * k + 15]).collect(),
        );
        let d = find(&[&latch, &load, &held, &early, &short, &beat], &[&clock], 1e6);
        let told: Vec<_> = (d.iter())
            .map(|d| {
                (
                    d["line"].as_str().unwrap(),
                    d["does"].as_str().unwrap(),
                    d["low"] == true,
                )
            })
            .collect();
        assert_eq!(
            told,
            [
                ("ST", "latch", false),
                ("PL", "latch", true),
                ("DE", "enable", false),
                ("EN", "enable", false)
            ]
        );
        assert_eq!((&d[0]["when"], &d[1]["when"]), (&json!("after"), &json!("before")));
        assert_eq!(
            (&d[0]["width_s"], &d[2]["count"], &d[3]["count"]),
            (&json!(2e-5), &json!(6), &json!(5))
        );
        // (a transfer without its pulse)
        let missing = line(
            "ST",
            0,
            latch.edges[..4].iter().chain(&latch.edges[6..]).copied().collect(),
        );
        assert!(find(&[&missing], &[&clock], 1e6).is_empty());
    }
}
