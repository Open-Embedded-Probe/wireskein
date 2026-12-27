//! An absolute encoder asked by a clock (SSI): the clock rests high, each of its trains takes the position out, the
//! highest bit first, in binary or a Gray code; after the last clock the encoder holds its line low for some 20 us, then
//! lets it go high. And BiSS C, the same two lines: the encoder's line falls, comes back for a start bit, and after the
//! position say an error and a warning bit (low where they are so) and a check of six bits. The Python engine has none.

use serde_json::{Map, Value, json};

use crate::Candidate;
use crate::kernels::median;
use crate::pulse::{candidate, evidence, obj, pair_views};
use crate::view::{Channel, View};

/// Trains at least, and the bits of one from and to.
const TRAINS: usize = 8;
const BITS: (usize, usize) = (8, 48);
/// A rest is so many of the clock's periods at least.
const REST: f64 = 4.0;
/// The share of the trains that are as the others: their length, the data let go once in their rest.
const SHARE: f64 = 0.9;
/// The data is let go so long after the last clock (s), from and to; the same each time, this near.
const HOLD_S: (f64, f64) = (3e-6, 60e-6);
const HOLD_NEAR: f64 = 0.35;
/// From one train to the next the position goes on by this part of a turn at most, in most of them.
const STEP: f64 = 1.0 / 32.0;
/// What a train tells: how it ends, where it goes on from; a BiSS's check.
const TELLS: f64 = 3.0;
const TELLS_BISS: f64 = 7.0;

/// One train: its rises, and the bits the data has by the end of each one's period.
struct Train {
    s: i64,
    e: i64,
    bits: Vec<u8>,
}

/// The number of the bits, the highest first.
fn number(b: &[u8]) -> u64 {
    b.iter().fold(0, |v, x| v << 1 | u64::from(*x))
}

/// The number a Gray code stands for.
fn from_gray(mut g: u64) -> u64 {
    let mut shift = 32;
    while shift > 0 {
        g ^= g >> shift;
        shift /= 2;
    }
    g
}

/// BiSS's check: x^6 + x + 1, its bits sent the other way about.
fn crc6(bits: &[u8]) -> u8 {
    let c = bits.iter().fold(0u8, |c, b| {
        let out = (c >> 5 ^ b) & 1;
        (c << 1 & 0x3F) ^ (3 * out)
    });
    c ^ 0x3F
}

/// The clock's trains, of as many pulses out of high each, and its period.
fn trains(clk: &Channel, dat: &Channel) -> Option<(Vec<Train>, f64)> {
    let e = clk.edges;
    if clk.initial != 1 || e.len() < 2 * TRAINS * BITS.0 {
        return None;
    }
    let falls: Vec<f64> = e
        .as_chunks::<2>()
        .0
        .windows(2)
        .map(|w| (w[1][0] - w[0][0]) as f64)
        .collect();
    let period = median(&falls);
    let all: Vec<&[i64]> = e.chunk_by(|a, b| ((b - a) as f64) < REST * period).collect();
    let lengths: Vec<f64> = all.iter().map(|t| t.len() as f64).collect();
    let n = median(&lengths) as usize;
    let whole: Vec<&[i64]> = all.iter().filter(|t| t.len() == n).copied().collect();
    if !n.is_multiple_of(2)
        || !(BITS.0..=BITS.1).contains(&(n / 2))
        || whole.len() < TRAINS
        || (whole.len() as f64) < SHARE * all.len() as f64
    {
        return None;
    }
    let of = |t: &&[i64]| Train {
        s: t[0],
        e: t[t.len() - 1],
        // (put out at a rise: there by the clock's next, or as long after the last)
        bits: (t.iter().skip(1).step_by(2))
            .map(|r| dat.level_at(r + (0.45 * period) as i64))
            .collect(),
    };
    Some((whole.iter().map(of).collect(), period))
}

/// Whether the data is let go once in the rest after each train, as long after it.
fn let_go(ts: &[Train], dat: &Channel, rate: f64, period: f64) -> bool {
    let mut holds = vec![];
    for (k, t) in ts.iter().enumerate() {
        let from = t.e + (0.45 * period) as i64;
        let next = ts.get(k + 1).map_or(i64::MAX, |x| x.s);
        let (a, b) = (
            dat.edges.partition_point(|x| *x <= from),
            dat.edges.partition_point(|x| *x < next),
        );
        // (low at the last clock's end, or soon after it, then high and that is all)
        match dat.edges[a..b] {
            [up] if dat.level_at(from) == 0 => holds.push((up - t.e) as f64),
            [_, up] if dat.level_at(from) == 1 => holds.push((up - t.e) as f64),
            _ => {}
        }
    }
    if (holds.len() as f64) < SHARE * (ts.len() - 1) as f64 || holds.is_empty() {
        return false;
    }
    let mid = median(&holds);
    let near = holds
        .iter()
        .filter(|h| (*h - mid).abs() <= (HOLD_NEAR * mid).max(1.0))
        .count();
    (HOLD_S.0..=HOLD_S.1).contains(&(mid / rate)) && near as f64 >= SHARE * holds.len() as f64
}

