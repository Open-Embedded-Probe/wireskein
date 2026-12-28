//! A parallel bus (Python's `_engine/parallel.py`): eight lines or more that a clock or a strobe takes together, a word
//! at each of its edges. Nothing in it is checked, so what tells one is that all of them keep clear of that edge,
//! change for change; `likely` at most. A bus the hints name is read of any number of lines.

use crate::Candidate;
use crate::pulse::{evidence, obj};
use crate::view::{Channel, View};
use serde_json::{Map, Value, json};

const PULSES: usize = 16; // of the clock, at least
const FEW: f64 = 1.25; // a line changes this many times a clock at most
const CHANGES: usize = 3; // and so many times in all, at least
const LINES: (usize, usize) = (8, 32); // so many lines
/// So many of them change once in so many clocks or more while the clock runs (an SPI's selects and resets do not, nor
/// the lines of other buses, which move in its rests).
const BUSY: (usize, usize) = (5, 16);
const ODD: f64 = 0.02; // the share of a line's changes that may be anywhere
const FREE: f64 = 0.25; // the part of the clock's period, about its edge, that they all keep clear of, at least
const SURE: f64 = 0.79; // the score, at most (no margin makes that `confirmed`)
const GAP: f64 = 8.0; // a rest of this many clocks parts two transfers

/// The clock's edges of a kind.
fn ticks(clk: &Channel, rise: bool) -> Vec<i64> {
    let first = clk.initial as usize ^ !rise as usize;
    clk.edges.iter().skip(first).step_by(2).copied().collect()
}

/// A line's level just before each tick.
fn sampled(ch: &Channel, t: &[i64]) -> Vec<bool> {
    let mut at = 0;
    t.iter()
        .map(|&t| {
            at += ch.edges[at..].partition_point(|&x| x < t);
            (ch.initial as usize + at) & 1 == 1
        })
        .collect()
}

/// How long before the clock's edges `t` a line's changes are, and how long after, at least.
fn margins(x: &[i64], t: &[i64]) -> Option<[i64; 2]> {
    let (mut before, mut after, mut j) = (vec![], vec![], 0);
    for &x in x {
        j += t[j..].partition_point(|&t| t <= x); // (one with the edge: after it)
        if j > 0 && j < t.len() {
            before.push(t[j] - x);
            after.push(x - t[j - 1]);
        }
    }
    let k = (ODD * before.len() as f64) as usize;
    before.sort_unstable();
    after.sort_unstable();
    Some([*before.get(k)?, *after.get(k)?])
}

/// How many of a line's changes are where the clock runs: between two of its edges `t` no rest is between.
fn running(x: &[i64], t: &[i64], period: f64) -> usize {
    let mut j = 0;
    x.iter()
        .filter(|&&x| {
            j += t[j..].partition_point(|&t| t <= x);
            j > 0 && j < t.len() && (t[j] - t[j - 1]) as f64 <= GAP * period
        })
        .count()
}

fn median(mut x: Vec<i64>) -> f64 {
    x.sort_unstable();
    let m = x.len() / 2;
    match x.len() {
        0 => 0.0,
        n if n % 2 == 1 => x[m] as f64,
        _ => (x[m - 1] + x[m]) as f64 / 2.0,
    }
}

fn steps(t: &[i64]) -> Vec<i64> {
    t.windows(2).map(|w| w[1] - w[0]).collect()
}

/// The lines from the lowest bit up: by the numbers their names end in where they are named alike (D0, D1, ...), else
/// as they come in the recording.
fn in_order(lines: &mut [&Channel]) {
    let parts = |n: &str| {
        let head = n.trim_end_matches(|c: char| c.is_ascii_digit()).len();
        Some((n[..head].to_string(), n[head..].parse::<u64>().ok()?))
    };
    let named: Option<Vec<(String, u64)>> = lines.iter().map(|c| parts(c.name)).collect();
    let Some(named) = named else { return };
    let numbers: std::collections::BTreeSet<u64> = named.iter().map(|n| n.1).collect();
    if numbers.len() == named.len() && named.iter().all(|n| n.0 == named[0].0) {
        lines.sort_by_key(|c| parts(c.name).map(|p| p.1));
    }
}

