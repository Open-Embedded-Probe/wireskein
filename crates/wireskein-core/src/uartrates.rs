//! A UART whose rate changes more than once (a loader told to go faster and back, a meter asked slowly): the stretches
//! between idles that the rate read does not fit are read at a rate of their own, where all of it reads well there.
//! The first switch is found without this (`uart::segments`); the Python engine finds no more than that.

use crate::uart::{Chars, chars, unit_of};

/// A stretch read at one bit time: from, to, the bit time, its characters.
pub(crate) type Block = (i64, i64, f64, Chars);

/// Idle for so many bits parts what is sent in bursts.
const IDLE: f64 = 12.0;
/// The shortest run of a slower stretch, the runs too short for a bit of a faster one: in bits of the rate read.
const SLOWER: f64 = 1.5;
const FASTER: f64 = 0.7;
/// ... this share of its runs and more.
const FAST_RUNS: f64 = 0.2;
/// A stretch of its own rate has so many characters and more, all of them well framed, or so many of `MANY` and more.
const FEW: usize = 5;
const MANY: usize = 20;
const GOOD: f64 = 0.95;
/// Its runs are whole bits this near, this share of them.
const NEAR: f64 = 0.2;

/// The runs of a line: where each begins, how long it is, its level.
pub(crate) struct Runs<'a> {
    pub start: &'a [i64],
    pub length: &'a [i64],
    pub level: &'a [u8],
    pub idle: u8,
}

/// How a burst's runs are beside the rate read: 0 as long, 1 all longer, 2 many too short.
fn kind(r: &Runs, from: usize, to: usize, u: f64) -> u8 {
    let act = (from..to).filter(|&i| r.level[i] != r.idle).map(|i| r.length[i] as f64);
    let (mut n, mut short, mut least) = (0usize, 0usize, f64::INFINITY);
    for x in act {
        n += 1;
        short += usize::from(x < FASTER * u);
        least = least.min(x);
    }
    match n {
        0 => 0,
        _ if least >= SLOWER * u => 1,
        _ if short as f64 >= FAST_RUNS * n as f64 => 2,
        _ => 0,
    }
}

/// The stretch's own bit time and characters, where it reads well.
fn own(r: &Runs, runs: (usize, usize), span: (i64, i64), l: usize) -> Option<(f64, Chars)> {
    let u = unit_of(r.start, r.length, r.level, r.idle, span.0, span.1)?;
    let inside: Vec<f64> = (runs.0..runs.1)
        .map(|i| r.length[i] as f64 / u)
        .filter(|x| *x < l as f64)
        .collect();
    let whole = inside
        .iter()
        .filter(|x| **x > 0.5 && (*x - x.round()).abs() <= NEAR)
        .count();
    if (whole as f64) < GOOD * inside.len() as f64 {
        return None;
    }
    let c = chars(r.start, r.length, r.level, r.idle, span.0, span.1, u, l);
    let ok = c.ok.iter().filter(|o| **o).count();
    let good = ok == c.ok.len() || ok >= MANY && ok as f64 >= GOOD * c.ok.len() as f64;
    (good && ok >= FEW && c.breaks.len() * MANY <= ok).then_some((u, c))
}

/// Whether a stretch reads through at a bit time, every character well framed (at the usual ten bits, or at `l`): what
/// has only long runs may be bytes such as 0xF0, five bits low each, and no slower rate. (A break or so among them is
/// one; what is slower has them in most of its characters.)
fn reads(r: &Runs, (s0, s1): (i64, i64), u: f64, l: usize) -> bool {
    let c = chars(r.start, r.length, r.level, r.idle, s0, s1, u, l);
    !c.ok.is_empty() && FEW * c.breaks.len() <= c.ok.len() && c.ok.iter().all(|o| *o)
}

/// The spans of `uart::segments`, without a switch to a slower rate where the faster one reads what is there.
pub(crate) fn joined(r: &Runs, spans: Vec<(i64, i64, f64)>) -> Vec<(i64, i64, f64)> {
    let mut out: Vec<(i64, i64, f64)> = vec![];
    for (s0, s1, u) in spans {
        match out.last_mut() {
            Some(p) if p.2 < u && reads(r, (s0, s1), p.2, 10) => p.1 = s1,
            Some(p) if u < p.2 && reads(r, (p.0, p.1), u, 10) => (p.1, p.2) = (s1, u),
            _ => out.push((s0, s1, u)),
        }
    }
    out
}

/// A block, or in its place those of the rates it is of.
pub(crate) fn settle(r: &Runs, (s0, s1, u, c): Block) -> Vec<Block> {
    let l = c.bits;
    if c.breaks.is_empty() && c.ok.iter().all(|o| *o) {
        return vec![(s0, s1, u, c)];
    }
    let (a, b) = (
        r.start.partition_point(|x| *x < s0),
        r.start.partition_point(|x| *x < s1),
    );
    // the bursts, those of a kind beside each other as one: the runs, and the kind
    let mut parts: Vec<(usize, usize, u8)> = vec![];
    let mut from = a;
    for i in a..=b {
        let rest = i < b && r.level[i] == r.idle && r.length[i] as f64 >= IDLE * u;
        if i < b && !rest {
            continue;
        }
        if i > from {
            let k = kind(r, from, i, u);
            match parts.last_mut() {
                Some(p) if p.2 == k => p.1 = i,
                _ => parts.push((from, i, k)),
            }
        }
        from = i + 1;
    }
    if parts.len() < 2 || parts.iter().all(|p| p.2 == 0) {
        return vec![(s0, s1, u, c)];
    }
    let mid = |i: usize| r.start[i] + r.length[i] / 2;
    let edge = |k: usize| if k == 0 { s0 } else { mid(parts[k].0 - 1) };
    let mut out: Vec<Block> = vec![];
    // (what is read at the block's rate, from here)
    let mut kept = s0;
    let keep = |from: i64, to: i64, out: &mut Vec<Block>| {
        if to > from {
            out.push((from, to, u, chars(r.start, r.length, r.level, r.idle, from, to, u, l)));
        }
    };
    for (k, &(from, to, kind)) in parts.iter().enumerate() {
        let span = (edge(k), if k + 1 < parts.len() { edge(k + 1) } else { s1 });
        if kind == 0 {
            continue;
        }
        if reads(r, span, u, l) {
            continue;
        }
        if let Some((u, c)) = own(r, (from, to), span, l) {
            keep(kept, span.0, &mut out);
            out.push((span.0, span.1, u, c));
            kept = span.1;
        }
    }
    if out.is_empty() {
        return vec![(s0, s1, u, c)];
    }
    keep(kept, s1, &mut out);
    out
}