/// Whether a BiSS's train holds its check, its position from and to these.
fn checks(t: &Train, (from, to): (usize, usize)) -> bool {
    t.bits[from - 2] == 1 && crc6(&t.bits[from..to + 2]) == number(&t.bits[to + 2..to + 8]) as u8
}

/// Where in a BiSS's trains the position is, from and to: its error bit, its warning bit and the check are after it.
/// None where the checks do not hold.
fn biss(ts: &[Train]) -> Option<(usize, usize)> {
    let b = &ts[0].bits;
    let low = b.iter().position(|x| *x == 0)?;
    // (the start bit, one of the register's, the position)
    let from = low + b[low..].iter().position(|x| *x == 1)? + 2;
    (0..4).find_map(|over| {
        let to = b.len().checked_sub(8 + over).filter(|to| *to >= from + 6)?;
        let good = ts.iter().filter(|t| checks(t, (from, to))).count();
        (good as f64 >= SHARE * ts.len() as f64).then_some((from, to))
    })
}

/// How far a position goes from each train to the next, as a part of a turn, the middle one; None where it stays.
fn step(v: &[u64], bits: usize) -> Option<f64> {
    let turn = 1u64 << bits;
    let d: Vec<f64> = (v.windows(2))
        .map(|w| w[0].abs_diff(w[1]))
        .map(|d| d.min(turn - d) as f64 / turn as f64)
        .collect();
    let moved: Vec<f64> = d.into_iter().filter(|x| *x > 0.0).collect();
    (moved.len() >= TRAINS / 2).then(|| {
        let far = moved.iter().filter(|x| **x > STEP).count();
        if far as f64 > (1.0 - SHARE) * moved.len() as f64 {
            1.0
        } else {
            moved.iter().sum::<f64>() / moved.len() as f64
        }
    })
}

fn read(clk: &Channel, dat: &Channel, rate: f64, k: i64) -> Option<Candidate> {
    let (ts, period) = trains(clk, dat)?;
    if dat.edges.len() < ts.len() || !let_go(&ts, dat, rate, period) {
        return None;
    }
    let framed = biss(&ts);
    let (format, code, values, bits, tells) = if let Some((from, to)) = framed {
        let v: Vec<u64> = ts.iter().map(|t| number(&t.bits[from..to])).collect();
        ("biss", "binary", v, to - from, TELLS_BISS)
    } else {
        // (a clock more than the bits: the line is low already)
        let over = usize::from(ts.iter().all(|t| t.bits.last() == Some(&0)));
        let n = ts[0].bits.len() - over;
        let raw: Vec<u64> = ts.iter().map(|t| number(&t.bits[..n])).collect();
        let gray: Vec<u64> = raw.iter().map(|x| from_gray(*x)).collect();
        let (a, b) = (step(&raw, n)?, step(&gray, n)?);
        if a.min(b) > STEP {
            return None;
        }
        if b < a {
            ("ssi", "gray", gray, n, TELLS)
        } else {
            ("ssi", "binary", raw, n, TELLS)
        }
    };
    let turn = 1u64 << bits;
    let rows: Vec<Map<String, Value>> = (ts.iter().zip(&values))
        .map(|(t, v)| {
            let sound = framed.is_none_or(|at| checks(t, at));
            let mut text = format!("position {v} of {turn}");
            if let Some((_, to)) = framed {
                for (k, what) in [(0, ", error"), (1, ", warning")] {
                    if t.bits[to + k] == 0 {
                        text.push_str(what);
                    }
                }
            }
            if !sound {
                text.push_str(", its check fails");
            }
            obj(vec![
                ("s", json!(t.s)),
                ("e", json!(t.e)),
                ("value", json!(v)),
                ("ok", json!(sound)),
                ("text", json!(text)),
            ])
        })
        .collect();
    let params = obj(vec![
        ("format", json!(format)),
        ("code", json!(code)),
        ("bits", json!(bits)),
    ]);
    let ev = obj(vec![("trains", json!(ts.len()))]);
    let score = evidence(ts.len() as f64 * tells);
    Some(candidate(
        "ssi",
        &[("clk", clk.name), ("data", dat.name)],
        score,
        params,
        ev,
        "frames",
        &rows,
        k,
    ))
}