fn read(
    clk: &Channel,
    lines: &[&Channel],
    rise: bool,
    select: Option<&Channel>,
    score: f64,
    evidence: Map<String, Value>,
) -> Option<Candidate> {
    let (e, t) = (clk.edges, ticks(clk, rise));
    if t.is_empty() {
        return None;
    }
    let level: Vec<Vec<bool>> = lines.iter().map(|c| sampled(c, &t)).collect();
    let word = |i: usize| (level.iter().enumerate()).fold(0u32, |w, (k, v)| w | (v[i] as u32) << k);
    let words: Vec<u32> = (0..t.len()).map(word).collect();
    let period = median(steps(&t));
    // (a transfer to each select)
    let turns = |t: i64| select.map(|s| s.edges.partition_point(|&x| x < t));
    let size = lines.len().div_ceil(8);
    let hex = |w: &u32| -> String { w.to_be_bytes()[4 - size..].iter().map(|b| format!("{b:02x}")).collect() };
    // (each word from the clock's edge before the one that takes it to the one after, a period at most)
    let most = (period as i64).max(2);
    let (mut i, digits) = (0, lines.len().div_ceil(4));
    let each: Vec<Value> = (t.iter().zip(&words))
        .map(|(&t, w)| {
            i += e[i..].partition_point(|&x| x < t);
            let s = if i > 0 { e[i - 1] } else { 0 }.max(t - most / 2);
            let end = e.get(i + 1).copied().unwrap_or(t + most);
            json!({"s": s, "e": t.max(end.min(s + most) - 1), "value": format!("{w:0digits$x}")})
        })
        .collect();
    let (mut transfers, mut a) = (vec![], 0);
    for z in 1..=t.len() {
        let on = z < t.len() && (t[z] - t[z - 1]) as f64 <= GAP * period && turns(t[z]) == turns(t[z - 1]);
        if !on {
            let data: String = words[a..z].iter().map(hex).collect();
            transfers.push(json!({"s": each[a]["s"], "e": each[z - 1]["e"], "words": z - a, "data": data}));
            a = z;
        }
    }
    let edge = if rise { "rise" } else { "fall" };
    let mut roles: std::collections::BTreeMap<String, String> = [("clk".to_string(), clk.name.to_string())].into();
    roles.extend(
        lines
            .iter()
            .enumerate()
            .map(|(k, c)| (format!("data{k}"), c.name.to_string())),
    );
    roles.extend(select.map(|c| ("cs".to_string(), c.name.to_string())));
    let names: Vec<&str> = lines.iter().map(|c| c.name).collect();
    let values: Vec<Vec<u8>> = level.iter().map(|v| v.iter().map(|&b| b as u8).collect()).collect();
    let lay = json!({
        "bits": {"clock": clk.name, "data": names, "sample_edge": edge, "t": t, "values": values},
        "words": each,
        "transfers": transfers,
    });
    Some(Candidate {
        protocol: "parallel".into(),
        roles,
        score,
        alt: None,
        params: obj(vec![("data_bits", json!(lines.len())), ("sample_edge", json!(edge))]),
        evidence,
        layers: crate::claim::raw(lay.to_string()),
    })
}

/// How the lines keep to a kind of the clock's edges.
struct Kept<'a, 'b> {
    near: i64,
    rise: bool,
    lines: Vec<&'b Channel<'a>>,
    free: f64,
    select: Option<&'b Channel<'a>>,
    words: usize,
}

