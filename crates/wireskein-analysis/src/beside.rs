//! Lines that go with a bus and are none of its own: a pulse at each of its transfers (a shift register's latch or
//! load), a level held while it is busy (an RS-485 driver's enable) or while it waits (RTS / CTS). The Python engine
//! has the same (`beside.py`).

use serde_json::{Value, json};

use wireskein_core::latch::{latched, within};
use wireskein_io::Line;

/// Changes of the data between two stops at least.
const CHANGES: usize = 16;
/// Times it is held at least, the other line busy this share of them (the middle one).
const HELD: usize = 3;
const BUSY: f64 = 0.5;
/// Once is enough of a line named an enable, over so many changes of a data line each time.
const HELD_NAMED: usize = 8;
/// A character is so many of the data's shortest runs; so many more may come when told to wait, or before it goes on.
const CHAR: i64 = 12;
const LATE: i64 = 3;
/// Times it is stopped at least, half of them in the middle of a character.
const STOPS: usize = 3;

fn middle(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// A pulse of a line between every two of a clock's transfers: how many, how long, low or high, and which it is by.
fn latch(l: &Line, clock: &Line, rate: f64) -> Option<Value> {
    let pulses = latched(&l.edges, &clock.edges)?;
    let of = |f: fn(&[i64; 4]) -> i64| middle(pulses.iter().map(|p| f(p) as f64).collect());
    let changes = l.edges.partition_point(|&x| x <= pulses[0][1]);
    let low = (l.initial as usize + changes).is_multiple_of(2);
    let before = of(|p| p[3] - p[2]) < of(|p| p[1] - p[0]);
    Some(
        json!({"line": l.name, "does": "latch", "with": clock.name, "pulses": l.edges.len() / 2, "low": low,
                "width_s": of(|p| p[2] - p[1]) / rate, "when": if before { "before" } else { "after" }}),
    )
}

/// The data's shortest runs (its bit, a twentieth of them left out); None where nearly all of its runs are that short:
/// a clock's.
fn shortest(busy: &Line) -> Option<i64> {
    let mut runs: Vec<i64> = busy.edges.windows(2).map(|w| w[1] - w[0]).collect();
    runs.sort_unstable();
    let short = *runs.get(busy.edges.len() / 20)?;
    let alike = runs.partition_point(|&r| 2 * r <= 3 * short);
    (10 * alike < 9 * runs.len()).then_some(short)
}

/// Where a line that is to be held while another is busy is let go while it still is: from there to the other's last
/// change, no more than a character after. The sender's last character does not go out whole.
pub(crate) fn let_go(l: &Line, busy: &Line, low: bool) -> Vec<(i64, i64)> {
    let Some(short) = shortest(busy) else { return vec![] };
    // (its changes to the level it rests at)
    let from = usize::from((l.initial == 1) == low);
    let next = |i: usize| l.edges.get(i + 1).copied().unwrap_or(i64::MAX);
    (l.edges.iter().enumerate().skip(from).step_by(2))
        .filter_map(|(i, &e)| {
            let rest = within(&busy.edges, e, next(i).min(e + CHAR * short));
            let last = *rest.last()?;
            (last - e > short / 4).then_some((e, last))
        })
        .collect()
}

/// A line at one level whenever another is busy, and only then: how many times, which level, and how often it is let go
/// before the other is done (`let_go`).
fn enable(l: &Line, busy: &Line) -> Option<Value> {
    if l.edges.len() < 2 || l.edges.len() > busy.edges.len() / 2 {
        return None;
    }
    let first = l.edges[0];
    let short = shortest(busy);
    let few = short.is_some() && named_an_enable(&l.name);
    // (its level after its first change held, or the one after its second)
    let held = |from: usize| -> Option<usize> {
        let w: Vec<(i64, i64)> = (l.edges[from..].as_chunks::<2>().0.iter())
            .map(|w| (w[0], w[1]))
            .collect();
        // (after the last change it is let go, or held on to the capture's end)
        let let_go = (l.edges.len() - from).is_multiple_of(2);
        let end = if let_go { i64::MAX } else { w.last()?.1 };
        let inside: Vec<&[i64]> = w.iter().map(|&(a, b)| within(&busy.edges, a, b)).collect();
        // (what comes within a character after it is let go)
        let after = |k: usize| {
            let next = w.get(k + 1).map_or(i64::MAX, |n| n.0);
            short.map_or(0, |s| within(&busy.edges, w[k].1, next.min(w[k].1 + CHAR * s)).len())
        };
        let start = w.first()?.0.min(first + short.map_or(0, |s| CHAR * s));
        let last = if let_go { w.len() } else { w.len() - 1 };
        let all: usize = inside.iter().map(|x| x.len()).sum::<usize>() + (0..last).map(after).sum::<usize>();
        let share = |(x, w): (&&[i64], &(i64, i64))| match x {
            [a, .., b] => (b - a) as f64 / (w.1 - w.0) as f64,
            _ => 0.0,
        };
        let shares: Vec<f64> = inside.iter().zip(&w).map(share).collect();
        // (between the times it rests longer than it does while busy: no clock's own beat)
        let longest = |x: &&[i64]| x.windows(2).map(|r| r[1] - r[0]).max().unwrap_or(0) as f64;
        let rest = |g: &[&[i64]]| Some((g[1].first()? - g[0].last()?) as f64);
        let rests: Vec<f64> = inside.windows(2).filter_map(rest).collect();
        let enough = w.len() >= HELD || few && inside.iter().all(|x| x.len() >= HELD_NAMED);
        let fits = enough
            && all == within(&busy.edges, if from == 0 { i64::MIN } else { start }, end).len()
            && shares.iter().all(|s| *s > 0.0)
            && middle(shares) >= BUSY
            && (rests.is_empty() || middle(rests) > middle(inside.iter().map(longest).collect()));
        fits.then_some(w.len())
    };
    let (from, times) = [0, 1].into_iter().find_map(|k| Some((k, held(k)?)))?;
    // (the level after the change each time it is held begins with)
    let low = (l.initial == 1) == (from == 0);
    let mut d = json!({"line": l.name, "does": "enable", "with": busy.name, "count": times, "low": low});
    let early = let_go(l, busy, low).len();
    if early > 0 {
        d["early"] = json!(early);
    }
    Some(d)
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

/// DE, /RE, DIR, TX_EN, RS485_DE.
fn named_an_enable(name: &str) -> bool {
    let letters: String = (name.chars().filter(char::is_ascii_alphabetic))
        .map(|c| c.to_ascii_uppercase())
        .collect();
    ["DE", "RE", "DIR", "EN"].iter().any(|n| letters.ends_with(n))
}

/// What the `free` lines do beside those of the buses.
pub fn find(free: &[&Line], buses: &[&Line], rate: f64) -> Vec<Value> {
    let of = |l: &&Line| {
        if let Some(d) = buses.iter().find_map(|b| latch(l, b, rate)) {
            return Some(d);
        }
        // (of the sender's line and the bus's, the one that tells it is let go too soon)
        let mut held: Vec<Value> = buses.iter().filter_map(|b| enable(l, b)).collect();
        let k = held.iter().position(|d| d["early"].is_number()).unwrap_or(0);
        let d = (k < held.len()).then(|| held.swap_remove(k));
        // (a line that makes it wait lets a character end as well: what the line is called tells the two apart)
        match d {
            Some(d) if d["early"].is_null() || named_an_enable(&l.name) => Some(d),
            d => buses.iter().find_map(|b| waits(l, b)).or(d),
        }
    };
    free.iter().filter_map(of).collect()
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
    fn a_driver_let_go_before_the_last_character_is_out() {
        // (six requests of eight characters of ten bits, a bit 100 ticks)
        let bits = [0b10_0000_0100, 0b11_0101_1000, 0b10_1110_0010];
        let mut tx = vec![];
        let at = |k: i64| 20_000 * k + 5_000;
        for k in 0..6 {
            let mut was = 1;
            for i in 0..80i64 {
                let b = bits[i as usize / 10 % 3] >> (i % 10) & 1;
                if b != was {
                    tx.push(at(k) + 100 * i);
                    was = b;
                }
            }
        }
        let tx = line("TX", 1, tx);
        let de = |end: i64| line("DE", 0, (0..6).flat_map(|k| [at(k) - 50, at(k) + end]).collect());
        let told = |l: &Line| find(&[l], &[&tx], 1e6).first().cloned().unwrap_or_default();
        assert_eq!(
            (&told(&de(8_020))["does"], &told(&de(8_020))["early"]),
            (&json!("enable"), &Value::Null)
        );
        let early = de(7_050);
        assert_eq!((&told(&early)["count"], &told(&early)["early"]), (&json!(6), &json!(6)));
        assert_eq!(let_go(&early, &tx, false)[0].0, at(0) + 7_050);
        // (one request only: a line called so, and no other)
        let one = line("TX", 1, tx.edges.iter().copied().filter(|&e| e < at(1)).collect());
        let once = |name: &str| find(&[&line(name, 0, vec![at(0) - 50, at(0) + 7_050])], &[&one], 1e6);
        assert_eq!(
            (&once("RS485_DE")[0]["count"], &once("RS485_DE")[0]["early"]),
            (&json!(1), &json!(1))
        );
        assert!(once("LED").is_empty());
        // (and the stub it leaves on the bus is told as that, no thin pulse of its own)
        let lines = [line("RS485_DE", 0, vec![at(0) - 50, at(0) + 7_050]), one];
        let spike = |s: i64| json!({"kind": "spike", "s": s, "e": s + 15});
        let mut found = vec![spike(at(0) + 3_000), spike(at(0) + 7_035)];
        crate::findings::of_other_lines(&find(&[&lines[0]], &[&lines[1]], 1e6), &lines, 1e6, &mut found);
        let kinds: Vec<_> = found.iter().map(|f| f["kind"].as_str().unwrap()).collect();
        assert_eq!(kinds, ["spike", "enable_early"]);
        // (let go two characters before the end: no enable of this line)
        assert_eq!(told(&de(5_050)), Value::Null);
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