/// The encoders of a part: each line that comes in trains, with each other line, the best of its views.
pub fn candidates(view: &View) -> Vec<Candidate> {
    let mut out = vec![];
    for a in view.channels.iter().filter(|c| c.edges.len() >= 2 * TRAINS * BITS.0) {
        for b in view
            .channels
            .iter()
            .filter(|c| c.name != a.name && c.edges.len() >= TRAINS)
        {
            let read_of = |(ea, eb, k): (Vec<i64>, Vec<i64>, i64)| {
                let (clk, dat) = (
                    Channel::new(a.name, a.initial, &ea),
                    Channel::new(b.name, b.initial, &eb),
                );
                read(&clk, &dat, view.rate, k)
            };
            let best = pair_views(a, b, view.n_samples)
                .into_iter()
                .filter_map(read_of)
                .reduce(|x, y| if y.score > x.score { y } else { x });
            // (a select that is let go as the data is: a chip on SPI, its line pulled up)
            let selected = |c: &Candidate| {
                let rows: Value = serde_json::from_str(c.layers.get()).unwrap_or_default();
                let ends: Vec<i64> = rows["frames"]
                    .as_array()
                    .map(|f| f.iter().filter_map(|x| x["e"].as_i64()).collect())
                    .unwrap_or_default();
                let few = 2 * ends.len() + 2;
                view.channels.iter().filter(|o| o.edges.len() <= few).any(|o| {
                    let goes = |e: &&i64| {
                        let k = o.edges.partition_point(|x| x < *e);
                        let up = b.edges.partition_point(|x| x < *e);
                        let until = b.edges.get(up + 1).or(b.edges.get(up)).copied().unwrap_or(**e);
                        o.edges.get(k).is_some_and(|x| *x <= until + 2)
                    };
                    o.name != a.name && o.name != b.name && 2 * ends.iter().filter(goes).count() > ends.len()
                })
            };
            out.extend(best.filter(|c| !selected(c)));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Trains of bits at 16 MS/s, 500 kHz: put out 2 ticks after each rise, the line held low for 20 us after them.
    fn lines(sent: &[Vec<u8>]) -> (Vec<i64>, Vec<i64>, i64) {
        let (mut clk, mut dat, mut level, mut t) = (vec![], vec![], 1u8, 20_000);
        for bits in sent {
            let mut put = |at: i64, b: u8| {
                if b != level {
                    dat.push(at);
                    level = b;
                }
            };
            for b in bits {
                clk.extend([t, t + 16]);
                put(t + 18, *b);
                t += 32;
            }
            put(t + 1, 0);
            put(t + 320, 1);
            t += 16_000;
        }
        (clk, dat, t)
    }

    fn told(sent: &[Vec<u8>]) -> Option<(Value, Vec<String>)> {
        let (clk, dat, n) = lines(sent);
        let v = View::new(16e6, n, vec![Channel::new("C", 1, &clk), Channel::new("D", 1, &dat)]).unwrap();
        let c = candidates(&v).into_iter().next()?;
        assert!(c.score > crate::SPECIFIC, "{}", c.score);
        let lay: Value = serde_json::from_str(c.layers.get()).unwrap();
        let rows = lay["frames"].as_array().unwrap();
        let texts = rows.iter().map(|r| r["text"].as_str().unwrap().to_string()).collect();
        Some((Value::Object(c.params), texts))
    }

    fn bits(v: u64, n: usize) -> Vec<u8> {
        (0..n).rev().map(|k| (v >> k & 1) as u8).collect()
    }

    #[test]
    fn a_position_in_gray_and_in_binary() {
        let at: Vec<u64> = (0..20).map(|k| 1000 + 7 * k).collect();
        let gray: Vec<Vec<u8>> = at.iter().map(|p| [bits(p ^ p >> 1, 13), vec![0]].concat()).collect();
        let (params, texts) = told(&gray).unwrap();
        assert_eq!(params, json!({"format": "ssi", "code": "gray", "bits": 13}));
        assert_eq!(texts[..2], ["position 1000 of 8192", "position 1007 of 8192"]);
        let plain: Vec<Vec<u8>> = at.iter().map(|p| bits(*p << 1 | 1, 14)).collect();
        assert_eq!(told(&plain).unwrap().0["code"], "binary");
        // (numbers that jump about are no shaft's)
        let wild: Vec<Vec<u8>> = (0..20u64).map(|k| bits(((k * 2654435761) >> 7) & 0x1FFF, 13)).collect();
        assert!(told(&wild).is_none());
    }

    #[test]
    fn a_biss_with_its_check() {
        assert_eq!(crc6(&[]), 0x3F);
        let frame = |p: u64, error: u8, bad: u8| {
            let d = [bits(p, 18), vec![error, 1]].concat();
            let c = crc6(&d) ^ bad;
            [vec![1, 0, 0, 1, 0], d, bits(u64::from(c), 6)].concat()
        };
        let sent: Vec<Vec<u8>> = (0..20)
            .map(|k| frame(5000 + 70_000 * k % 200_000, u8::from(k != 3), u8::from(k == 7)))
            .collect();
        let (params, texts) = told(&sent).unwrap();
        assert_eq!(params, json!({"format": "biss", "code": "binary", "bits": 18}));
        assert_eq!(texts[0], "position 5000 of 262144");
        assert!(
            texts[3].ends_with(", error") && texts[7].ends_with("its check fails"),
            "{texts:?}"
        );
    }
}