fn keep<'a, 'b>(clk: &Channel, lines: &[&'b Channel<'a>], rise: bool) -> Option<Kept<'a, 'b>> {
    let t = ticks(clk, rise);
    let (mut vary, mut select): (Vec<(&Channel, [i64; 2])>, _) = (vec![], None);
    for c in lines {
        let v = sampled(c, &t);
        if !v.contains(&true) {
            select = select.or(Some(*c));
        } else if v.contains(&false)
            && let Some(m) = margins(c.edges, &t)
        {
            vary.push((*c, m));
        }
    }
    if vary.len() < LINES.0 {
        return None;
    }
    let usual = [0, 1].map(|k| median(vary.iter().map(|v| v.1[k]).collect()));
    vary.retain(|(_, m)| (0..2).all(|k| m[k] as f64 >= usual[k] / 2.0));
    if !(LINES.0..=LINES.1).contains(&vary.len()) {
        return None;
    }
    let [a, b] = [0, 1].map(|k| vary.iter().map(|v| v.1[k]).min().unwrap_or(0));
    Some(Kept {
        near: a.min(b),
        rise,
        free: (a + b) as f64 / median(steps(&t)),
        lines: vary.into_iter().map(|v| v.0).collect(),
        select,
        words: t.len(),
    })
}

/// The bus of a clock, where eight lines or more keep to it.
fn found(clk: &Channel, others: &[&Channel]) -> Option<Candidate> {
    let most = FEW * clk.edges.len() as f64 / 2.0 + 2.0;
    let some = |c: &&&Channel| c.edges.len() >= CHANGES && c.edges.len() as f64 <= most;
    let lines: Vec<&Channel> = others.iter().filter(some).copied().collect();
    if clk.edges.len() < 2 * PULSES || lines.len() < LINES.0 {
        return None;
    }
    let (up, down) = (keep(clk, &lines, true), keep(clk, &lines, false));
    let mut k = match (up, down) {
        (Some(u), Some(d)) => {
            if d.near > u.near {
                d
            } else {
                u
            }
        }
        (u, d) => u.or(d)?,
    };
    let t = ticks(clk, k.rise);
    let period = median(steps(&t));
    let often = |c: &&&Channel| running(c.edges, &t, period) * BUSY.1 >= k.words;
    let busy = k.lines.iter().filter(often).count();
    if k.free < FREE || busy < BUSY.0 {
        return None;
    }
    let changes: usize = k.lines.iter().map(|c| c.edges.len()).sum();
    let told = -(1.0 - k.free.min(0.9)).log2() * changes as f64 / k.lines.len() as f64;
    // (a select may change twice a recording)
    let quiet = |c: &&&Channel| c.edges.len() < CHANGES && !sampled(c, &t).contains(&true);
    let select = k.select.or_else(|| others.iter().find(quiet).copied());
    in_order(&mut k.lines);
    let ev = obj(vec![
        ("words", json!(k.words)),
        ("changes", json!(changes)),
        ("clear", json!((k.free.min(1.0) * 1e3).round() / 1e3)),
    ]);
    read(clk, &k.lines, k.rise, select, SURE * evidence(told), ev)
}

/// A bus the hints name, on the edge they say (else a strobe's or a clock's rise), however little it says.
fn given(b: &crate::Setting, view: &View) -> Option<Candidate> {
    let data = |r: &String| {
        let n = r.strip_prefix("data")?;
        (n.is_empty() || n.bytes().all(|c| c.is_ascii_digit())).then(|| n.parse::<usize>().unwrap_or(0))
    };
    let mut pins: Vec<(usize, &String)> = b.roles.iter().filter_map(|(r, l)| Some((data(r)?, l))).collect();
    pins.sort_by_key(|p| p.0);
    let lines: Option<Vec<&Channel>> = pins.iter().map(|(_, l)| view.channel(l)).collect();
    let lines = lines.filter(|l| (1..=LINES.1).contains(&l.len()))?;
    let rise = b.params.get("sample_edge").and_then(|v| v.as_str()) != Some("fall");
    let select = b.roles.get("cs").and_then(|l| view.channel(l));
    let ev = obj(vec![("given", json!(true))]);
    read(view.channel(b.roles.get("clk")?)?, &lines, rise, select, SURE, ev)
}

