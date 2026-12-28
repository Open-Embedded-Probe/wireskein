//! A line that pulses once between every two of a clock's transfers (a shift register's latch, 74HC595, or its load):
//! it says where they end as a select does (Python's `_engine/beside.py`, `latched`).

use crate::Candidate;
use crate::view::View;

const TRANSFERS: usize = 4; // transfers at least
const CHANGES: usize = 16; // changes of the clock in each (a byte's)
const REST: i64 = 4; // a rest this many times the clock's middle run ends a transfer
const PULSE: f64 = 0.5; // the pulse takes this share of the rest at most

pub fn within(e: &[i64], a: i64, b: i64) -> &[i64] {
    &e[e.partition_point(|&x| x < a)..e.partition_point(|&x| x < b)]
}

/// A clock's transfers (its first and last change), of as many changes each.
fn transfers(e: &[i64]) -> Option<Vec<(i64, i64)>> {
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

/// The pulses of a line's changes, one between every two of a clock's transfers and none in them: the transfer's end,
/// the pulse, the next one's start.
pub fn latched(line: &[i64], clock: &[i64]) -> Option<Vec<[i64; 4]>> {
    if line.len() < 2 * (TRANSFERS - 1) || line.len() > clock.len() / 4 {
        return None;
    }
    let t = transfers(clock)?;
    if t.iter().any(|&(a, b)| !within(line, a, b).is_empty()) {
        return None;
    }
    (t.windows(2))
        .map(|g| match *within(line, g[0].1, g[1].0) {
            [a, b] if (b - a) as f64 <= PULSE * (g[1].0 - g[0].1) as f64 => Some([g[0].1, a, b, g[1].0]),
            _ => None,
        })
        .collect()
}

/// An SPI bus with no select, its transfers told apart by a line of no other use that pulses so: read the surer.
pub(crate) fn lift(view: &View, spis: &mut [Candidate]) {
    for c in spis.iter_mut().filter(|c| !c.roles.contains_key("cs")) {
        let Some(clk) = c.roles.get("clk").and_then(|n| view.channel(n)) else {
            continue;
        };
        let beside = |l: &&crate::view::Channel| !c.roles.values().any(|n| n == l.name);
        if (view.channels.iter().filter(beside)).any(|l| latched(l.edges, clk.edges).is_some()) {
            c.evidence.insert("latched".into(), true.into());
            c.score += 0.5 * (1.0 - c.score) * c.score;
        }
    }
}
