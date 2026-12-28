//! A parallel bus (Python's `_engine/parallel.py`): eight lines or more that a clock or a strobe takes together, a word
//! at each of its edges. Nothing in it is checked, so what tells one is that all of them keep clear of that edge,
//! change for change; `likely` at most. A line that says when the words are good (a camera's HREF) is no bit of them:
//! each time it does is a transfer. A bus the hints name is read of any number of lines.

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
/// And where a line named so says when the words are good (a picture hardly changes).
const SHOWN: (usize, usize) = (3, 64);
const ODD: f64 = 0.02; // the share of a line's changes that may be anywhere
const FREE: f64 = 0.25; // the part of the clock's period, about its edge, that they all keep clear of, at least
const SURE: f64 = 0.79; // the score, at most (no margin makes that `confirmed`)
const GAP: f64 = 8.0; // a rest of this many clocks parts two transfers
/// The line that says when the words are good, by the last word of its name or as the others rest while it does not:
const ENABLES: [&str; 17] = [
    "href", "hsync", "h_sync", "hs", "hact", "de", "den", "dval", "dvalid", "valid", "lval", "lv", "vsync", "v_sync",
    "vs", "fval", "fv",
];
const HELD: usize = 8; // so many clocks at a time, the middle one, at least
const STILL: f64 = 0.02; // the share of the others' changes that may be while it does not ...
const MISSED: f64 = 16.0; // ... where so many would be, went they on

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

/// A name that ends in a number: what is before it, and the number.
fn parts(name: &str) -> Option<(&str, u64)> {
    let head = name.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    Some((&name[..head], name[head..].parse().ok()?))
}

/// What the names of the bus's lines begin with (the D of D0 to D7), of as many lines the first; none where the clock
/// is named so too (a device's own names).
fn named<'a>(clk: &Channel, lines: &[&Channel<'a>]) -> Option<&'a str> {
    let heads: Vec<&str> = lines.iter().filter_map(|c| Some(parts(c.name)?.0)).collect();
    let many = |h: &str| heads.iter().filter(|x| **x == h).count();
    let head = heads.iter().rev().max_by_key(|h| many(h))?;
    (many(head) >= SHOWN.0 && parts(clk.name).is_none_or(|p| p.0 != *head)).then_some(*head)
}

/// The lines that change too seldom to tell, or never, and by their names are of the bus: of the numbers up to the
/// next eight (D6 and D7, where D0 to D5 are of it).
fn quiet<'a, 'b>(clk: &Channel, lines: &[&'b Channel<'a>], others: &[&'b Channel<'a>]) -> Vec<&'b Channel<'a>> {
    let Some(head) = named(clk, lines) else { return vec![] };
    let of = |c: &Channel| parts(c.name).filter(|p| p.0 == head).map(|p| p.1);
    let first = others.iter().filter_map(|c| of(c)).min().unwrap_or(0);
    let last = lines.iter().filter_map(|c| of(c)).max().unwrap_or(0);
    let few = |c: &&&Channel| {
        c.edges.len() < CHANGES
            && of(c).is_some_and(|n| (n - first) / LINES.0 as u64 <= (last - first) / LINES.0 as u64)
    };
    others.iter().filter(few).copied().collect()
}

/// The lines from the lowest bit up: by the numbers their names end in where they are named alike (D0, D1, ...), else
/// as they come in the recording.
fn in_order(lines: &mut [&Channel]) {
    let named: Option<Vec<(&str, u64)>> = lines.iter().map(|c| parts(c.name)).collect();
    let Some(named) = named else { return };
    let numbers: std::collections::BTreeSet<u64> = named.iter().map(|n| n.1).collect();
    if numbers.len() == named.len() && named.iter().all(|n| n.0 == named[0].0) {
        lines.sort_by_key(|c| parts(c.name).map(|p| p.1));
    }
}

/// By its name a line that says when the words are good.
fn enables(name: &str) -> bool {
    let name = name.to_lowercase();
    ENABLES.iter().any(|w| {
        let head = name.strip_suffix(w);
        head.is_some_and(|h| !h.ends_with(|c: char| c.is_ascii_lowercase()))
    })
}

/// A line that says when the words are good, and the level it does it at.
type Enable<'a, 'b> = (&'b Channel<'a>, bool);

