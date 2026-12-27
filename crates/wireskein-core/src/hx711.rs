//! The HX711's two lines (a load cell's converter; the HX710, the ADS1232 and others are read alike; Python's
//! `_engine/hx711.py`): the clock rests low, the data line falls when a reading is ready, 24 clocks bring it, its
//! highest bit first, each bit set after a clock's rise; one to three clocks more ask for the next reading's input and
//! gain, and put the data line high until that one is ready. A clock high for 60 us and more turns the chip off: what
//! follows of that reading is not one.

use crate::Candidate;
use crate::kernels::median;
use crate::pulse::{candidate, evidence, obj, pair_views};
use crate::view::{Channel, View};
use serde_json::{Map, Value, json};

const OFF_S: f64 = 60e-6; // a clock high this long turns the chip off
const GAP_S: f64 = 200e-6; // a clock low this long, and GAP_PERIODS of its periods, ends a reading
const GAP_PERIODS: f64 = 10.0;
const PERIOD_S: f64 = 1e-3; // a clock's usual period at most
const KEEPS: f64 = 0.9; // the data's changes that come while the clock is high, at least
const READING_BITS: f64 = 11.0; // what a reading tells: its clocks' number, the data low before it, high after it
const BITS: usize = 24;

/// The input and the gain a reading's clocks ask of the one after it (None: no reading has so many).
fn asks(clocks: usize) -> Option<&'static str> {
    match clocks {
        25 => Some("A128"),
        26 => Some("B32"),
        27 => Some("A64"),
        _ => None,
    }
}

/// A clock's whole pulses, each its rise and its fall.
type Pulses = Vec<(i64, i64)>;

/// The clock's whole pulses in groups, a pause between, and the pause; None where it is no such clock.
fn groups(clk: &Channel, rate: f64) -> Option<(Vec<Pulses>, f64)> {
    let e = &clk.edges[(clk.initial as usize).min(clk.edges.len())..];
    let pulses: Pulses = e.as_chunks::<2>().0.iter().map(|w| (w[0], w[1])).collect();
    if pulses.len() <= BITS {
        return None;
    }
    let period = median(&pulses.windows(2).map(|w| (w[1].0 - w[0].0) as f64).collect::<Vec<_>>());
    if period > PERIOD_S * rate {
        return None;
    }
    let gap = (GAP_PERIODS * period).max(GAP_S * rate);
    let split = |a: &(i64, i64), b: &(i64, i64)| (b.0 - a.1) as f64 <= gap;
    Some((pulses.chunk_by(split).map(|g| g.to_vec()).collect(), gap))
}

struct Read {
    rows: Vec<Map<String, Value>>,
    /// how many groups of clocks there were
    seen: usize,
    /// the share of the data's changes that keep to the clock
    keeps: f64,
}

fn readings(clk: &Channel, dat: &Channel, n: i64, rate: f64) -> Option<Read> {
    let (groups, gap) = groups(clk, rate)?;
    let off = |p: &(i64, i64)| (p.1 - p.0) as f64 >= OFF_S * rate;
    let (mut rows, mut seen, mut kept, mut changes) = (vec![], 0usize, 0usize, 0usize);
    let mut before: Option<&str> = None;
    for g in &groups {
        // (the chip turned off on purpose, after a reading or by itself)
        let turned_off = g.len() > BITS + 1 && g.last().is_some_and(off);
        let g = &g[..g.len() - turned_off as usize];
        let (first, last) = (g[0], g[g.len() - 1]);
        if g.len() == 1 && off(&first) {
            before = asks(25);
            continue;
        }
        let level: Vec<u8> = g.iter().map(|p| dat.level_at(p.1)).collect();
        let Some(next) =
            asks(g.len()).filter(|_| dat.level_at(first.0 - 1) == 0 && level[BITS..].iter().all(|&b| b == 1))
        else {
            // (one the recording cuts is no other thing)
            seen += (first.0 as f64 > gap && (n - last.1) as f64 > gap) as usize;
            before = None;
            continue;
        };
        seen += 1;
        let from = dat.edges.partition_point(|&x| x < first.0);
        let to = dat.edges.partition_point(|&x| x <= last.1);
        for &x in &dat.edges[from..to] {
            let p = g[g.partition_point(|p| p.0 <= x) - 1];
            changes += 1;
            kept += (x < p.1) as usize;
        }
        let raw = level[..BITS].iter().fold(0i64, |a, &b| (a << 1) | b as i64);
        let cut = g[..BITS].iter().position(off);
        let mut r = obj(vec![
            ("s", json!(first.0)),
            ("e", json!(last.1)),
            ("value", json!(raw - ((raw >> 23) << 24))),
            ("raw", json!(format!("{raw:06x}"))),
            ("clocks", json!(g.len())),
        ]);
        if let Some(b) = before {
            r.insert("input".into(), json!(b));
        }
        r.insert("next".into(), json!(next));
        r.insert("ok".into(), json!(cut.is_none()));
        if let Some(k) = cut {
            r.insert("off_at".into(), json!(k));
        }
        before = if cut.is_some() || turned_off {
            asks(25)
        } else {
            Some(next)
        };
        rows.push(r);
    }
    let keeps = if changes > 0 { kept as f64 / changes as f64 } else { 1.0 };
    (!rows.is_empty()).then_some(Read { rows, seen, keeps })
}

