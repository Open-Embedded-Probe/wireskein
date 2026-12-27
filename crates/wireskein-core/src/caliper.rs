//! What a digital caliper, a dial gauge or a scale of a milling machine puts out, a clock and a data line, by itself
//! some times a second: the 24 bits of the common ones (six nibbles, the lowest bit first: the reading in 0.01 mm or
//! 0.0005 in, its sign at bit 20, inches at bit 23), or Mitutoyo's Digimatic (13 digits of four bits: 1111 four times,
//! the sign, six decimal digits, how many of them are behind the point, the unit). A bit is taken as the clock comes
//! back to where it rests. Lines handed on by a transistor each are upside down, clock and data.

use crate::Candidate;
use crate::kernels::median;
use crate::pulse::{candidate, evidence, obj, pair_views};
use crate::view::{Channel, View};
use serde_json::{Map, Value, json};

/// A pause between two readings: so many of the clock's periods, and so long at least.
const PAUSE: f64 = 12.0;
const PAUSE_S: f64 = 2e-3;
/// The clock's period: that of a bit bang's by a slow chip.
const PERIOD_S: (f64, f64) = (20e-6, 4e-3);
/// The nibbles of the 24 bits are set apart: the time to the next is so much longer than within one.
const APART: f64 = 1.2;
/// The greatest reading of the 24 bits (2 m, or 50 in), and what a reading tells: the bits that are never set, the
/// nibbles apart. So many readings at least.
const MOST: i64 = 200_000;
const TELLS: f64 = 5.0;
const LEAST: usize = 3;
/// What a Digimatic's reading tells: sixteen 1s, digits, a point and a unit there are.
const TELLS_DIGIMATIC: f64 = 24.0;
/// The share of the readings not cut that are read.
const SHARE: f64 = 0.8;

#[derive(Clone, Copy, PartialEq)]
enum Format {
    Bits24,
    Digimatic,
}

impl Format {
    fn clocks(self) -> usize {
        match self {
            Format::Bits24 => 24,
            Format::Digimatic => 52,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Format::Bits24 => "24-bit",
            Format::Digimatic => "digimatic",
        }
    }

    /// The reading of the bits, as sent: a whole number, how many of its digits are behind the point, and its unit.
    fn read(self, b: &[u8]) -> Option<(i64, usize, &'static str)> {
        let number = |b: &[u8]| b.iter().rev().fold(0i64, |a, &x| (a << 1) | x as i64);
        match self {
            Format::Bits24 => {
                let (value, sign, inch) = (number(&b[..20]), b[20], b[23]);
                if value > MOST || b[21] + b[22] > 0 {
                    return None;
                }
                let value = if sign == 1 { -value } else { value };
                Some(if inch == 1 {
                    (value * 5, 4, "in")
                } else {
                    (value, 2, "mm")
                })
            }
            Format::Digimatic => {
                let d: Vec<i64> = b.chunks(4).map(number).collect();
                let ok = d[..4].iter().all(|&x| x == 15)
                    && [0, 8].contains(&d[4])
                    && d[5..11].iter().all(|&x| x < 10)
                    && d[11] < 6
                    && d[12] < 2;
                let value = d[5..11].iter().fold(0, |a, &x| a * 10 + x);
                ok.then_some((
                    if d[4] == 8 { -value } else { value },
                    d[11] as usize,
                    ["mm", "in"][d[12] as usize & 1],
                ))
            }
        }
    }
}

/// The clock's edges in groups, each of so many whole pulses out of the level the clock rests at, that level; the
/// groups the recording cuts are left out.
fn groups<'a>(clk: &'a Channel, rate: f64) -> Option<(Vec<&'a [i64]>, u8)> {
    let e = clk.edges;
    let period = 2.0 * median(&e.windows(2).map(|w| (w[1] - w[0]) as f64).collect::<Vec<_>>());
    if !(PERIOD_S.0 * rate..=PERIOD_S.1 * rate).contains(&period) {
        return None;
    }
    let pause = (PAUSE * period).max(PAUSE_S * rate);
    let mut at = vec![];
    let mut from = 0;
    for i in 1..e.len() {
        if (e[i] - e[i - 1]) as f64 > pause {
            at.push((from, i));
            from = i;
        }
    }
    at.push((from, e.len()));
    // (the first is whole where the line rested before it; the last where it is as long as the others)
    if (e[0] as f64) < pause {
        at.remove(0);
    }
    let whole = at.first().map(|g| g.1 - g.0)?;
    if at.len() > 1 && at.last().is_some_and(|g| g.1 - g.0 < whole) {
        at.pop();
    }
    let rests = clk.initial ^ (at.first()?.0 as u8 & 1);
    Some((at.into_iter().map(|(a, b)| &e[a..b]).collect(), rests))
}