/// The line that says when the words are good, the lines of the words, and whether it is named so.
fn enable<'a, 'b>(
    clk: &Channel,
    kept: &[&'b Channel<'a>],
    others: &[&'b Channel<'a>],
    t: &[i64],
) -> Option<(Enable<'a, 'b>, Vec<&'b Channel<'a>>, bool)> {
    let level: Vec<(&str, Vec<bool>)> = kept.iter().map(|c| (c.name, sampled(c, t))).collect();
    let mut fits: Vec<(usize, Enable, bool)> = vec![];
    for c in others {
        let v = sampled(c, t);
        // (how long it is low, high, each time; how often the others change meanwhile)
        let (mut runs, mut a): ([Vec<usize>; 2], usize) = ([vec![], vec![]], 0);
        for z in 1..=v.len() {
            if z == v.len() || v[z] != v[a] {
                runs[v[a] as usize].push(z - a);
                a = z;
            }
        }
        if runs.iter().any(|r| r.is_empty()) {
            continue;
        }
        let mut rate = [(0usize, 0usize); 2];
        for i in (1..v.len()).filter(|&i| v[i] == v[i - 1]) {
            let r = &mut rate[v[i] as usize];
            r.0 += level.iter().filter(|(n, x)| *n != c.name && x[i] != x[i - 1]).count();
            r.1 += 1;
        }
        let is_named = enables(c.name);
        for on in [true, false] {
            let ((m, n), (m_off, n_off)) = (rate[on as usize], rate[!on as usize]);
            let r = &mut runs[on as usize];
            r.sort_unstable();
            if n == 0 || r[r.len() / 2] < HELD {
                continue;
            }
            let missed = m as f64 / n as f64 * n_off as f64;
            let rests = r.len() > 1 && missed >= MISSED && m_off as f64 <= STILL * m as f64;
            if rests || is_named && (2 * m * n_off.max(1) >= m_off * n || !on) {
                fits.push((r.len(), (*c, on), is_named));
                break;
            }
        }
    }
    // (a bit of the words may go as that line does: one named so is taken first, then one not named as they are)
    let head = named(clk, kept);
    let apart = |c: &Channel| head.is_none_or(|h| parts(c.name).is_none_or(|p| p.0 != h));
    if fits.iter().any(|f| f.2) {
        fits.retain(|f| f.2);
    } else if fits.iter().any(|f| apart(f.1.0)) {
        fits.retain(|f| apart(f.1.0));
    }
    // (of as many times, the first in the recording)
    let &(_, best, is_named) = fits.iter().rev().max_by_key(|f| f.0)?;
    let is_one = |c: &Channel| fits.iter().any(|f| f.1.0.name == c.name);
    let words: Vec<&Channel> = kept.iter().filter(|c| !is_one(c)).copied().collect();
    Some((best, words, is_named))
}

/// How a bus is read: its lines, the edge its words are taken on, its select, when they are good.
struct Lines<'a, 'b> {
    data: &'b [&'b Channel<'a>],
    rise: bool,
    select: Option<&'b Channel<'a>>,
    enable: Option<Enable<'a, 'b>>,
}