fn read(clk: &Channel, dat: &Channel, n: i64, rate: f64, k: i64) -> Option<Candidate> {
    let r = readings(clk, dat, n, rate).filter(|r| r.keeps >= KEEPS)?;
    let count = r.rows.len() as f64;
    let score = count / r.seen as f64 * r.keeps * evidence(count * READING_BITS);
    let most = r.rows.iter().filter_map(|r| r["clocks"].as_u64()).max();
    Some(candidate(
        "hx711",
        &[("clk", clk.name), ("data", dat.name)],
        score,
        obj(vec![("clocks", json!(most))]),
        obj(vec![
            ("readings", json!(r.rows.len())),
            ("bursts", json!(r.seen)),
            ("keeps", json!(r.keeps)),
        ]),
        "readings",
        &r.rows,
        k,
    ))
}

/// The readings of a part: each line with a group of as many clocks as a reading takes, with each other line, the best
/// of its views.
pub fn candidates(view: &View) -> Vec<Candidate> {
    let mut out = vec![];
    for a in view.channels.iter().filter(|c| c.edges.len() >= 50) {
        for b in view.channels.iter().filter(|c| c.name != a.name && c.edges.len() >= 2) {
            let mut best: Option<Candidate> = None;
            for (ea, eb, k) in pair_views(a, b, view.n_samples) {
                let clk = Channel::new(a.name, a.initial, &ea);
                let so = |g: &Pulses| asks(g.len()).or(asks(g.len() - 1)).is_some();
                if !groups(&clk, view.rate).is_some_and(|(g, _)| g.iter().any(so)) {
                    continue;
                }
                let dat = Channel::new(b.name, b.initial, &eb);
                if let Some(r) = read(&clk, &dat, view.n_samples, view.rate, k)
                    && best.as_ref().is_none_or(|x| r.score > x.score)
                {
                    best = Some(r);
                }
            }
            out.extend(best);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Readings at 10 MS/s, 1 us a half period, each of so many clocks, one clock of one of them held longer.
    fn lines(values: &[(i64, usize)], held: Option<(usize, usize, i64)>) -> (Vec<i64>, Vec<i64>, i64) {
        let (mut clk, mut dat, mut t, mut level) = (vec![], vec![], 10_000i64, 1u8);
        for (i, &(v, clocks)) in values.iter().enumerate() {
            let mut to = |x: i64, l: u8| {
                if l != level {
                    dat.push(x);
                    level = l;
                }
            };
            to(t, 0);
            let mut x = t + 3000;
            let mut gone = false;
            for k in 0..clocks {
                let bit = if k < 24 { (v >> (23 - k) & 1) as u8 } else { 1 };
                to(x + 1, if gone { 1 } else { bit });
                let high = held.filter(|h| (h.0, h.1) == (i, k)).map_or(10, |h| h.2);
                if high >= 600 {
                    to(x + 600, 1);
                    gone = true;
                }
                clk.extend([x, x + high]);
                x += high + 10;
            }
            t += 125_000;
        }
        (clk, dat, t)
    }

    fn rows(values: &[(i64, usize)], held: Option<(usize, usize, i64)>) -> (Vec<Candidate>, Vec<Value>) {
        let (clk, dat, n) = lines(values, held);
        let v = View::new(1e7, n, vec![Channel::new("SCK", 0, &clk), Channel::new("DT", 1, &dat)]).unwrap();
        let c = candidates(&v);
        let lay: Value = serde_json::from_str(c[0].layers.get()).unwrap();
        (c, lay["readings"].as_array().unwrap().clone())
    }

    #[test]
    fn a_scale_s_readings_with_their_inputs() {
        let sent = [(84213, 25), (-1520, 26), (0x7FFFFF, 27), (-0x800000, 25)];
        let (c, r) = rows(&sent, None);
        assert_eq!(
            (c.len(), c[0].roles["clk"].as_str(), c[0].roles["data"].as_str()),
            (1, "SCK", "DT")
        );
        assert!(c[0].score > 0.85, "{}", c[0].score);
        let values: Vec<i64> = r.iter().filter_map(|x| x["value"].as_i64()).collect();
        assert_eq!(values, sent.map(|x| x.0));
        let inputs: Vec<Option<&str>> = r.iter().map(|x| x["input"].as_str()).collect();
        assert_eq!(inputs, [None, Some("A128"), Some("B32"), Some("A64")]);
    }

    #[test]
    fn a_clock_held_high_ends_a_reading() {
        let sent = [(84213, 25), (84377, 25), (90001, 25)];
        let (_, r) = rows(&sent, Some((1, 9, 750)));
        assert_eq!((&r[1]["ok"], &r[1]["off_at"]), (&json!(false), &json!(9)));
        assert!(r[1]["value"] != 84377 && r[2]["value"] == 90001 && r[2]["ok"] == true);
        let (_, r) = rows(&sent, Some((1, 9, 400)));
        assert_eq!((&r[1]["ok"], &r[1]["value"]), (&json!(true), &json!(84377)));
    }

    #[test]
    fn a_clock_in_whole_bytes_is_none() {
        let (clk, dat, n) = lines(&[(84213, 24), (84377, 24), (90001, 32)], None);
        let v = View::new(1e7, n, vec![Channel::new("SCK", 0, &clk), Channel::new("DT", 1, &dat)]).unwrap();
        assert!(candidates(&v).is_empty());
    }
}