/// Whether each nibble's end is told by a longer time to the next bit, in most of the readings.
fn in_nibbles(gs: &[&[i64]]) -> bool {
    let apart = |g: &&&[i64]| {
        let d: Vec<i64> = (1..24).map(|k| g[2 * k] - g[2 * k - 2]).collect();
        let of = |end: bool| (0..23).filter(move |k| (k % 4 == 3) == end).map(|k| d[k]);
        let (within, between) = (of(false).max(), of(true).min());
        within.zip(between).is_some_and(|(w, b)| b as f64 >= APART * w as f64)
    };
    2 * gs.iter().filter(apart).count() > gs.len()
}

fn read(clk: &Channel, dat: &Channel, rate: f64, k: i64) -> Option<Candidate> {
    let (gs, rests) = groups(clk, rate)?;
    let format = [Format::Bits24, Format::Digimatic]
        .into_iter()
        .find(|f| gs.first().is_some_and(|g| g.len() == 2 * f.clocks()))?;
    let of: Vec<&[i64]> = gs.iter().filter(|g| g.len() == 2 * format.clocks()).copied().collect();
    let few = if format == Format::Bits24 { LEAST } else { 1 };
    if of.len() < few || (format == Format::Bits24 && !in_nibbles(&of)) {
        return None;
    }
    // (through a transistor each: the clock rests low and the data is the other way about)
    let rows = |other: u8| -> Vec<Map<String, Value>> {
        (of.iter())
            .filter_map(|g| {
                let bits: Vec<u8> = g.iter().skip(1).step_by(2).map(|&t| dat.level_at(t) ^ other).collect();
                let (value, places, unit) = format.read(&bits)?;
                let shown = format!("{:.places$}", value as f64 / 10f64.powi(places as i32));
                Some(obj(vec![
                    ("s", json!(g[0])),
                    ("e", json!(g[g.len() - 1])),
                    ("value", json!(shown.parse::<f64>().unwrap_or(0.0))),
                    ("unit", json!(unit)),
                    ("text", json!(format!("{shown} {unit}"))),
                ]))
            })
            .collect()
    };
    let (rows, other) = [rests ^ 1, rests]
        .map(|other| (rows(other), other))
        .into_iter()
        .reduce(|a, b| if b.0.len() > a.0.len() { b } else { a })?;
    let share = rows.len() as f64 / gs.len() as f64;
    // (the data line goes back to where it rests after each: one that does not move is none's)
    if share < SHARE || rows.len() < few || dat.edges.len() < rows.len() {
        return None;
    }
    let tells = if format == Format::Bits24 {
        TELLS
    } else {
        TELLS_DIGIMATIC
    };
    let mut params = obj(vec![("format", json!(format.name()))]);
    if other == 1 {
        params.insert("inverted".into(), json!(true));
    }
    Some(candidate(
        "caliper",
        &[("clk", clk.name), ("data", dat.name)],
        share * evidence(rows.len() as f64 * tells),
        params,
        obj(vec![("readings", json!(rows.len())), ("bursts", json!(gs.len()))]),
        "readings",
        &rows,
        k,
    ))
}