fn read(clk: &Channel, of: &Lines, score: f64, evidence: Map<String, Value>) -> Option<Candidate> {
    let Lines {
        data: lines,
        rise,
        select,
        enable,
    } = *of;
    let (e, all) = (clk.edges, ticks(clk, rise));
    let period = median(steps(&all));
    let good = enable.map(|(c, on)| sampled(c, &all).iter().map(|v| *v == on).collect::<Vec<_>>());
    let on: Vec<usize> = (0..all.len()).filter(|&i| good.as_ref().is_none_or(|g| g[i])).collect();
    let t: Vec<i64> = on.iter().map(|&i| all[i]).collect();
    if t.is_empty() {
        return None;
    }
    let level: Vec<Vec<bool>> = lines.iter().map(|c| sampled(c, &t)).collect();
    let word = |i: usize| (level.iter().enumerate()).fold(0u32, |w, (k, v)| w | (v[i] as u32) << k);
    let words: Vec<u32> = (0..t.len()).map(word).collect();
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
        let goes_on = z < t.len()
            && on[z] == on[z - 1] + 1
            && (t[z] - t[z - 1]) as f64 <= GAP * period
            && turns(t[z]) == turns(t[z - 1]);
        if !goes_on {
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
    roles.extend(enable.map(|(c, _)| ("en".to_string(), c.name.to_string())));
    let names: Vec<&str> = lines.iter().map(|c| c.name).collect();
    let values: Vec<Vec<u8>> = level.iter().map(|v| v.iter().map(|&b| b as u8).collect()).collect();
    let lay = json!({
        "bits": {"clock": clk.name, "data": names, "sample_edge": edge, "t": t, "values": values},
        "words": each,
        "transfers": transfers,
    });
    let mut params = vec![("data_bits", json!(lines.len())), ("sample_edge", json!(edge))];
    params.extend(enable.map(|(_, on)| ("en_active", json!(on as u8))));
    Some(Candidate {
        protocol: "parallel".into(),
        roles,
        score,
        alt: None,
        params: obj(params),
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

/// `need`: so many lines, at least and at most.
fn keep<'a, 'b>(clk: &Channel, lines: &[&'b Channel<'a>], need: (usize, usize), rise: bool) -> Option<Kept<'a, 'b>> {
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
    if vary.len() < need.0 {
        return None;
    }
    let usual = [0, 1].map(|k| median(vary.iter().map(|v| v.1[k]).collect()));
    vary.retain(|(_, m)| (0..2).all(|k| m[k] as f64 >= usual[k] / 2.0));
    if !(need.0..=need.1).contains(&vary.len()) {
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
    if clk.edges.len() < 2 * PULSES || lines.len() < SHOWN.0 {
        return None;
    }
    let more = quiet(clk, &lines, others);
    let need = (
        LINES.0.saturating_sub(more.len()).max(SHOWN.0),
        LINES.1.saturating_sub(more.len()),
    );
    if lines.len() < need.0 {
        return None;
    }
    let (up, down) = (keep(clk, &lines, need, true), keep(clk, &lines, need, false));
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
    let rest: Vec<&Channel> = (others.iter().filter(|c| !more.iter().any(|q| q.name == c.name)))
        .copied()
        .collect();
    let slow = |c: &&&Channel| c.edges.len() as f64 <= clk.edges.len() as f64 / 2.0 / HELD as f64 + 2.0;
    let slow: Vec<&Channel> = rest.iter().filter(slow).copied().collect();
    let on = enable(clk, &k.lines, &slow, &t).filter(|e| e.1.len() >= need.0);
    let (lively, often) = if on.as_ref().is_some_and(|e| e.2) { SHOWN } else { BUSY };
    let moves = |c: &&&Channel| running(c.edges, &t, period) * often >= k.words;
    if k.free < FREE || k.lines.iter().filter(moves).count() < lively {
        return None;
    }
    let changes: usize = k.lines.iter().map(|c| c.edges.len()).sum();
    let told = -(1.0 - k.free.min(0.9)).log2() * changes as f64 / k.lines.len() as f64;
    // (a select may change twice a recording)
    let low = |c: &&&Channel| (1..CHANGES).contains(&c.edges.len()) && !sampled(c, &t).contains(&true);
    let select = k.select.or_else(|| rest.iter().find(low).copied());
    let on = on.map(|(best, words, _)| {
        k.lines = words;
        best
    });
    k.lines.extend(more);
    in_order(&mut k.lines);
    let ev = obj(vec![
        ("words", json!(k.words)),
        ("changes", json!(changes)),
        ("clear", json!((k.free.min(1.0) * 1e3).round() / 1e3)),
    ]);
    let of = Lines {
        data: &k.lines,
        rise: k.rise,
        select,
        enable: on,
    };
    read(clk, &of, SURE * evidence(told), ev)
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
    let on = b.params.get("en_active").and_then(|v| v.as_i64()) != Some(0);
    let of = Lines {
        data: &lines,
        rise,
        select,
        enable: b.roles.get("en").and_then(|l| view.channel(l)).map(|c| (c, on)),
    };
    read(view.channel(b.roles.get("clk")?)?, &of, SURE, ev)
}

/// The parallel buses of a part; `taken`: the clocks another reader read.
pub fn candidates(view: &View, h: &crate::Hints, taken: &[String]) -> Vec<Candidate> {
    let named = h.buses.iter().filter(|b| b.protocol == "parallel");
    let mut out: Vec<Candidate> = named.filter_map(|b| given(b, view)).collect();
    let done: Vec<String> = (out.iter().map(|c| c.roles["clk"].clone()))
        .chain(taken.iter().cloned())
        .collect();
    let moving: Vec<&Channel> = view.channels.iter().filter(|c| !c.edges.is_empty()).collect();
    if view.channels.len() <= LINES.0 || moving.len() <= SHOWN.0 {
        return out;
    }
    for clk in moving.iter().filter(|c| !done.iter().any(|d| d == c.name)) {
        let others: Vec<&Channel> = view.channels.iter().filter(|c| c.name != clk.name).collect();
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