/// The parallel buses of a part; `taken`: the clocks another reader read.
pub fn candidates(view: &View, h: &crate::Hints, taken: &[String]) -> Vec<Candidate> {
    let named = h.buses.iter().filter(|b| b.protocol == "parallel");
    let mut out: Vec<Candidate> = named.filter_map(|b| given(b, view)).collect();
    let done: Vec<String> = (out.iter().map(|c| c.roles["clk"].clone()))
        .chain(taken.iter().cloned())
        .collect();
    let moving: Vec<&Channel> = view.channels.iter().filter(|c| !c.edges.is_empty()).collect();
    if moving.len() <= LINES.0 {
        return out;
    }
    for clk in moving.iter().filter(|c| !done.iter().any(|d| d == c.name)) {
        let others: Vec<&Channel> = moving.iter().filter(|c| c.name != clk.name).copied().collect();
        out.extend(found(clk, &others));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Words a strobe takes as it rises, put out as it falls: the strobe, then the lines.
    fn lines(words: &[u32], n: usize) -> Vec<Vec<i64>> {
        let (mut out, mut last) = (vec![vec![]; n + 1], 0);
        for (i, w) in words.iter().enumerate() {
            let t = 100 + 10 * i as i64;
            out[0].extend([t, t + 5]);
            (0..n)
                .filter(|k| (w ^ last) >> k & 1 != 0)
                .for_each(|k| out[1 + k].push(t));
            last = *w;
        }
        out
    }

    fn of(e: &[Vec<i64>], names: &[&str], hints: Value) -> Vec<Candidate> {
        let channels = names.iter().zip(e).enumerate();
        let channels = channels.map(|(i, (n, e))| Channel::new(n, (i == 0) as u8, e)).collect();
        let view = View::new(1e6, 100_000, channels).unwrap();
        candidates(&view, &crate::Hints::from_json(&hints), &[])
    }

    fn some_words(n: usize) -> Vec<u32> {
        let mut x = 7u32;
        let mut next = || {
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            x >> 16 & 0xFF
        };
        (0..n).map(|_| next()).collect()
    }

    #[test]
    fn eight_lines_a_strobe_takes_are_words() {
        let words = some_words(60);
        let names = ["WR", "D7", "D6", "D5", "D4", "D3", "D2", "D1", "D0"];
        let c = of(&lines(&words, 8), &names, json!({})).remove(0);
        assert_eq!((c.roles["clk"].as_str(), c.roles["data0"].as_str()), ("WR", "D0"));
        assert_eq!(c.params["sample_edge"], "rise");
        let lay: Value = serde_json::from_str(c.layers.get()).unwrap();
        let turned: String = words
            .iter()
            .map(|w| format!("{:02x}", (*w as u8).reverse_bits()))
            .collect();
        assert_eq!(lay["transfers"][0]["data"], json!(turned));
        assert_eq!(lay["words"][1]["value"], json!(turned[2..4]));
        assert!(c.score > 0.75 && c.score < 0.8, "{}", c.score);
    }

    #[test]
    fn a_bus_named_is_read_of_any_lines() {
        let e = lines(&[1, 2, 3, 0, 1], 2);
        assert!(of(&e, &["CK", "A", "B"], json!({})).is_empty());
        let pins = json!({"clk": "CK", "data0": "A", "data1": "B"});
        let h = json!({"buses": [{"protocol": "parallel", "pins": pins, "params": {"sample_edge": "rise"}}]});
        let c = of(&e, &["CK", "A", "B"], h).remove(0);
        let lay: Value = serde_json::from_str(c.layers.get()).unwrap();
        assert_eq!(
            lay["transfers"],
            json!([{"s": 100, "e": 149, "words": 5, "data": "0102030001"}])
        );
    }
}