/// The readings of a part: each line that comes in bursts of as many clocks, with each other line, the best of its
/// views.
pub fn candidates(view: &View) -> Vec<Candidate> {
    let mut out = vec![];
    for a in view.channels.iter().filter(|c| c.edges.len() >= 48) {
        for b in view.channels.iter().filter(|c| c.name != a.name) {
            let mut best: Option<Candidate> = None;
            for (ea, eb, k) in pair_views(a, b, view.n_samples) {
                let clk = Channel::new(a.name, a.initial, &ea);
                let dat = Channel::new(b.name, b.initial, &eb);
                if let Some(r) = read(&clk, &dat, view.rate, k)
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

    /// Readings of so many bits at 1 MS/s, as a caliper sends them: the clock rests high, low for 130 us a bit, the
    /// data set 25 us before it comes back; a nibble's end longer by `apart`.
    fn lines(sent: &[Vec<u8>], apart: i64) -> (Vec<i64>, Vec<i64>, i64) {
        let (mut clk, mut dat, mut level) = (vec![], vec![], 1u8);
        for (i, bits) in sent.iter().enumerate() {
            let mut t = 20_000 + 72_000 * i as i64;
            for (k, &b) in bits.iter().enumerate() {
                if b != level {
                    dat.push(t + 105);
                    level = b;
                }
                clk.extend([t, t + 130]);
                t += 180 + if k % 4 == 3 { apart } else { 0 };
            }
            if level == 0 {
                dat.push(t + 500);
                level = 1;
            }
        }
        (clk, dat, 20_000 + 72_000 * sent.len() as i64)
    }

    fn bits24(value: i64, inch: bool) -> Vec<u8> {
        let n = value.abs() | ((value < 0) as i64) << 20 | (inch as i64) << 23;
        (0..24).map(|k| (n >> k & 1) as u8).collect()
    }

    fn texts(clk: Channel, dat: Channel, n: i64) -> Vec<String> {
        let v = View::new(1e6, n, vec![clk, dat]).unwrap();
        let c = candidates(&v);
        let Some(c) = c.first() else { return vec![] };
        assert_eq!((c.roles["clk"].as_str(), c.roles["data"].as_str()), ("C", "D"));
        assert!(c.score > crate::SPECIFIC, "{}", c.score);
        let lay: Value = serde_json::from_str(c.layers.get()).unwrap();
        let rows = lay["readings"].as_array().unwrap();
        rows.iter().map(|r| r["text"].as_str().unwrap().to_string()).collect()
    }

    #[test]
    fn the_24_bits_of_a_caliper() {
        let sent = [
            bits24(12345, false),
            bits24(-12345, false),
            bits24(0, false),
            bits24(1111, true),
            bits24(1, true),
        ];
        let said = ["123.45 mm", "-123.45 mm", "0.00 mm", "0.5555 in", "0.0005 in"];
        let (clk, dat, n) = lines(&sent, 190);
        assert_eq!(texts(Channel::new("C", 1, &clk), Channel::new("D", 1, &dat), n), said);
        // (through a transistor each)
        assert_eq!(texts(Channel::new("C", 0, &clk), Channel::new("D", 0, &dat), n), said);
        // (three bytes in a row of some SPI: no nibbles; and two readings are too few)
        let (clk, dat, n) = lines(&sent, 0);
        assert!(texts(Channel::new("C", 1, &clk), Channel::new("D", 1, &dat), n).is_empty());
        let (clk, dat, n) = lines(&sent[..2], 190);
        assert!(texts(Channel::new("C", 1, &clk), Channel::new("D", 1, &dat), n).is_empty());
    }

    #[test]
    fn a_digimatic() {
        let sent = |digits: [u8; 9]| -> Vec<u8> {
            let all = [15u8; 4].iter().chain(&digits).copied().collect::<Vec<_>>();
            all.iter().flat_map(|d| (0..4).map(move |k| d >> k & 1)).collect()
        };
        let rows = [sent([0, 0, 0, 1, 2, 3, 4, 2, 0]), sent([8, 0, 0, 5, 5, 5, 5, 4, 1])];
        let (clk, dat, n) = lines(&rows, 0);
        assert_eq!(
            texts(Channel::new("C", 1, &clk), Channel::new("D", 1, &dat), n),
            ["12.34 mm", "-0.5555 in"]
        );
        // (a digit past nine: another device's)
        let (clk, dat, n) = lines(&[sent([0, 0, 0, 1, 12, 3, 4, 2, 0])], 0);
        assert!(texts(Channel::new("C", 1, &clk), Channel::new("D", 1, &dat), n).is_empty());
    }
}
