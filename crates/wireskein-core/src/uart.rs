//! UART on one line (R1 of bench/notes/2026-11-24-rust-plan.ja.md), after the Python main engine's reading
//! (`_engine/typed.py` chars, `survey.char_length`, `staged.UartPlugin`), not a copy of it: judged on the bench against
//! it, equal or better. What it leaves out for now (each a candidate to add when the bench shows the need): rate
//! switches inside a line (one block), views with spikes or bounces taken out, other lines' evidence (keeping to a
//! clock, a select's windows), the LIN / DMX512 / USB / CEC rivals.

use crate::features::{Features, estimate_units, features};
use crate::kernels::{chain, debounce, deglitch, gated, last_at_or_before, median, quantile, runs, shortest_first};
use crate::view::{Channel, View};
use serde_json::{Map, Value, json};

pub const CLAIM_COST: f64 = 0.3;
pub const ASYNC_MIN_UNIT: f64 = 2.0;
pub const START_PREFIX: usize = 20000;
pub const REFIT_MIN: f64 = 0.002;
pub const UART_CLOCK_LIKE: f64 = 0.2;
pub const UART_FIXED_BITS: f64 = 0.25;
pub const UART_PACED: f64 = 0.5;
pub const GRID_LOW: f64 = 0.88;
pub const GRID_SPAN: f64 = 0.04;
pub const GRID_TOLD: f64 = 0.95;
pub const UART_PARITY_HOLDS: f64 = 0.98;
pub const UART_PARITY_MIN: usize = 8;
pub const UART_PARITY_BOTH: f64 = 0.05;
pub const UART_OTHER_IDLE: f64 = 0.9;
pub const UART_REST_BITS: f64 = 11.0;
/// A line that rests at neither level, its characters framed poorly: at least this share under the other level, for
/// that reading to be taken.
pub const UART_IN_STREAM: f64 = 0.95;
pub const UART_RESTS: usize = 2;
/// characters, this many or more, nearly all with their first bit set: a start bit read as data (`upside_down`)
pub const UART_START_READ: usize = 8;
pub const TWO_VALUES: f64 = 0.6;
pub const UART_SYNC: f64 = 0.2;
pub const UART_OVERSAMPLED: f64 = 1.5; // a bit this many periods of a clock or more: no data of that clock (between 1 and 2)
pub const UART_CEC: f64 = 0.5; // a line's low pulses inside CEC's messages past this share: no UART's
pub const SYNC_MIN_PERIOD: f64 = 4.0;
pub const CLOCKS_A_BUS: f64 = 0.8;
pub const CLOCKS_A_BUS_ASYNC: f64 = 0.6;
pub const UART_FRAMED: f64 = 0.35;
pub const UART_SHORT: usize = 9; // characters this many bits or shorter (7N1), resting low, at no rate of UARTs' own: ...
pub const UART_STRANGE: f64 = 0.7; // ... another bus's data line, its clock not captured: this share of the score
pub const DMX_BAUD: f64 = 250000.0;
pub const DMX_RATE_TOL: f64 = 0.03;
pub const DMX_ONE_PACKET: usize = 24;

/// The characters between consecutive breaks: [(values & 0xFF, ok)] (`plugins_uartlike._split_on_breaks`).
fn split_on_breaks(ch: &Chars) -> Vec<(Vec<i64>, Vec<bool>)> {
    let mut b = ch.breaks.clone();
    b.push(i64::MAX);
    b.windows(2)
        .map(|w| {
            let lo = ch.start.partition_point(|&s| s <= w[0]);
            let hi = ch.start.partition_point(|&s| s < w[1]);
            let (lo, hi) = (lo.min(hi), hi);
            (
                ch.values[lo..hi].iter().map(|&x| x & 0xFF).collect(),
                ch.ok[lo..hi].to_vec(),
            )
        })
        .collect()
}

pub fn lin_pid(ident: i64) -> i64 {
    let b: Vec<i64> = (0..6).map(|i| (ident >> i) & 1).collect();
    let p0 = b[0] ^ b[1] ^ b[2] ^ b[4];
    let p1 = 1 - (b[1] ^ b[3] ^ b[4] ^ b[5]);
    ident | (p0 << 6) | (p1 << 7)
}

pub fn lin_checksum(data: &[i64], pid: i64) -> i64 {
    let mut s = pid;
    for &x in data {
        s += x;
        s = (s & 0xFF) + (s >> 8);
    }
    !s & 0xFF
}

/// What a break's characters are as a LIN frame: a sync 0x55, an identifier with its parity, data, a checksum of the
/// identifier and the data (enhanced) or of the data alone (classic, LIN 1's).
struct LinFrame {
    sync: bool,
    parity: bool,
    checksum: bool,
    classic: bool,
    /// a header alone: no slave answers
    silent: bool,
}

/// None: too few characters for a frame, and no header.
fn lin_frame(v: &[i64]) -> Option<LinFrame> {
    let &[first, pid, ..] = v else { return None };
    let (sync, parity) = (first == 0x55, lin_pid(pid & 0x3F) == pid);
    if v.len() == 2 {
        return (sync && parity).then_some(LinFrame {
            sync,
            parity,
            checksum: false,
            classic: false,
            silent: true,
        });
    }
    let (data, cs) = (&v[2..v.len() - 1], v[v.len() - 1]);
    let enhanced = lin_checksum(data, pid) == cs;
    let classic = !enhanced && lin_checksum(data, 0) == cs;
    Some(LinFrame {
        sync,
        parity,
        checksum: enhanced || classic,
        classic,
        silent: false,
    })
}

/// LIN's frames counted: the whole ones and the headers nobody answers, and what held of their checks (three a frame,
/// two a header).
#[derive(Default)]
struct LinCount {
    frames: usize,
    silent: usize,
    sync: usize,
    parity: usize,
    checksum: usize,
}

impl LinCount {
    fn add(&mut self, f: &LinFrame) {
        if f.silent {
            self.silent += 1;
            return;
        }
        self.frames += 1;
        self.sync += f.sync as usize;
        self.parity += f.parity as usize;
        self.checksum += f.checksum as usize;
    }

    fn passed(&self) -> f64 {
        let held = self.sync + self.parity + self.checksum + 2 * self.silent;
        held as f64 / (3 * self.frames + 2 * self.silent).max(1) as f64
    }

    /// Whether there are enough to tell LIN: two frames, three headers with no answer at all, or one frame
    /// whose sync, identifier and checksum all hold.
    fn enough(&self) -> bool {
        self.frames == 1 && self.sync + self.parity + self.checksum == 3
            || self.frames >= 2
            || self.frames + self.silent >= 3
    }
}

/// Whether a DMX512 packet's characters (its start code first) are an RDM message whose checksum holds: start code CC,
/// 01, its length to the checksum's two bytes (what follows is the answer to a search, without a break).
fn rdm_ok(v: &[i64]) -> bool {
    if v.len() < 26 || v[0] != 0xCC || v[1] != 1 || v[2] < 24 || v[2] as usize > v.len() - 2 {
        return false;
    }
    let n = v[2] as usize;
    v[..n].iter().sum::<i64>() & 0xFFFF == v[n] << 8 | v[n + 1]
}

/// How far the characters are framed by breaks the way LIN or DMX512 frames them (`UartPlugin`'s framed_by_breaks):
/// the share of LIN's checks that hold, or of DMX512 packets with start code 0 (or RDM's) at its rate; 0 with no breaks.
fn framed_by_breaks(ch: &Chars, baud: f64) -> f64 {
    if ch.breaks.is_empty() {
        return 0.0;
    }
    let segs = split_on_breaks(ch);
    let mut framed: f64 = 0.0;
    let mut lin = LinCount::default();
    for f in segs.iter().filter_map(|(v, _)| lin_frame(v)) {
        lin.add(&f);
    }
    if lin.enough() && (ch.breaks.len() >= 2 || lin_usual(baud)) {
        framed = framed.max(lin.passed());
    }
    // DMX512: start code 0, at 250 kbaud
    let (mut packets, mut zero, mut chars) = (0usize, 0usize, 0usize);
    for (v, ok) in segs.iter().filter(|(v, _)| v.len() >= 2) {
        packets += 1;
        zero += (v[0] == 0 || rdm_ok(v)) as usize;
        chars += ok.len();
    }
    if (baud / DMX_BAUD - 1.0).abs() < DMX_RATE_TOL && (packets >= 2 || (packets == 1 && chars >= DMX_ONE_PACKET)) {
        framed = framed.max(zero as f64 / packets as f64);
    }
    framed
}

/// Characters read in a block: L bits each (start, data, any parity, one stop).
#[derive(Debug, Clone)]
pub struct Chars {
    pub bits: usize,
    pub values: Vec<i64>,
    pub ok: Vec<bool>,
    pub start: Vec<i64>,
    pub breaks: Vec<i64>,
}

fn rnd(x: f64) -> f64 {
    x.round_ties_even()
}

/// The bit time, not a fraction of it (`typed._unfold`).
fn unfold(runs: &[i64], mut unit: f64) -> f64 {
    loop {
        let real: Vec<f64> = runs
            .iter()
            .map(|&r| r as f64)
            .filter(|&r| r >= 0.75 * unit)
            .map(|r| r / unit)
            .filter(|&r| (r - rnd(r)).abs() < 0.25 && rnd(r) >= 1.0)
            .collect();
        if real.len() < 12 {
            return unit;
        }
        let even = real.iter().filter(|&&r| rnd(rnd(r)) as i64 % 2 == 0).count() as f64 / real.len() as f64;
        if even < 0.9 {
            return unit;
        }
        unit *= 2.0;
    }
}

/// The bit time of a stretch (`typed.async_segments.unit_of`).
pub(crate) fn unit_of(start: &[i64], length: &[i64], level: &[u8], idle: u8, s0: i64, s1: i64) -> Option<f64> {
    let n = start.len();
    let sel: Vec<usize> = (0..n).filter(|&i| start[i] >= s0 && start[i] < s1).collect();
    let act: Vec<i64> = sel
        .iter()
        .filter(|&&i| level[i] != idle && i != 0 && i != n - 1)
        .map(|&i| length[i])
        .collect();
    let r: Vec<i64> = if act.len() >= 12 {
        act
    } else if sel.len() > 2 {
        sel[1..sel.len() - 1].iter().map(|&i| length[i]).collect()
    } else {
        sel.iter().map(|&i| length[i]).collect()
    };
    let cands = estimate_units(&r, 12.0, 8);
    if cands.is_empty() {
        return None;
    }
    let mut rr: Vec<f64> = r.iter().filter(|&&x| x > 1).map(|&x| x as f64).collect();
    rr.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let shortest = if rr.is_empty() {
        cands[0].samples
    } else {
        quantile(&rr, 0.02)
    };
    let best = cands.iter().map(|c| c.fit).fold(f64::MIN, f64::max);
    let ok = cands
        .iter()
        .filter(|c| c.fit >= best - 0.05 && 0.7 * shortest <= c.samples && c.samples <= 1.15 * shortest)
        .map(|c| c.samples)
        .fold(None, |m: Option<f64>, s| Some(m.map_or(s, |m| m.max(s))));
    Some(unfold(&r, ok.unwrap_or(cands[0].samples)))
}

/// The idle run with the fewest bad runs around it (`typed._fewest_bad`): of those the nearest the cut found, then
/// the longest, the first; None with no idle run.
fn fewest_bad(bad: &[usize], length: &[i64], idle: &[bool], away: &[i64]) -> Option<usize> {
    let min_bad = (0..bad.len()).filter(|&i| idle[i]).map(|i| bad[i]).min()?;
    let mut cand: Vec<usize> = (0..bad.len()).filter(|&i| idle[i] && bad[i] == min_bad).collect();
    let near = cand.iter().map(|&i| away[i]).min()?;
    let longest = cand.iter().map(|&i| length[i]).max()?;
    cand.retain(|&i| away[i] <= near + longest);
    let lmax = cand.iter().map(|&i| length[i]).max()?;
    cand.into_iter().find(|&i| length[i] == lmax)
}

fn median_of(v: &[f64]) -> f64 {
    median(v)
}

/// Where a line's bit time changes (a bootloader switching its baud): the local bit time the shortest run among
/// its neighbours, a switch where the medians of the next and the previous window differ by `change` or more, cut
/// in an idle run (`typed.async_segments`). [(start, end, unit)].
fn segments(start: &[i64], length: &[i64], level: &[u8], idle: u8, n: i64, unit0: Option<f64>) -> Vec<(i64, i64, f64)> {
    const HALF: usize = 10;
    const CHANGE: f64 = 1.5;
    let inner: Vec<f64> = if length.len() > 2 {
        length[1..length.len() - 1].iter().map(|&x| x as f64).collect()
    } else {
        vec![]
    };
    if inner.len() < 4 * HALF {
        return unit0.map(|u| vec![(0, n, u)]).unwrap_or_default();
    }
    let w = 2 * HALF + 1;
    let x: Vec<f64> = inner.iter().map(|&r| if r > 1.0 { r } else { f64::INFINITY }).collect();
    // the minimum of each window of w around (padded with the edge values)
    let pad = |i: isize| -> f64 { x[i.clamp(0, x.len() as isize - 1) as usize] };
    let mut loc: Vec<f64> = (0..x.len())
        .map(|i| {
            (0..w)
                .map(|d| pad(i as isize + d as isize - HALF as isize))
                .fold(f64::INFINITY, f64::min)
        })
        .collect();
    if loc.iter().all(|v| !v.is_finite()) {
        return unit0.map(|u| vec![(0, n, u)]).unwrap_or_default();
    }
    // windows of spikes only carry the neighbour before (or the median of the rest)
    let finite: Vec<f64> = loc.iter().copied().filter(|v| v.is_finite()).collect();
    let mid = median_of(&finite);
    let mut last: Option<f64> = None;
    for v in loc.iter_mut() {
        if v.is_finite() {
            last = Some(*v);
        } else {
            *v = last.unwrap_or(mid);
        }
    }
    let lr: Vec<f64> = loc.iter().map(|v| v.ln()).collect();
    let m = lr.len();
    let med_next: Vec<f64> = (0..m)
        .map(|i| median_of(&(0..w).map(|d| lr[(i + d).min(m - 1)]).collect::<Vec<_>>()))
        .collect();
    let med_prev: Vec<f64> = if m > w {
        (0..m).map(|i| if i < w { lr[0] } else { med_next[i - w] }).collect()
    } else {
        vec![lr[0]; m]
    };
    let jump: Vec<bool> = (0..m)
        .map(|i| (med_next[i] - med_prev[i]).abs() >= CHANGE.ln())
        .collect();
    let mut cuts: Vec<i64> = vec![];
    let mut cand: Vec<usize> = if m > 2 * w {
        (w..m - w).filter(|&i| jump[i]).collect()
    } else {
        vec![]
    };
    let mut ci = 0usize;
    while ci < cand.len() {
        let i = cand[ci];
        let j = i
            + (0..w.min(m - i))
                .max_by(|&a, &b| {
                    let da = (med_next[i + a] - med_prev[i + a]).abs();
                    let db = (med_next[i + b] - med_prev[i + b]).abs();
                    da.partial_cmp(&db).unwrap().then(b.cmp(&a))
                })
                .unwrap_or(0);
        let (lo, hi) = (1.max(j.saturating_sub(HALF)), inner.len().min(j + HALF));
        // (the walk goes on in the idle runs found here, as Python's does: in effect the first switch only)
        cand = (lo..hi).filter(|&k| level[k + 1] == idle).collect();
        let k = cand
            .iter()
            .copied()
            .max_by(|&a, &b| inner[a].partial_cmp(&inner[b]).unwrap().then(b.cmp(&a)))
            .unwrap_or(j);
        cuts.push(start[k + 1] + length[k + 1] / 2);
        let nxt = j + w;
        ci = cand.partition_point(|&c| c < nxt);
    }
    let unit_in = |s0: i64, s1: i64| unit_of(start, length, level, idle, s0, s1);
    let mut bounds: Vec<i64> = std::iter::once(0).chain(cuts).chain(std::iter::once(n)).collect();
    for ci in 1..bounds.len().saturating_sub(1) {
        let (Some(ua), Some(ub)) = (unit_in(bounds[ci - 1], bounds[ci]), unit_in(bounds[ci], bounds[ci + 1])) else {
            continue;
        };
        let idx: Vec<usize> = (0..start.len())
            .filter(|&i| start[i] >= bounds[ci - 1] && start[i] < bounds[ci + 1])
            .collect();
        let r: Vec<f64> = idx.iter().map(|&i| length[i] as f64).collect();
        // (the capture's first and last runs are cut by its ends, of no length of their own: not counted - one at
        // the start, shorter than a bit of the slower side, made the start the best place for a switch)
        let cut = |i: usize| idx[i] == 0 || idx[i] + 1 == start.len();
        let sa: Vec<usize> = (0..r.len())
            .map(|i| (!cut(i) && r[i] < 0.8 * ua && r[i] > 1.0) as usize)
            .collect();
        let sb: Vec<usize> = (0..r.len())
            .map(|i| (!cut(i) && r[i] < 0.8 * ub && r[i] > 1.0) as usize)
            .collect();
        let mut ca = vec![0usize; r.len() + 1];
        for i in 0..r.len() {
            ca[i + 1] = ca[i] + sa[i];
        }
        let mut cb = vec![0usize; r.len() + 1];
        for i in (0..r.len()).rev() {
            cb[i] = cb[i + 1] + sb[i];
        }
        let bad: Vec<usize> = (0..r.len()).map(|i| ca[i] + cb[i]).collect();
        let lens: Vec<i64> = idx.iter().map(|&i| length[i]).collect();
        let idles: Vec<bool> = idx.iter().map(|&i| level[i] == idle).collect();
        let away: Vec<i64> = idx.iter().map(|&i| (start[i] - bounds[ci]).abs()).collect();
        if let Some(j) = fewest_bad(&bad, &lens, &idles, &away) {
            bounds[ci] = start[idx[j]] + length[idx[j]] / 2;
        }
    }
    let count = |a: i64, b: i64| start.iter().filter(|&&s| s >= a && s < b).count();
    let mut merged = vec![bounds[0]];
    for i in 1..bounds.len().saturating_sub(1) {
        let (x, y) = (bounds[i], bounds[i + 1]);
        if count(*merged.last().unwrap(), x) >= 2 * w && count(x, y) >= 2 * w {
            merged.push(x);
        }
    }
    merged.push(*bounds.last().unwrap());
    let mut out: Vec<(i64, i64, f64)> = vec![];
    for b in merged.windows(2) {
        let (s0, s1) = (b[0], b[1]);
        if let Some(u) = unit_in(s0, s1) {
            if let Some(last) = out.last_mut()
                && u.max(last.2) / u.min(last.2) < CHANGE
                && last.1 == s0
            {
                let a0 = last.0;
                *last = (a0, s1, unit_in(a0, s1).unwrap_or(last.2));
            } else {
                out.push((s0, s1, u));
            }
        }
    }
    out
}

/// A character's bits as nearly every UART sends them: the start, eight of data, one stop.
const USUAL_LENGTH: usize = 10;

/// Whether characters read at a length are ones of a shorter length and the idle after each: their bits from the
/// shorter one's stop on are ones in every one (Python's `typed._idles_out`).
fn idles_out(c: &Chars, shorter: usize) -> bool {
    let top = (1i64 << (c.bits - 2)) - (1i64 << (shorter - 2));
    c.values.iter().zip(&c.ok).all(|(v, &ok)| !ok || v & top == top)
}

/// Character lengths by the stop-bit test (`survey.char_length`): [(L, pass rate)] best first, 4 at most.
fn char_length(ch: &Channel, n: i64, idle: u8, unit: f64, s0: i64, s1: i64) -> Vec<(usize, f64)> {
    let e = ch.edges;
    let starts: Vec<f64> = e
        .iter()
        .enumerate()
        .filter(|&(k, &x)| (ch.initial ^ (((k + 1) & 1) as u8)) != idle && x >= s0 && x < s1)
        .map(|(_, &x)| x as f64)
        .collect();
    if starts.len() < 4 {
        return vec![];
    }
    // the level at each start's (k + 0.5) bits, k < 14: the positions rise with the starts, so one walk each
    let grid: Vec<Vec<u8>> = (0..14)
        .map(|k| {
            let lv = crate::kernels::levels_at_sorted(
                ch,
                starts
                    .iter()
                    .map(|&s| ((s + (k as f64 + 0.5) * unit).floor() as i64).min(n - 1)),
            );
            if idle == 0 {
                lv.into_iter().map(|x| 1 - x).collect()
            } else {
                lv
            }
        })
        .collect();
    let mut rates: Vec<(usize, f64)> = (8..14)
        .map(|l| {
            let busy: Vec<f64> = starts.iter().map(|&s| s + (l as f64 - 0.5) * unit).collect();
            let idx = chain(&starts, &busy);
            let ok = idx.iter().filter(|&&i| grid[0][i] == 0 && grid[l - 1][i] == 1).count();
            (
                l,
                if idx.is_empty() {
                    0.0
                } else {
                    ok as f64 / idx.len() as f64
                },
            )
        })
        .collect();
    rates.sort_by(|a, b| {
        let (ra, rb) = ((a.1 * 100.0).round_ties_even(), (b.1 * 100.0).round_ties_even());
        rb.partial_cmp(&ra).unwrap().then(a.0.cmp(&b.0))
    });
    rates.truncate(4);
    rates
}

fn char_starts(lv: &[u8], l: usize, i0: usize) -> Vec<usize> {
    let mut at = Vec::new();
    let mut i = i0;
    while i < lv.len() {
        if lv[i] == 0 && i + l <= lv.len() {
            at.push(i);
            i += l;
        } else {
            i += 1;
        }
    }
    at
}

fn first_start(lv: &[u8], l: usize) -> usize {
    let Some(first) = lv.iter().position(|&x| x == 0) else {
        return 0;
    };
    let mut cands = vec![first];
    for f in 1..lv.len() {
        if lv[f] == 0 && lv[f - 1] == 1 && first < f && f < first + 2 * l {
            cands.push(f);
        }
    }
    if cands.len() == 1 {
        return first;
    }
    // the first idle run of l bits or more after the first 0
    let mut end = lv.len();
    let mut i = first;
    while i < lv.len() {
        if lv[i] == 1 {
            let j = lv[i..].iter().position(|&x| x == 0).map_or(lv.len(), |p| i + p);
            if j - i >= l {
                end = j;
                break;
            }
            i = j;
        } else {
            i += 1;
        }
    }
    let end = end.min(first + START_PREFIX);
    let head = &lv[..end];
    let (mut best, mut best_ok) = (first, -1i64);
    for c in cands {
        let at = char_starts(head, l, c);
        let n_ok = at.iter().filter(|&&a| head[a] == 0 && head[a + l - 1] == 1).count() as i64;
        if n_ok > best_ok {
            best = c;
            best_ok = n_ok;
        }
    }
    best
}

/// Characters from the runs of a block, each run a whole number of bits (`typed.chars`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn chars(
    start: &[i64],
    length: &[i64],
    level: &[u8],
    idle: u8,
    s0: i64,
    s1: i64,
    u: f64,
    l: usize,
) -> Chars {
    let mut lv: Vec<u8> = Vec::new();
    let mut tb: Vec<i64> = Vec::new();
    let mut breaks = Vec::new();
    for i in 0..start.len() {
        if start[i] < s0 || start[i] >= s1 {
            continue;
        }
        let units = rnd(length[i] as f64 / u).clamp(0.0, 32767.0) as usize;
        let mut v = level[i];
        if v != idle && units >= l {
            breaks.push(start[i]);
            v = idle;
        }
        let bit = if idle == 0 { 1 - v } else { v };
        let k = units.min(l + 2);
        lv.extend(std::iter::repeat_n(bit, k));
        tb.extend(std::iter::repeat_n(start[i], k));
    }
    let at = char_starts(&lv, l, first_start(&lv, l));
    let mut out = Chars {
        bits: l,
        values: vec![],
        ok: vec![],
        start: vec![],
        breaks,
    };
    for a in at {
        let fr = &lv[a..a + l];
        out.ok.push(fr[0] == 0 && fr[l - 1] == 1);
        out.values
            .push(fr[1..l - 1].iter().enumerate().map(|(b, &x)| (x as i64) << b).sum());
        out.start.push(tb[a]);
    }
    out
}

/// The bit time fitted over the well-formed characters' edges (`typed.refit_unit`).
fn refit_unit(edges: &[i64], ch: &Chars, u: f64) -> Option<f64> {
    let mut starts: Vec<i64> = ch
        .start
        .iter()
        .zip(&ch.ok)
        .filter(|&(_, &o)| o)
        .map(|(&s, _)| s)
        .collect();
    starts.sort();
    if starts.len() < 2 || edges.is_empty() {
        return None;
    }
    let l = ch.bits as f64;
    let lo = edges.partition_point(|&x| x < starts[0]);
    let e = &edges[lo..];
    let ci: Vec<usize> = e.iter().map(|&x| last_at_or_before(&starts, x) as usize).collect();
    let mut u = u;
    for _ in 0..2 {
        let m = starts.len();
        let (mut n, mut sk, mut sd, mut skd, mut skk) =
            (vec![0.0; m], vec![0.0; m], vec![0.0; m], vec![0.0; m], vec![0.0; m]);
        for (&x, &i) in e.iter().zip(&ci) {
            let d = (x - starts[i]) as f64;
            if d >= (l - 0.5) * u {
                continue;
            }
            let k = rnd(d / u);
            if (d / u - k).abs() >= 0.3 {
                continue;
            }
            n[i] += 1.0;
            sk[i] += k;
            sd[i] += d;
            skd[i] += k * d;
            skk[i] += k * k;
        }
        let (mut num, mut den) = (0.0, 0.0);
        let mut any = false;
        for i in 0..m {
            if n[i] >= 2.0 {
                any = true;
                num += skd[i] - sk[i] * sd[i] / n[i];
                den += skk[i] - sk[i] * sk[i] / n[i];
            }
        }
        if !any || den <= 0.0 {
            return None;
        }
        u = num / den;
    }
    Some(u)
}

/// ("even" | "odd", data bits) where a character's last bit is the parity of the ones before (`staged.uart_parity`).
fn parity(v: &[i64], nbits: usize, given: Option<&str>) -> Option<(&'static str, usize)> {
    if given == Some("none") || nbits < 6 || v.len() < if given.is_some() { 1 } else { UART_PARITY_MIN } {
        return None;
    }
    let d = nbits - 1;
    let last: Vec<i64> = v.iter().map(|&x| (x >> d) & 1).collect();
    let mean = last.iter().sum::<i64>() as f64 / v.len() as f64;
    // (a parity given is that bit whatever its values: only whether it holds is asked)
    if given.is_none() && !(UART_PARITY_BOTH..=1.0 - UART_PARITY_BOTH).contains(&mean) {
        return None;
    }
    let even = v
        .iter()
        .zip(&last)
        .filter(|&(&x, &p)| (0..d).fold(0, |a, b| a ^ ((x >> b) & 1)) == p)
        .count() as f64
        / v.len() as f64;
    if even >= UART_PARITY_HOLDS && given.is_none_or(|g| g == "even") {
        Some(("even", d))
    } else if 1.0 - even >= UART_PARITY_HOLDS && given.is_none_or(|g| g == "odd") {
        Some(("odd", d))
    } else {
        None
    }
}

/// A UART line's settings the hints give (Python's `staged.uart_given`): its baud, idle level, the character's
/// lengths (start, data, parity, one stop), parity, stop bits.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Given {
    pub baud: Option<f64>,
    pub idle: Option<u8>,
    pub lengths: Vec<usize>,
    pub parity: Option<String>,
    pub data_bits: Option<usize>,
    pub stop_bits: Option<f64>,
}

impl Given {
    /// Of a hint's settings (`idle`, `parity`, `data_bits`, `stop_bits`, `baud`).
    pub fn of(p: &Map<String, Value>) -> Given {
        let mut g = Given::default();
        if let Some(i) = p.get("idle").and_then(|v| v.as_i64()).filter(|i| *i == 0 || *i == 1) {
            g.idle = Some(i as u8);
        }
        if let Some(x) = p
            .get("parity")
            .and_then(|v| v.as_str())
            .filter(|x| ["none", "even", "odd"].contains(x))
        {
            g.parity = Some(x.to_string());
        }
        if let Some(d) = p
            .get("data_bits")
            .and_then(|v| v.as_f64())
            .filter(|d| (5.0..=9.0).contains(d) && d.fract() == 0.0)
        {
            let d = d as usize;
            g.data_bits = Some(d);
            g.lengths = match g.parity.as_deref() {
                Some(x) => vec![2 + d + (x != "none") as usize],
                None => vec![2 + d, 3 + d],
            };
        }
        if let Some(s) = p
            .get("stop_bits")
            .and_then(|v| v.as_f64())
            .filter(|s| (1.0..=2.0).contains(s))
        {
            g.stop_bits = Some(s);
        }
        if let Some(b) = p.get("baud").and_then(|v| v.as_f64()).filter(|b| *b > 0.0) {
            g.baud = Some(b);
        }
        g
    }
}

/// A line of bits each two periods of a clock or more (`UART_OVERSAMPLED`), both clean (no two changes within a
/// quarter of a bit, of a period): no data of that clock, whose data changes as often as once a period (Python's
/// `staged.uart_oversampled`).
fn oversampled(line: &[i64], u: f64, clock: &[i64], period: f64) -> bool {
    let clean = |e: &[i64], w: f64| e.windows(2).all(|x| (x[1] - x[0]) as f64 >= w);
    period > 0.0 && u >= UART_OVERSAMPLED * period && clean(line, u / 4.0) && clean(clock, period / 4.0)
}

/// A hint's stop bits (more than one, Python's `typed.stop_held`): a character the next one starts within its stop
/// bits (less half a bit) is not framed so.
fn stop_held(c: &mut Chars, u: f64, stop_bits: f64) {
    for k in 0..c.start.len().saturating_sub(1) {
        let gap = (c.start[k + 1] - c.start[k]) as f64;
        if gap < (c.bits as f64 - 1.0 + stop_bits - 0.5) * u {
            c.ok[k] = false;
        }
    }
}

fn counts(values: &[i64]) -> Vec<usize> {
    let mut c = std::collections::HashMap::new();
    for &v in values {
        *c.entry(v).or_insert(0usize) += 1;
    }
    let mut c: Vec<usize> = c.into_values().collect();
    c.sort_unstable_by(|a, b| b.cmp(a));
    c
}

/// 1 when no value is over half of them, down to 0.05 when one is all (`scoring.degenerate`).
fn degenerate(values: &[i64]) -> f64 {
    if values.len() < 4 {
        return 1.0;
    }
    let top = counts(values)[0] as f64 / values.len() as f64;
    if top <= 0.5 {
        1.0
    } else {
        (1.0 - (top - 0.5) / 0.5).max(0.05)
    }
}

/// The information of a character, in bits, by how often each value comes (`scoring.value_bits`).
fn value_bits(values: &[i64]) -> f64 {
    let n = values.len() as f64;
    counts(values)
        .into_iter()
        .map(|c| c as f64 / n)
        .map(|p| -p * p.log2())
        .sum()
}

pub const TEXT_CHARS: usize = 16; // characters that are lines of text: so many ...
pub const TEXT_LINES: usize = 2; // ... line feeds among them ...
pub const TEXT_VALUES: usize = 4; // ... and values

/// 1 when the two commonest values are TWO_VALUES of them or less (`scoring.two_values`).
fn two_values(values: &[i64]) -> f64 {
    if values.len() < 4 {
        return 1.0;
    }
    let c = counts(values);
    let top = c.iter().take(2).sum::<usize>() as f64 / values.len() as f64;
    if top <= TWO_VALUES {
        1.0
    } else {
        (1.0 - (top - TWO_VALUES) / (1.0 - TWO_VALUES)).max(0.05)
    }
}

/// Characters that are lines of text: two lines and more, each to its line feed, of nothing but letters, digits and
/// signs - whatever a meter's zeros are repeated in them (`scoring.lines_of_text`).
fn lines_of_text(values: &[i64]) -> bool {
    values.len() >= TEXT_CHARS
        && values.iter().filter(|&&v| v == 0x0A).count() >= TEXT_LINES
        && values.iter().all(|&v| matches!(v, 0x20..=0x7E | 0x09 | 0x0A | 0x0D))
        && counts(values).len() >= TEXT_VALUES
}

/// 1, or down to 0.3 as over 0.9 up to all of the characters (six and more, of three values and more) are one pulse
/// each: the start bit and zeros, then ones to the end. Nine bytes of the 256 are so; a line whose every character is
/// has pulses of several lengths, a chip select's captured alone (`scoring.one_pulse`).
fn one_pulse(values: &[i64], bits: usize) -> f64 {
    if values.len() < 6 || counts(values).len() < 3 {
        return 1.0;
    }
    let one = values.iter().filter(|&&v| {
        let low = !v & ((1 << bits) - 1);
        low & (low + 1) == 0
    });
    let share = one.count() as f64 / values.len() as f64;
    1.0 - 0.7 * ((share - 0.9) / 0.1).clamp(0.0, 1.0)
}

/// Of the changes inside the well-formed characters, the share on the bit grid (`staged._on_grid`).
fn on_grid(edges: &[i64], blocks: &[(i64, i64, f64, Chars)]) -> Option<f64> {
    let (mut num, mut den) = (0usize, 0usize);
    for (s0, s1, u, ch) in blocks {
        let mut e: Vec<i64> = edges.iter().copied().filter(|&x| x >= *s0 && x < *s1).collect();
        let kp = if *u >= 3.5 { 2i64.max((*u / 3.0) as i64) } else { 0 };
        if kp > 0 && e.len() > 2 {
            e = shortest_first(&e, kp);
        }
        let e = gated(&e, u / 4.0);
        let mut st: Vec<i64> = ch
            .start
            .iter()
            .zip(&ch.ok)
            .filter(|&(_, &o)| o)
            .map(|(&s, _)| s)
            .collect();
        st.sort();
        if st.is_empty() || e.is_empty() {
            continue;
        }
        for &x in &e {
            let i = last_at_or_before(&st, x);
            if i < 0 {
                continue;
            }
            let d = (x - st[i as usize]) as f64 / u;
            if d < ch.bits as f64 - 0.5 {
                den += 1;
                if (d - rnd(d)).abs() < 0.25 {
                    num += 1;
                }
            }
        }
    }
    if den > 0 { Some(num as f64 / den as f64) } else { None }
}

fn q(n: f64) -> f64 {
    1.0 - (-n / 8.0).exp()
}

/// The rates only UARTs are set to (the round ones, 500 k and 1 M, are other buses' too).
pub const UART_OWN_RATES: [f64; 11] = [
    1200.0, 2400.0, 4800.0, 9600.0, 19200.0, 38400.0, 57600.0, 115200.0, 230400.0, 460800.0, 921600.0,
];
pub const UART_OWN_RATE: f64 = 0.01; // a line's rate this near one of them, by chance once in 30: ...
pub const UART_OWN_MOST: f64 = 0.8; // ... its characters say twice as much, up to this: a few words are likely, no more

/// How much `n` characters say, 0 to 1. A word or two at a rate only UARTs are set to, 8N1 and every change of the line
/// in it (`whole`), say more than their number (Python's `staged.uart_quantity`).
fn quantity(n: usize, baud: f64, whole: bool) -> f64 {
    let own = whole && UART_OWN_RATES.iter().any(|b| (baud / b - 1.0).abs() < UART_OWN_RATE);
    if own {
        q(n as f64).max(q(2.0 * n as f64).min(UART_OWN_MOST))
    } else {
        q(n as f64)
    }
}

/// A line read as a UART under an idle level: the claim's parts, or None where nothing frames.
struct Reading {
    score: f64,
    params: Map<String, Value>,
    evidence: Map<String, Value>,
    framing: f64,
    // what the layers are written from, for the reading claimed only
    unit: f64,
    spans: Vec<(i64, i64, f64)>,
    chars: Chars,
    bytes: Vec<i64>,
    starts: Vec<i64>,
}

/// A UART of 9 data bits: each character's ninth bit ("0" / "1", in order) beside `hex`'s low eight (in multidrop
/// use the address flag; Python's `export._ninth_bits`). 9 data bits where the parity check says so, or characters of
/// 11 bits without parity whose ninth bit varies (one always 1 is an 8N2's second stop bit); None otherwise.
fn ninth_bits(r: &Reading) -> Option<String> {
    if r.bytes.is_empty() {
        return None;
    }
    let nine = match r.params.get("data_bits").and_then(|d| d.as_i64()) {
        Some(d) => d == 9,
        None => {
            r.params.get("L").and_then(|l| l.as_i64()) == Some(11)
                && r.bytes.iter().any(|&v| (v >> 8) & 1 == 1)
                && r.bytes.iter().any(|&v| (v >> 8) & 1 == 0)
        }
    };
    nine.then(|| {
        r.bytes
            .iter()
            .map(|&v| if (v >> 8) & 1 == 1 { '1' } else { '0' })
            .collect()
    })
}

/// The speeds of a line that changes its own, in the order they come, each once; None where it has one.
fn rates(blocks: &[(i64, i64, f64, Chars)], rate: f64) -> Option<Vec<f64>> {
    let mut out: Vec<f64> = vec![];
    let read = |c: &Chars| c.ok.iter().filter(|&&o| o).count() >= RATE_CHARS;
    for b in blocks.iter().filter(|b| read(&b.3)).map(|b| rate / b.2) {
        if out.iter().all(|x| (b / x - 1.0).abs() >= EQUIVALENT_BAUD) {
            out.push(b);
        }
    }
    (out.len() > 1).then_some(out)
}

/// The layers of a UART reading as JSON (blocks, chars, breaks, bytes), written straight to text.
fn layers(r: &Reading) -> Box<serde_json::value::RawValue> {
    use std::fmt::Write;
    let c = &r.chars;
    let mut s = String::with_capacity(64 + c.start.len() * 40 + r.bytes.len() * 12);
    let blocks: Vec<Value> = r
        .spans
        .iter()
        .map(|&(a, b, u)| json!({"s": a, "e": b, "unit_samples": u}))
        .collect();
    let _ = write!(s, r#"{{"blocks":{},"chars":["#, Value::Array(blocks));
    // the characters' data bits and which parity follows them, where one does
    let parity = (r.params.get("data_bits").and_then(|d| d.as_u64())).zip(
        r.params
            .get("parity")
            .and_then(|p| p.as_str())
            .map(|p| i64::from(p == "odd")),
    );
    for (i, ((&st, &x), &o)) in c.start.iter().zip(&c.values).zip(&c.ok).enumerate() {
        let (value, holds) = match parity {
            Some((d, odd)) => {
                let data = x & ((1 << d) - 1);
                (data, (i64::from(data.count_ones()) ^ (x >> d)) & 1 == odd)
            }
            None => (x, true),
        };
        let _ = write!(
            s,
            r#"{}{{"s":{st},"value":{value},"ok":{o}{}}}"#,
            if i > 0 { "," } else { "" },
            if holds || !o { "" } else { r#","parity_ok":false"# }
        );
    }
    s.push_str(r#"],"breaks":["#);
    for (i, b) in c.breaks.iter().enumerate() {
        let _ = write!(s, "{}{b}", if i > 0 { "," } else { "" });
    }
    s.push_str(r#"],"bytes":{"s":["#);
    for (i, st) in r.starts.iter().enumerate() {
        let _ = write!(s, "{}{st}", if i > 0 { "," } else { "" });
    }
    s.push_str(r#"],"hex":""#);
    for &x in &r.bytes {
        let _ = write!(s, "{:02x}", x & 0xFF);
    }
    s.push('"');
    if let Some(ninth) = ninth_bits(r) {
        let _ = write!(s, r#","bit8":"{ninth}""#);
    }
    s.push_str("}}");
    crate::claim::raw(s)
}

#[allow(clippy::too_many_arguments)]
fn read(
    view: &View,
    ch: &Channel,
    f: &Features,
    idle: u8,
    k: i64,
    clock_like: f64,
    syncs: &[(f64, f64, &[i64])],
    tight: f64,
    hint: &Given,
) -> Option<Reading> {
    let given = hint.baud.map(|b| view.rate / b);
    let n = view.n_samples;
    let (start, length, level) = runs(ch, n);
    let inner = length.len().saturating_sub(2);
    // the line's blocks, each at its own bit time (a bit time given, a hint's baud, replaces the estimate). The bit
    // time is the line's, whichever level a reading takes for idle: measured on the runs away from the line's own
    // idle level (as Python's `typed.async_segments`), the other idle's reading read at it too
    let spans: Vec<(i64, i64, f64)> = if let Some(u) = given {
        vec![(0, n, u)]
    } else if inner < 40 {
        // (of the line as this view has it: what the view took out - bounces, a stub - may be what the estimate is of;
        // and no bit is shorter than what was taken out)
        let own = (k > 0 && ch.edges.len() != f.n_edges).then(|| features(ch, n));
        let units = &own.as_ref().unwrap_or(f).units;
        let unit = units.iter().find(|u| u.samples >= k as f64).or(units.first())?;
        vec![(0, n, unit.samples)]
    } else {
        let runs = crate::uartrates::Runs {
            start: &start,
            length: &length,
            level: &level,
            idle: f.idle,
        };
        let spans = segments(&start, &length, &level, f.idle, n, f.units.first().map(|x| x.samples));
        crate::uartrates::joined(&runs, spans)
    };
    let mut blocks: Vec<(i64, i64, f64, Chars)> = vec![];
    for (s0, s1, u0) in spans {
        if u0 < ASYNC_MIN_UNIT {
            continue;
        }
        let mut cands = char_length(ch, n, idle, u0, s0, s1);
        if cands.is_empty() {
            continue;
        }
        if !hint.lengths.is_empty() {
            // a character's length the hints give (its data bits and parity): read at it only
            let kept: Vec<(usize, f64)> = cands.iter().copied().filter(|c| hint.lengths.contains(&c.0)).collect();
            cands = if kept.is_empty() {
                vec![(*hint.lengths.iter().min().unwrap(), 0.0)]
            } else {
                kept
            };
        }
        let best = cands[0].1;
        let tied = |l: usize| cands.iter().any(|c| c.0 == l && c.1 >= best - 0.02);
        let Some(mut l) = cands.iter().map(|c| c.0).filter(|&l| tied(l)).min() else {
            continue;
        };
        let mut u = u0;
        let mut chs = chars(&start, &length, &level, idle, s0, s1, u, l);
        // (the usual ten bits where a shorter length ties with them: a few characters fit it by chance, "AT\r\n" read
        // as five of six bits - unless the ten are the shorter character and its idle after it)
        if l < USUAL_LENGTH && tied(USUAL_LENGTH) {
            let usual = chars(&start, &length, &level, idle, s0, s1, u, USUAL_LENGTH);
            if !idles_out(&usual, l) {
                (l, chs) = (USUAL_LENGTH, usual);
            }
        }
        if let Some(u2) = refit_unit(ch.edges, &chs, u)
            && (u2 / u - 1.0).abs() > REFIT_MIN
        {
            let ch2 = chars(&start, &length, &level, idle, s0, s1, u2, l);
            if ch2.ok.iter().filter(|&&o| o).count() >= chs.ok.iter().filter(|&&o| o).count() {
                u = u2;
                chs = ch2;
            }
        }
        if let Some(sb) = hint.stop_bits.filter(|&x| x > 1.0) {
            stop_held(&mut chs, u, sb);
        }
        // (a rate given is the whole line's)
        if given.is_some() {
            blocks.push((s0, s1, u, chs));
            continue;
        }
        let runs = crate::uartrates::Runs {
            start: &start,
            length: &length,
            level: &level,
            idle,
        };
        blocks.extend(crate::uartrates::settle(&runs, (s0, s1, u, chs)));
    }
    if blocks.is_empty() {
        return None;
    }
    // the main block: the one of the most characters; the characters of all, in order
    let main = blocks.iter().max_by_key(|b| b.3.ok.len()).map(|b| b.2)?;
    let u = main;
    let l = blocks[0].3.bits;
    let mut chs = Chars {
        bits: l,
        values: vec![],
        ok: vec![],
        start: vec![],
        breaks: vec![],
    };
    for b in &blocks {
        chs.values.extend(&b.3.values);
        chs.ok.extend(&b.3.ok);
        chs.start.extend(&b.3.start);
        chs.breaks.extend(&b.3.breaks);
    }
    let total = chs.ok.len();
    if total < 2 {
        return None;
    }
    let ok_n = chs.ok.iter().filter(|&&o| o).count();
    let mut v: Vec<i64> = chs
        .values
        .iter()
        .zip(&chs.ok)
        .filter(|&(_, &o)| o)
        .map(|(&x, _)| x)
        .collect();
    let starts: Vec<i64> = chs
        .start
        .iter()
        .zip(&chs.ok)
        .filter(|&(_, &o)| o)
        .map(|(&s, _)| s)
        .collect();
    let par = parity(&v, l - 2, hint.parity.as_deref());
    if let Some((_, d)) = par {
        v.iter_mut().for_each(|x| *x &= (1 << d) - 1);
    }
    let framing = ok_n as f64 / total as f64;
    // edges explained: inside a well-formed character
    let mut wins: Vec<(i64, i64)> = blocks
        .iter()
        .flat_map(|(_, _, ub, c)| {
            c.start
                .iter()
                .zip(&c.ok)
                .filter(|&(_, &o)| o)
                .map(move |(&s, _)| (s, s + (c.bits as f64 * ub) as i64))
        })
        .collect();
    wins.sort();
    let ws: Vec<i64> = wins.iter().map(|w| w.0).collect();
    let inside = ch
        .edges
        .iter()
        .filter(|&&x| {
            let k = last_at_or_before(&ws, x);
            k >= 0 && x < wins[k as usize].1
        })
        .count();
    let coverage = inside as f64 / ch.edges.len().max(1) as f64;
    let resolvable = (u - 2.0).clamp(0.0, 1.0);
    let grid = on_grid(ch.edges, &blocks);
    let gridded = grid.map_or(1.0, |g| ((g - GRID_LOW) / GRID_SPAN).clamp(0.0, 1.0));
    let v8: Vec<i64> = v.iter().map(|&x| x & 0xFF).collect();
    let (dg, tv) = if framing == 1.0 && lines_of_text(&v8) {
        (1.0, 1.0)
    } else {
        (degenerate(&v8), two_values(&v8))
    };
    let nb = v
        .iter()
        .max()
        .map_or(1, |&m| (64 - (m as u64).leading_zeros()).max(1) as usize);
    let fixed = if v.is_empty() {
        0.0
    } else {
        (0..nb)
            .filter(|&b| {
                let m = v.iter().map(|&x| (x >> b) & 1).sum::<i64>() as f64 / v.len() as f64;
                m.max(1.0 - m) >= 0.95
            })
            .count() as f64
            / nb as f64
    };
    // (or its changes come at one pace, highs or lows of two widths: a radio remote's code. Python's)
    let paced = l.is_multiple_of(3) && fixed >= UART_FIXED_BITS
        || [0, 1].iter().any(|&a| crate::pwmcode::coded(ch, a, 0.8 * l as f64 * u));
    let framed_raw = blocks
        .iter()
        .map(|b| framed_by_breaks(&b.3, view.rate / b.2))
        .fold(0.0, f64::max);
    let framed = ((framed_raw - UART_FRAMED) / (1.0 - UART_FRAMED)).max(0.0);
    // (a short text sent again and again has its rises at a few distances only, clock-like by that: where every
    // character frames, every change is on the grid and the characters tell more than a clock's can - one or two
    // values, a bit each at most - they are the evidence, and the likeness counts for nothing. Python's)
    let told = ((framing - 0.9) / 0.1).clamp(0.0, 1.0)
        * grid.map_or(0.0, |g| ((g - GRID_TOLD) / (1.0 - GRID_TOLD)).clamp(0.0, 1.0))
        * (value_bits(&v8) - 1.0).clamp(0.0, 1.0);
    let clock_off = 0.5 * (1.0 - told) * ((clock_like - UART_CLOCK_LIKE) / (0.7 - UART_CLOCK_LIKE)).clamp(0.0, 1.0);
    // (keeping to a clock counts against the line but where its bit is two of the clock's periods or more, both
    // clean: the data of a clock changes as often as once a period; a line of bits of several periods each - a UART
    // beside an unrelated clock that divides its bit time, every change of the line on the clock's edges - is read by
    // its characters, the clocked readings of it its rivals. Python's)
    let sync = syncs
        .iter()
        .filter(|&&(_, period, clk)| !oversampled(ch.edges, u, clk, period))
        .map(|x| x.0)
        .fold(0.0, f64::max);
    let sync_off = ((sync - UART_SYNC) / 0.3).clamp(0.0, 1.0);
    let tight_off = ((tight - 0.5) / 0.3).clamp(0.0, 1.0);
    // a line whose runs are of one length for each level, in bits, is a clock divided (a counter's bit, a pulse
    // train), framed as the same characters again and again whatever noise does to them: no UART (the line as the
    // reading sees it, as Python's: kernels::divided, rust plan notes §80); with the line as captured (merged only, as
    // kernels::divided takes it) where the reading's view took pulses out: a view of pulses out to the bit moves a
    // crosstalked divided line's edges as well (rust plan notes §81, divclk-103 + xtalk:0.3:01)
    let raw = view
        .channel(ch.name)
        .map(|c| c.edges)
        .filter(|e| e.len() != ch.edges.len());
    let divided = crate::kernels::divided(ch.edges, u, raw);
    let whole = framing == 1.0 && coverage == 1.0 && grid == Some(1.0) && l == 10;
    let [away, rest] = [1 - idle, idle].map(|x| crate::pulsecode::pulses(ch, x).1);
    // (a line of 55 and AA alone is such a code too: at a rate UARTs run at, theirs)
    let odd = |b: &f64| (view.rate / u / b - 1.0).abs() >= UART_OWN_RATE;
    let odd = UART_OWN_RATES.iter().all(odd);
    // (an SPI's MOSI by itself: its first bit always 1 taken for the start bit, seven more, its rest the stop; one a
    // transfer, where a UART's characters mostly follow one another. Python's)
    let after: Vec<f64> = starts.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
    let apart = !after.is_empty() && median(&after) > 2.0 * l as f64 * u;
    let strange = odd && idle == 0 && l <= UART_SHORT && apart;
    let coded = if odd {
        crate::kernels::coded(&away, &rest, u)
    } else {
        1.0
    };
    let score = framing
        * coverage
        * quantity(ok_n, view.rate / u, whole)
        * dg
        * tv
        * (1.0 - clock_off)
        * (1.0 - sync_off)
        * (1.0 - tight_off)
        * resolvable
        * gridded
        * (1.0 - framed)
        * if paced { UART_PACED } else { 1.0 }
        * divided
        * crate::kernels::tones(ch.edges)
        * crate::kernels::pulse_train(&away, u, ok_n)
        * coded
        * if strange { UART_STRANGE } else { 1.0 }
        * one_pulse(&v, par.as_ref().map_or(l - 2, |p| p.1));
    let baud = view.rate / u;
    // an HDMI CEC line reads as characters too (each of its bits a 6-bit character of about 2000 baud): where CEC's
    // messages hold the line's low pulses, those are no UART's (Python's cec.covered)
    let mut cec_cov = 0.0;
    let mut score = score;
    if idle == 1 && 1500.0 < baud && baud < 3000.0 {
        cec_cov = crate::cec::covered(ch, n, view.rate);
        score *= 1.0 - ((cec_cov - UART_CEC) / (1.0 - UART_CEC)).clamp(0.0, 1.0);
    }
    let mut params = Map::new();
    params.insert("baud".into(), json!(baud));
    params.insert("idle".into(), json!(idle));
    params.insert("L".into(), json!(l));
    params.insert("blocks".into(), json!(blocks.len()));
    if let Some(all) = rates(&blocks, view.rate) {
        params.insert("bauds".into(), json!(all));
    }
    if let Some((p, d)) = par {
        params.insert("parity".into(), json!(p));
        params.insert("data_bits".into(), json!(d));
    }
    params.insert("deglitch".into(), json!(k));
    let mut evidence = Map::new();
    for (k, x) in [
        ("framing_rate", framing),
        ("coverage", coverage),
        ("clock_like", clock_like),
        ("samples_per_bit", u),
        ("two_values", tv),
        ("fixed_bits", fixed),
        ("told", told),
        ("framed_by_breaks", framed_raw),
        ("sync_with_clock", sync),
        ("tight_windows", tight),
        ("cec", cec_cov),
    ] {
        evidence.insert(k.into(), json!(x));
    }
    evidence.insert("chars".into(), json!(ok_n));
    if divided < 1.0 {
        evidence.insert("divided".into(), json!(divided));
    }
    // (the characters cut at their start bits, and those whose stop bit held: the reading's framing as
    // `wireskein_analysis::read_fit` tells it, Python's `frames` and `frames_fit`)
    evidence.insert("frames".into(), json!(total));
    evidence.insert("frames_fit".into(), json!(ok_n));
    evidence.insert("on_grid".into(), grid.map_or(Value::Null, |g| json!(g)));
    let spans: Vec<(i64, i64, f64)> = blocks.iter().map(|b| (b.0, b.1, b.2)).collect();
    Some(Reading {
        score,
        params,
        evidence,
        framing,
        unit: u,
        spans,
        chars: chs,
        bytes: v,
        starts,
    })
}

/// How well the line reads as the data of another line's windows (its runs away from its first level), its changes
/// round each of them as an I2C bus's START and STOP round SCL's low while the clock is too slow to read: between two
/// windows the line changes twice, once nearer the first's end (a STOP) and once nearer the second's start (a START),
/// and once before the first window and once after the last; inside the windows, as it will. A UART a driver enable
/// gates is the other way round (idle between the windows: its characters inside them), one beside an unrelated line
/// changes as it will between them. The windows with their START and STOP over the windows, times the conditions'
/// quantity (two a window).
fn enclosing(line: &Channel, other: &Channel) -> f64 {
    let (e, o) = (line.edges, other.edges);
    if e.is_empty() || o.len() < 2 {
        return 0.0;
    }
    // (the windows: from an odd change to the next, away from the line's first level)
    let ws: Vec<(i64, i64)> = o.as_chunks::<2>().0.iter().map(|w| (w[0], w[1])).collect();
    let between = |a: i64, b: i64| -> &[i64] { &e[e.partition_point(|&x| x <= a)..e.partition_point(|&x| x < b)] };
    let m = ws.len();
    // (each window's START before it and STOP after it)
    let (mut start, mut stop) = (vec![false; m], vec![false; m]);
    let head = between(i64::MIN, ws[0].0);
    start[0] = head.len() == 1;
    let tail = between(ws[m - 1].1, i64::MAX);
    stop[m - 1] = tail.len() == 1;
    for k in 0..m - 1 {
        let (b, a) = (ws[k].1, ws[k + 1].0);
        if let [s, t] = between(b, a) {
            stop[k] = s - b < a - s;
            start[k + 1] = a - t < t - b;
        }
    }
    let round = (0..m).filter(|&k| start[k] && stop[k]).count();
    round as f64 / m as f64 * q(2.0 * round as f64)
}

/// The line rests at `level` between characters now and then (`staged._rests_at`).
fn rests_at(ch: &Channel, n: i64, level: u8, u: f64) -> bool {
    let (_, length, lv) = runs(ch, n);
    if length.len() < 3 {
        return false;
    }
    (1..length.len() - 1)
        .filter(|&i| lv[i] == level && length[i] as f64 >= UART_REST_BITS * u)
        .count()
        >= UART_RESTS
}

/// The characters look like a line's read upside down: text sent without a pause frames at the wrong idle level too
/// (each one's stop bit taken for a start, its top bit, always 0, for a stop), and then the start bit is among the data,
/// the first bit set of every character (`start_in_data`). So read where the line is at that level longer than the one it
/// rests at - its sender gone at the end of the capture, before it came up: the line rests at the other level too, once
/// at least, the capture's ends counted - and where it rests at neither, a capture begun and ended inside a stream
/// (`staged._upside_down`).
fn upside_down(ch: &Channel, n: i64, idle: u8, u: f64, values: &[i64]) -> bool {
    if !start_in_data(values) {
        return false;
    }
    let (_, length, lv) = runs(ch, n);
    let long = |i: &usize| length[*i] as f64 >= UART_REST_BITS * u;
    (0..length.len()).filter(long).any(|i| lv[i] != idle) || !(0..length.len()).any(|i| long(&i))
}

/// The characters' first bit set is the same one in nearly all: a start bit read as data, the first of all or after as
/// many zeros as the line rests bits between two characters (`staged._start_in_data`).
fn start_in_data(values: &[i64]) -> bool {
    if values.len() < UART_START_READ {
        return false;
    }
    if values.iter().collect::<std::collections::BTreeSet<_>>().len() < 3 {
        return false;
    }
    let mut first: std::collections::BTreeMap<i64, usize> = Default::default();
    for v in values {
        *first.entry(v & v.wrapping_neg()).or_default() += 1;
    }
    first.into_values().max().unwrap_or(0) as f64 >= 0.95 * values.len() as f64
}

/// The line rests at neither level (the capture's ends counted): begun and ended inside a stream, its idle level is not
/// told by its time at each (`staged._rests_nowhere`).
fn rests_nowhere(ch: &Channel, n: i64, u: f64) -> bool {
    !runs(ch, n).1.iter().any(|&l| l as f64 >= UART_REST_BITS * u)
}

/// Of a line's readings under one idle level and the other, whether the first is out: only it holds the start bit as
/// data and the other's characters frame as well - the line told by what it carries, where it rests at neither level long
/// enough to tell (`staged._drop_upside_down`).
fn dropped(r: &Reading, other: &Reading) -> bool {
    other.chars.values.len() >= UART_START_READ
        && other.framing >= r.framing - 0.02
        && start_in_data(&r.chars.values)
        && !start_in_data(&other.chars.values)
}

pub const LIN_MIN_BAUD: f64 = 900.0;
pub const LIN_MAX_BAUD: f64 = 21000.0;
const LIN_USUAL: [f64; 6] = [2400.0, 4800.0, 9600.0, 10417.0, 19200.0, 20000.0];
const LIN_USUAL_NEAR: f64 = 0.03;
/// A break of LIN's is 13 bits at least as the master sends it, 11 as a slave has to take it (a margin off).
const LIN_BREAK_BITS: f64 = 10.6;

/// Whether a rate is one of LIN's usual ones.
fn lin_usual(baud: f64) -> bool {
    LIN_USUAL.iter().any(|r| (baud / r - 1.0).abs() <= LIN_USUAL_NEAR)
}

pub const EVIDENCE_BITS: f64 = 8.0;
pub const DMX_BREAK_S: f64 = 88e-6;
pub const DMX_MIN_BITS: f64 = 3.0;
pub const DMX_SLOT_ACTIVE: f64 = 9.0;
pub const DMX_CHAR_BITS: usize = 10;
pub const DMX_SHORT_RUNS: f64 = 0.1;
pub const DMX_SQUARE: f64 = 0.9;
pub const DMX_MIN_SLOTS: f64 = 8.0;
pub const DMX_SLOTS: f64 = 512.0; // a packet's, at most
pub const DMX_RATE_BITS: f64 = 5.0;
pub const DMX_GRID_CHANCE: f64 = 0.5;
pub const DMX_GRID_SPAN: f64 = 0.4;

fn q4(n: f64) -> f64 {
    1.0 - (-n / 4.0).exp()
}

/// The next byte of a LIN frame, or slot of a DMX packet, begins within this many bits of the one before (its own ten,
/// the space between them): one the recording ends before is open, not wrong.
const NEXT_CHAR_BITS: f64 = 20.0;

/// The bit time (in samples) that LIN's sync byte gives, the first after a break: a low run of 11 bits or more, the
/// delimiter, then the byte 0x55's start bit and eight data bits, nine runs of a bit each.
fn lin_sync_unit(ch: &Channel, n: i64) -> Option<f64> {
    let (_, length, level) = runs(ch, n);
    // (the break, the delimiter, the nine; the run after them, the stop bit's, is at least one)
    (0..length.len().saturating_sub(11)).find_map(|i| {
        let nine = &length[i + 2..i + 11];
        let u = nine.iter().sum::<i64>() as f64 / 9.0;
        (level[i] == 0
            && u >= 3.0
            && length[i] as f64 >= LIN_BREAK_BITS * u
            && length[i + 1] as f64 >= 0.5 * u
            && length[i + 11] as f64 >= 0.7 * u
            && nine.iter().all(|&l| (l as f64 - u).abs() <= 0.25 * u + 1.0))
        .then_some(u)
    })
}

/// LIN on a UART reading's characters (`staged.LinPlugin`): break, sync 0x55, the PID's parity, the checksum; scored by the bits of evidence they hold, frames of 0x55 alone (a clock's bursts) none.
fn lin_of(view: &View, line: &str, chs: &Chars, u: f64, idle: u8, k: i64) -> Option<crate::Candidate> {
    if chs.breaks.is_empty() {
        return None;
    }
    let baud = view.rate / u;
    if !(LIN_MIN_BAUD..=LIN_MAX_BAUD).contains(&baud) {
        return None;
    }
    let mut b = chs.breaks.clone();
    b.push(i64::MAX);
    let (mut frames, mut count, mut alt) = (vec![], LinCount::default(), 0usize);
    let mut silent = std::collections::BTreeSet::new();
    for w in b.windows(2) {
        let lo = chs.start.partition_point(|&s| s <= w[0]);
        let hi = chs.start.partition_point(|&s| s < w[1]);
        let v: Vec<i64> = chs.values[lo.min(hi)..hi].iter().map(|&x| x & 0xFF).collect();
        let Some(f) = lin_frame(&v) else { continue };
        count.add(&f);
        let e = chs.start[hi - 1] + (10.0 * u + 0.5) as i64;
        let id = v[1] & 0x3F;
        // the recording ended before the frame's next byte could be told missing: what follows is not known
        let open = w[1] == i64::MAX && ((view.n_samples - e) as f64) < NEXT_CHAR_BITS * u;
        if f.silent {
            silent.insert(id);
            let mut one = json!({"s": w[0], "e": e, "id": id, "data": ""});
            if open {
                one["complete"] = json!(false);
            } else {
                one["ok"] = json!(true);
                one["answered"] = json!(false);
            }
            frames.push(one);
            continue;
        }
        alt += v.iter().all(|&x| x == 0x55) as usize;
        let hex = |v: &[i64]| v.iter().map(|x| format!("{x:02x}")).collect::<String>();
        let ok = f.sync && f.parity && f.checksum;
        // (its bytes are data as far as read, the checksum not seen)
        if open && f.sync && f.parity && !ok {
            frames.push(json!({"s": w[0], "e": e, "id": id, "data": hex(&v[2..]), "complete": false}));
            continue;
        }
        let hex = hex(&v[2..v.len() - 1]);
        let mut one = json!({"s": w[0], "e": e, "id": id, "data": hex, "ok": ok});
        // (the diagnostic frames' is classic in every LIN)
        if ok && f.classic && id < 0x3C {
            one["checksum"] = json!("classic");
        }
        frames.push(one);
    }
    let n = frames.len();
    // (one frame alone at a rate LIN has: a remote control's code of zeros is a 0x55 of 1700 baud, its bytes each with
    // its complement a checksum now and then)
    if !count.enough() || (n == 1 && !lin_usual(baud)) {
        return None;
    }
    // (a Manchester code's lead-in after a long low: its 0x55s go on through the identifier, and no checksum holds)
    if count.checksum == 0 && count.silent == 0 && frames.iter().all(|f| f["id"] == 0x15) {
        return None;
    }
    let passed = count.passed();
    // (headers of one identifier over and over are one: any line that repeats itself gives the same again)
    let info = (8 * count.sync + 2 * count.parity + 8 * count.checksum + 10 * silent.len()) as f64;
    let score = passed * (1.0 - 0.5f64.powf(info / EVIDENCE_BITS)) * (1.0 - alt as f64 / n as f64);
    let mut params = Map::new();
    params.insert("baud".into(), json!(baud));
    params.insert("idle".into(), json!(idle));
    params.insert("deglitch".into(), json!(k));
    let mut evidence = Map::new();
    for (key, x) in [
        ("frames", count.frames),
        ("sync", count.sync),
        ("pid_parity", count.parity),
        ("checksum", count.checksum),
        ("alternating", alt),
        ("silent", count.silent),
    ] {
        evidence.insert(key.into(), json!(x));
    }
    Some(crate::Candidate {
        protocol: "lin".into(),
        roles: [("data".to_string(), line.to_string())].into(),
        score,
        alt: None,
        params,
        evidence,
        layers: crate::claim::raw(serde_json::to_string(&json!({ "frames": frames })).unwrap()),
    })
}

/// Runs (in bits) of a square wave (`staged._square`).
fn square(hi: &[f64], lo: &[f64]) -> bool {
    let hi: Vec<f64> = hi.iter().copied().filter(|&x| x >= 0.5).collect();
    let lo: Vec<f64> = lo.iter().copied().filter(|&x| x >= 0.5).collect();
    if hi.len() < 8 || lo.len() < 8 {
        return false;
    }
    let (mh, ml) = (median(&hi), median(&lo));
    let share = |v: &[f64], m: f64| v.iter().filter(|&&x| (x - m).abs() < 0.5).count() as f64 / v.len() as f64;
    (mh - ml).abs() < 0.5 && share(&hi, mh) >= DMX_SQUARE && share(&lo, ml) >= DMX_SQUARE
}

/// DMX512 on a line's characters at a bit time (`staged.DmxPlugin`): breaks, a start code of 0, slots; read as a
/// receiver does (start, 8 data bits, the first stop).
fn dmx_of(view: &View, ch: &Channel, idle: u8, u: f64, k: i64) -> Option<crate::Candidate> {
    let n = view.n_samples;
    let (start, length, level) = runs(ch, n);
    let chs = chars(&start, &length, &level, idle, 0, n, u, DMX_CHAR_BITS);
    if chs.breaks.is_empty() {
        return None;
    }
    let mut b = chs.breaks.clone();
    b.push(i64::MAX);
    let (mut packets, mut zero, mut framing_ok, mut nchars) = (vec![], 0usize, 0usize, 0usize);
    let mut rdms = 0usize;
    let mut slots: Vec<f64> = vec![];
    for w in b.windows(2) {
        let lo = chs.start.partition_point(|&s| s <= w[0]);
        let hi = chs.start.partition_point(|&s| s < w[1]);
        if hi < lo + 2 {
            continue;
        }
        let v: Vec<i64> = chs.values[lo..hi].iter().map(|&x| x & 0xFF).collect();
        let rdm = rdm_ok(&v);
        zero += (v[0] == 0 || rdm) as usize;
        rdms += rdm as usize;
        framing_ok += chs.ok[lo..hi].iter().filter(|&&o| o).count();
        nchars += hi - lo;
        slots.push((v.len() - 1) as f64);
        let hex: String = v[1..].iter().map(|x| format!("{x:02x}")).collect();
        let e = chs.start[hi - 1] + (10.0 * u + 0.5) as i64;
        let mut p = json!({"s": w[0], "e": e, "start_code": v[0], "data": hex});
        // (the recording ended before its next slot could: fewer than another packet has, or than there may be)
        let most = slots[..slots.len() - 1]
            .iter()
            .copied()
            .reduce(f64::max)
            .unwrap_or(DMX_SLOTS);
        if w[1] == i64::MAX && ((n - e) as f64) < NEXT_CHAR_BITS * u && slots[slots.len() - 1] < most && !rdm {
            p["complete"] = json!(false);
        } else if v[0] == 0xCC {
            p["ok"] = json!(rdm);
        }
        packets.push(p);
    }
    if slots.is_empty() || median(&slots) < DMX_MIN_SLOTS {
        return None;
    }
    let baud = view.rate / u;
    let rate_ok = if (baud / DMX_BAUD - 1.0).abs() < DMX_RATE_TOL {
        1.0
    } else {
        0.3
    };
    let np = packets.len();
    if np < 2 && !(np == 1 && rate_ok == 1.0 && nchars >= DMX_ONE_PACKET) {
        return None;
    }
    let brk = DMX_BREAK_S * DMX_BAUD * 0.97;
    let inner = 1..length.len().saturating_sub(1);
    let hi: Vec<f64> = inner
        .clone()
        .filter(|&i| level[i] == 1)
        .map(|i| length[i] as f64 / u)
        .filter(|&x| x < brk)
        .collect();
    let lo: Vec<f64> = inner
        .clone()
        .filter(|&i| level[i] == 0)
        .map(|i| length[i] as f64 / u)
        .filter(|&x| x < brk)
        .collect();
    if square(&hi, &lo) {
        return None;
    }
    let between = inner
        .filter(|&i| level[i] != idle)
        .map(|i| length[i] as f64 / u)
        .filter(|&a| a > DMX_SLOT_ACTIVE + 0.5 && a < brk)
        .count();
    // the slots' changes on the grid of 4 us: a UART of another rate read at 250 kbaud (its idle a break of the other
    // level) frames nine characters in ten by luck, its changes anywhere in the bits - half of them within a quarter
    // bit of the grid by chance; a DMX512 line's 0.9 and more through the bench's noise (all but the worst bounces)
    let grid = on_grid(ch.edges, &[(0, n, u, chs)]);
    let gridded = grid.map_or(1.0, |g| ((g - DMX_GRID_CHANCE) / DMX_GRID_SPAN).clamp(0.0, 1.0));
    // (a start code of 0 is 8 bits a packet, an RDM message's checksum 16 more)
    let info = 8.0 * zero as f64 + 16.0 * rdms as f64 + if rate_ok == 1.0 { DMX_RATE_BITS } else { 0.0 };
    let score = (zero as f64 / np as f64)
        * (framing_ok.saturating_sub(between) as f64 / nchars.max(1) as f64)
        * rate_ok
        * (1.0 - 0.5f64.powf(info / EVIDENCE_BITS))
        * q4(nchars as f64)
        * gridded;
    let mut params = Map::new();
    params.insert("baud".into(), json!(baud));
    params.insert("idle".into(), json!(idle));
    params.insert("deglitch".into(), json!(k));
    let mut evidence = Map::new();
    for (key, x) in [
        ("packets", np),
        ("start_code_0", zero),
        ("rdm", rdms),
        ("framing_ok", framing_ok),
        ("chars", nchars),
        ("between", between),
    ] {
        evidence.insert(key.into(), json!(x));
    }
    evidence.insert("on_grid".into(), json!(grid));
    Some(crate::Candidate {
        protocol: "dmx512".into(),
        roles: [("data".to_string(), ch.name.to_string())].into(),
        score,
        alt: None,
        params,
        evidence,
        layers: crate::claim::raw(serde_json::to_string(&json!({ "packets": packets })).unwrap()),
    })
}

/// The idle levels under which a line has a DMX512 break (a run at the other level 88 us to a second long).
fn dmx_idles(view: &View, ch: &Channel) -> Vec<u8> {
    if view.rate / DMX_BAUD < DMX_MIN_BITS {
        return vec![];
    }
    let (_, length, level) = runs(ch, view.n_samples);
    let inner = 1..length.len().saturating_sub(1);
    [1u8, 0]
        .into_iter()
        .filter(|&idle| {
            inner.clone().any(|i| {
                let l = length[i] as f64;
                level[i] != idle && l >= DMX_BREAK_S * view.rate && l <= view.rate
            })
        })
        .collect()
}

pub const BOUNCE_TICKS: i64 = 4;
pub const BOUNCE_MERGE_WIDE: i64 = 2 * BOUNCE_TICKS;
pub const UART_VIEW_CLOCK: f64 = 0.4;
pub const UART_RAW_CLOCK: f64 = 0.9;
pub const EQUIVALENT_BAUD: f64 = 0.03;
/// A speed is one of the line's own (`bauds`) from so many characters on.
const RATE_CHARS: usize = 4;

/// The pulses away from `idle` right before a pause (ten times the shorter runs or more) that are too short to be a
/// bit, four fifths of the shortest of the other runs at most: one tick more than the longest of them (0: none).
fn cut_stubs(length: &[i64], level: &[u8], idle: u8) -> i64 {
    let end = length.len() - 1;
    let mut inner = length[1..end].to_vec();
    let q = inner.len() / 4;
    let pause = 10 * *inner.select_nth_unstable(q).1;
    let last = |i: usize| level[i] != idle && length[i + 1] >= pause;
    let Some(least) = (1..end).filter(|&i| !last(i)).map(|i| length[i]).min() else {
        return 0;
    };
    let stubs = (1..end).filter(|&i| last(i) && 5 * length[i] < 4 * least);
    stubs.map(|i| length[i] + 1).max().unwrap_or(0)
}

/// The line as it is, and views of it with spikes or bounces taken out (`staged.single_views`): (edges, k).
pub(crate) fn views(ch: &Channel, f: &Features, n: i64) -> Vec<(Vec<i64>, i64)> {
    let mut out = vec![(ch.edges.to_vec(), 0)];
    let (_, length, level) = runs(ch, n);
    let inner: &[i64] = if length.len() >= 2 {
        &length[1..length.len() - 1]
    } else {
        &[]
    };
    let mut ks: Vec<i64> = vec![];
    if let Some(u) = f.units.first()
        && inner.len() >= 16
        && u.samples >= 4.0
    {
        let spikes = inner.iter().filter(|&&r| r <= 1).count() as f64 / inner.len() as f64;
        if 0.0 < spikes && spikes < 0.1 {
            ks.push((2.0f64).max((0.3 * u.samples).min(3.0)) as i64);
        }
    }
    let kb = BOUNCE_TICKS;
    let mut bounced = None;
    if inner.len() >= 16 && !ks.contains(&kb) && inner.iter().any(|&r| r < kb) {
        let paired = crate::pulsecode::bounces_paired(inner, kb);
        // (changes within `w` of each other are one, at the first: where the line left keeps runs of `least` or more,
        // and is no clock with bounces, whose edges would read as 0x55 characters)
        let merged = |w: i64, least: i64| {
            let d = debounce(ch.edges, w);
            let mut runs: Vec<f64> = d.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
            let med = median(&runs);
            let steady =
                runs.iter().filter(|&&x| (x / med - 1.0).abs() <= 0.15).count() as f64 / runs.len().max(1) as f64;
            runs.sort_by(f64::total_cmp);
            (runs.len() >= 16 && quantile(&runs, 0.1) >= least as f64 && steady < 0.7).then_some(d)
        };
        let e = deglitch(ch.edges, kb);
        let mut left: Vec<f64> = e.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
        left.sort_by(|a, b| a.partial_cmp(b).unwrap());
        if left.len() >= 16 && quantile(&left, 0.1) >= 2.0 * kb as f64 {
            ks = vec![kb];
            if paired {
                // (bits of two bounces or three: merged no wider than a bounce, nor than the half of a bit a spike cuts)
                bounced = merged(BOUNCE_MERGE_WIDE, 3 * kb).or_else(|| merged(kb - 1, 2 * kb));
            }
        } else if paired {
            // (taking the pulses out moves such a bit's edges by half of it; merged, they stay where they were)
            bounced = merged(kb - 1, 2 * kb);
            if bounced.is_some() {
                ks = vec![kb];
            }
        }
    }
    // the stub a driver let go too soon leaves of its last character, before each pause (RS-485's DE)
    if inner.len() >= 16 {
        let k = cut_stubs(&length, &level, f.idle);
        if k > 4 && !ks.contains(&k) {
            ks.push(k);
        }
    }
    ks.sort();
    for k in ks {
        let e = match &bounced {
            Some(d) if k == kb => d.clone(),
            _ => deglitch(ch.edges, k),
        };
        out.push((e, k));
    }
    out
}

pub const UNEVEN_LEAST: f64 = 0.1; // a line's pulses this share of a bit too long or short, or more: read with that out too
pub const UNEVEN_MOST: f64 = 0.45; // ... and at most (past it a pulse is as near the next length)
pub const UNEVEN_CLEAR: f64 = 0.9; // ... the pulses gathering at one offset this closely (1: all at it)
pub const UNEVEN_RUNS: usize = 12; // ... of this many of them, each under ...
pub const UNEVEN_BITS: f64 = 12.0; // ... this many bits

/// (the bit time, how much longer than whole bits the pulses away from the idle level are, in samples; negative:
/// shorter) of a line whose changes one way come late: a slow rise through a pull-up, an opto-coupler, a level shifter,
/// a threshold off the middle. From one change to the next of the same way is a whole number of bits still: the bit
/// time is theirs. None: the line is even (under UNEVEN_LEAST of a bit), or its pulses gather at no one offset. `unit`:
/// the bit time, where it is given. Python's `staged.uneven`.
pub fn uneven(ch: &Channel, idle: u8, unit: Option<f64>) -> Option<(f64, f64)> {
    let e = ch.edges;
    if e.len() < UNEVEN_RUNS {
        return None;
    }
    let unit = match unit {
        Some(u) => u,
        None => {
            let two: Vec<i64> = e.windows(3).map(|w| w[2] - w[0]).collect();
            let usual = median(&two.iter().map(|&x| x as f64).collect::<Vec<_>>());
            let near: Vec<i64> = two.into_iter().filter(|&x| x as f64 <= 6.0 * usual).collect();
            crate::features::estimate_units(&near, 12.0, 6).first()?.samples
        }
    };
    // (each run between two changes: its length, and whether it is away from the idle level)
    let short: Vec<(f64, bool)> = e
        .windows(2)
        .enumerate()
        .map(|(i, w)| ((w[1] - w[0]) as f64, ch.initial ^ (((i + 1) & 1) as u8) != idle))
        .filter(|&(r, _)| r <= UNEVEN_BITS * unit)
        .collect();
    if short.len() < UNEVEN_RUNS || unit < 3.0 {
        return None;
    }
    let turn = 2.0 * std::f64::consts::PI / unit;
    let (mut x, mut y) = (0.0, 0.0);
    for &(r, away) in &short {
        x += (turn * r).cos();
        y += if away { (turn * r).sin() } else { -(turn * r).sin() };
    }
    let clear = x.hypot(y) / short.len() as f64;
    let off = y.atan2(x) / turn;
    if clear < UNEVEN_CLEAR || !(UNEVEN_LEAST * unit..=UNEVEN_MOST * unit).contains(&off.abs()) {
        return None;
    }
    // (whole bits, one at least, with it taken out: a pulse of a fixed width is no bits)
    let none = short
        .iter()
        .filter(|&&(r, away)| rnd((r - if away { off } else { -off }) / unit) < 1.0)
        .count();
    (none as f64 <= 0.02 * short.len() as f64).then_some((unit, off))
}

/// The line's changes with those back to its idle level `off` samples earlier (`uneven`): its pulses whole bits long. A
/// start bit's change stays where it is. None where a change would pass another.
pub fn straight(ch: &Channel, idle: u8, off: f64) -> Option<Vec<i64>> {
    let d = rnd(off) as i64;
    let e: Vec<i64> = ch
        .edges
        .iter()
        .enumerate()
        .map(|(i, &x)| {
            if ch.initial ^ (((i + 1) & 1) as u8) == idle {
                x - d
            } else {
                x
            }
        })
        .collect();
    (e[0] >= 0 && e.windows(2).all(|w| w[0] < w[1])).then_some(e)
}

/// The UART readings of a part. Each line is read on each of its views under its idle level (and the other, where
/// few characters frame and the line rests there); the best reading is the line's candidate, with the best reading
/// that is no same one (another idle level, or a rate 3 % off or more) as its own alternative.
pub fn candidates(view: &View) -> Vec<crate::Candidate> {
    candidates_with(view, &Default::default())
}

/// The UART readings, the lines in `given` read under the settings the hints give them (a baud rather than their own
/// estimate, an idle level, a character's length, parity and stop bits).
pub fn candidates_with(view: &View, given: &std::collections::BTreeMap<String, Given>) -> Vec<crate::Candidate> {
    let mut out = Vec::new();
    let n = view.n_samples;
    let feats: Vec<Features> = view.channels.iter().map(|c| features(c, n)).collect();
    // the clocks: lines with a rising period of 4 samples or more, by how clock-like they are
    let clocks: Vec<(usize, f64, f64)> = view
        .channels
        .iter()
        .enumerate()
        .filter_map(|(i, c)| {
            let r = crate::sync::edges_to(c, 1);
            if r.len() < 4 {
                return None;
            }
            let iv: Vec<f64> = r.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
            let score = feats[i].clock.max(feats[i].clock_local);
            let period = crate::kernels::median(&iv);
            (period >= SYNC_MIN_PERIOD && score > 0.0).then_some((i, score, period))
        })
        .collect();
    for (ci, ch) in view.channels.iter().enumerate() {
        if ch.edges.len() < 8 {
            continue;
        }
        // (zeros that are short pulses, IrDA's and KNX's: read on the plain line they stand for)
        if let Some(p) = crate::pulsed::plain(ch, view.rate)
            && let Ok(line) = View::new(view.rate, n, vec![Channel::new(ch.name, 1, &p.edges)])
        {
            let mut read = candidates_with(&line, given);
            read.retain(|c| c.protocol == "uart");
            for c in &mut read {
                c.params.insert("idle".into(), json!(p.idle));
                c.params.insert("pulses".into(), json!(p.kind));
                c.params.insert("pulse_s".into(), json!(p.pulse_s));
            }
            if !read.is_empty() {
                out.extend(read);
                continue;
            }
        }
        let f = feats[ci].clone();
        let hint = given.get(ch.name).cloned().unwrap_or_default();
        let idle = hint.idle.unwrap_or(f.idle);
        let raw_clock = f.clock.max(f.clock_local);
        // a bus's clock (another line keeps to it as its data) is no UART line
        if raw_clock >= CLOCKS_A_BUS
            && view
                .channels
                .iter()
                .enumerate()
                .any(|(j, o)| j != ci && crate::sync::keeping(o.edges, ch) >= CLOCKS_A_BUS_ASYNC)
        {
            continue;
        }
        let syncs: Vec<(f64, f64, &[i64])> = clocks
            .iter()
            .filter(|&&(k, _, _)| k != ci)
            .map(|&(k, s, period)| {
                let c = &view.channels[k];
                (crate::sync::keeping(ch.edges, c) * s, period, c.edges)
            })
            .collect();
        // a select's windows each hold a clock's burst snugly: no UART's
        let tight = clocks
            .iter()
            .filter(|&&(k, _, _)| k != ci)
            .map(|&(k, _, _)| {
                let c = &view.channels[k];
                let r = crate::sync::edges_to(c, 1);
                let iv: Vec<f64> = r.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
                crate::sync::tight_windows(ch, f.idle, c.edges, crate::kernels::median(&iv))
            })
            .fold(0.0, f64::max);
        let mut readings: Vec<Reading> = vec![];
        let mut extra: Vec<crate::Candidate> = vec![];
        for (edges, k) in views(ch, &f, n) {
            let vch = Channel::new(ch.name, ch.initial, &edges);
            let mut clock_like = raw_clock;
            if edges.len() != f.n_edges && UART_VIEW_CLOCK < clock_like && clock_like < UART_RAW_CLOCK {
                let fv = features(&vch, n);
                clock_like = clock_like.min(fv.clock.max(fv.clock_local));
            }
            // the line with its bits evened out, where its changes one way come late by a tenth of a bit or more
            // (at the other idle level too, where its characters look read upside down)
            let first = readings.len();
            for idle in [idle, 1 - idle] {
                let Some((unit, off)) = uneven(&vch, idle, hint.baud.map(|b| view.rate / b)) else {
                    break;
                };
                let Some(e) = straight(&vch, idle, off) else {
                    break;
                };
                let even = Channel::new(ch.name, ch.initial, &e);
                let fe = features(&even, n);
                let Some(mut r) = read(view, &even, &fe, idle, k, clock_like, &syncs, tight, &hint) else {
                    break;
                };
                r.evidence.insert("uneven".into(), json!(off / unit));
                let other = hint.idle.is_none() && upside_down(&even, n, idle, unit, &r.chars.values);
                if readings.len() > first && dropped(&readings[first], &r) {
                    readings.truncate(first);
                }
                readings.push(r);
                if !other {
                    break;
                }
            }
            let Some(r) = read(view, &vch, &f, idle, k, clock_like, &syncs, tight, &hint) else {
                continue;
            };
            let at = readings.len();
            // (not where the hints give the idle level)
            let mut out_of_it = false;
            if hint.idle.is_none() {
                let u = r.params["baud"].as_f64().map_or(0.0, |b| view.rate / b);
                let poor = r.framing < UART_OTHER_IDLE;
                let told = hint.baud.is_none() && poor && rests_at(&vch, n, 1 - f.idle, u)
                    || upside_down(&vch, n, f.idle, u, &r.chars.values);
                if (told || poor && rests_nowhere(&vch, n, u))
                    && let Some(r2) = read(view, &vch, &f, 1 - f.idle, k, clock_like, &syncs, tight, &hint)
                    && (told || r2.framing >= UART_IN_STREAM)
                {
                    out_of_it = dropped(&r, &r2);
                    readings.push(r2);
                }
            }
            if !out_of_it {
                readings.push(r);
            }
            // DMX512 at the bit time of each reading of this view with breaks (Python's DmxPlugin on the UART's
            // blocks: a run of a tick - crosstalk - is no bit there, where it is a short run at 250 kbaud below)
            for r in &readings[at..] {
                if !r.chars.breaks.is_empty() {
                    let idle = r.params["idle"].as_u64().unwrap_or(1) as u8;
                    extra.extend(dmx_of(view, &vch, idle, r.unit, k));
                    // (LIN's characters are 8 bits: a few headers alone read as shorter ones as well)
                    if r.chars.bits != DMX_CHAR_BITS {
                        let (start, length, level) = runs(&vch, n);
                        let chs = chars(&start, &length, &level, idle, 0, n, r.unit, DMX_CHAR_BITS);
                        extra.extend(lin_of(view, ch.name, &chs, r.unit, idle, k));
                    }
                }
            }
            // DMX512 at its own 250 kbaud too, where the line has its breaks (slots of one value give no bit time)
            let u_dmx = view.rate / DMX_BAUD;
            let (_, length, _) = runs(&vch, n);
            let short = if length.len() > 2 {
                length[1..length.len() - 1]
                    .iter()
                    .filter(|&&l| (l as f64) < 0.5 * u_dmx)
                    .count() as f64
                    / (length.len() - 2) as f64
            } else {
                1.0
            };
            if short <= DMX_SHORT_RUNS {
                for idle in dmx_idles(view, &vch) {
                    extra.extend(dmx_of(view, &vch, idle, u_dmx, k));
                }
            }
        }
        // LIN and DMX512 on the characters of each reading
        for r in &readings {
            let idle = r.params["idle"].as_u64().unwrap_or(1) as u8;
            let k = r.params["deglitch"].as_i64().unwrap_or(0);
            extra.extend(lin_of(view, ch.name, &r.chars, r.unit, idle, k));
        }
        // LIN at the bit time its own sync byte gives, where no reading was one: a frame alone has too few characters
        // to tell the rate by
        if hint.baud.is_none()
            && hint.idle != Some(0)
            && extra.iter().all(|c| c.protocol != "lin")
            && let Some(u) = lin_sync_unit(ch, n)
        {
            let (start, length, level) = runs(ch, n);
            let chs = chars(&start, &length, &level, 1, 0, n, u, DMX_CHAR_BITS);
            // (every check of every frame: a Manchester code's lead-in is a 0x55 after a break as well)
            extra.extend(lin_of(view, ch.name, &chs, u, 1, 0).filter(|c| {
                let all = &c.evidence["frames"];
                *all != 0
                    && ["sync", "pid_parity", "checksum"]
                        .iter()
                        .all(|k| &c.evidence[*k] == all)
            }));
        }
        for kind in ["lin", "dmx512"] {
            if let Some(b) = extra
                .iter()
                .filter(|c| c.protocol == kind)
                .max_by(|a, b| a.score.partial_cmp(&b.score).unwrap())
            {
                out.push(b.clone());
            }
        }
        extra.clear();
        let Some(best) = readings.iter().max_by(|a, b| a.score.partial_cmp(&b.score).unwrap()) else {
            continue;
        };
        if best.score <= CLAIM_COST {
            continue;
        }
        let same = |a: &Reading, b: &Reading| {
            a.params["idle"] == b.params["idle"]
                && (a.params["baud"].as_f64().unwrap() / b.params["baud"].as_f64().unwrap() - 1.0).abs()
                    < EQUIVALENT_BAUD
        };
        let mut alt = readings
            .iter()
            .filter(|r| !same(r, best) && r.score > CLAIM_COST)
            .map(|r| r.score)
            .fold(None, |m: Option<f64>, s| Some(m.map_or(s, |m| m.max(s))));
        // the line read otherwise: the data of another line's windows, as an I2C bus's SDA whose SCL is too slow to
        // read (its START and STOP round each of SCL's lows), a rival reading of the line
        let mut evidence = best.evidence.clone();
        let enc = view
            .channels
            .iter()
            .enumerate()
            .filter(|&(j, _)| j != ci)
            .map(|(_, o)| enclosing(ch, o))
            .fold(0.0, f64::max);
        evidence.insert("enclosing".into(), json!(enc));
        if enc > CLAIM_COST {
            alt = Some(alt.map_or(enc, |a: f64| a.max(enc)));
        }
        out.push(crate::Candidate {
            protocol: "uart".into(),
            roles: [("data".to_string(), ch.name.to_string())].into(),
            score: best.score,
            alt,
            params: best.params.clone(),
            evidence,
            layers: layers(best),
        });
    }
    out
}

/// A line read as 8N1 because its baud alone is given: how much of it has to be characters, and how many of the changes
/// in them at a bit's end, this near (in bits, and half a sample).
const FIXED_FITS: (f64, f64) = (0.9, 0.2);

/// Whether the changes inside the characters are at their bits' ends: another baud's are anywhere.
fn on_bits(ch: &Channel, chs: &Chars, u: f64) -> bool {
    let near = FIXED_FITS.1 + 0.5 / u;
    let (mut fit, mut all, mut i) = (0usize, 0usize, 0usize);
    for &s in &chs.start {
        i += ch.edges[i..].partition_point(|&e| e <= s);
        let inside = |e: &&i64| ((**e - s) as f64) < (chs.bits as f64 - 0.5) * u;
        for e in ch.edges[i..].iter().take_while(inside) {
            let at = (e - s) as f64 / u;
            fit += ((at - at.round()).abs() <= near) as usize;
            all += 1;
        }
    }
    fit as f64 >= FIXED_FITS.0 * all as f64
}

/// A line read under the settings the hints give it (a baud; its character's data bits and parity, else 8 and none, and
/// then only where its characters are framed so; its idle level, else the line's): its characters however few, where its
/// own evidence is too little for a reading of it - a lone character, the first of a stream - as a decode with the
/// user's settings, or a trigger on a decoded value, reads them. No claim (`reading_only`): what the hints say is no
/// evidence that it is a UART.
pub fn fixed(view: &View, ch: &Channel, hint: &Given) -> Option<crate::Candidate> {
    let u = view.rate / hint.baud?;
    let parity = hint.parity.as_deref().filter(|&p| p != "none");
    // (its data bits without a word of a parity: none)
    let l = (hint.lengths.first().copied()).unwrap_or(10 + parity.is_some() as usize);
    if u < ASYNC_MIN_UNIT || ch.edges.is_empty() {
        return None;
    }
    let n = view.n_samples;
    let idle = hint.idle.unwrap_or_else(|| features(ch, n).idle);
    let (start, length, level) = runs(ch, n);
    let mut chs = chars(&start, &length, &level, idle, 0, n, u, l);
    if let Some(sb) = hint.stop_bits.filter(|&x| x > 1.0) {
        stop_held(&mut chs, u, sb);
    }
    if chs.ok.is_empty() {
        return None;
    }
    let ok_n = chs.ok.iter().filter(|&&o| o).count();
    // (a break is no character: one, a board waking up, is let by)
    let all = chs.ok.len() + chs.breaks.len().saturating_sub(1);
    let framed = || ok_n as f64 >= FIXED_FITS.0 * all as f64 && on_bits(ch, &chs, u);
    if hint.lengths.is_empty() && !framed() {
        return None;
    }
    let (mut bytes, mut starts) = (vec![], vec![]);
    for ((&v, &s), &o) in chs.values.iter().zip(&chs.start).zip(&chs.ok) {
        if o {
            bytes.push(v);
            starts.push(s);
        }
    }
    let mut params = Map::new();
    params.insert("baud".into(), json!(view.rate / u));
    params.insert("idle".into(), json!(idle));
    params.insert("L".into(), json!(l));
    params.insert("blocks".into(), json!(1));
    if let Some(p) = parity {
        let d = l - 3;
        bytes.iter_mut().for_each(|x| *x &= (1 << d) - 1);
        params.insert("parity".into(), json!(p));
        params.insert("data_bits".into(), json!(d));
    }
    params.insert("deglitch".into(), json!(0));
    let framing = ok_n as f64 / chs.ok.len() as f64;
    let mut evidence = Map::new();
    evidence.insert("framing_rate".into(), json!(framing));
    evidence.insert("samples_per_bit".into(), json!(u));
    evidence.insert("chars".into(), json!(ok_n));
    evidence.insert("frames".into(), json!(chs.ok.len()));
    evidence.insert("frames_fit".into(), json!(ok_n));
    evidence.insert("reading_only".into(), json!(true));
    let r = Reading {
        score: 0.0,
        params,
        evidence,
        framing,
        unit: u,
        spans: vec![(0, n, u)],
        chars: chs,
        bytes,
        starts,
    };
    Some(crate::Candidate {
        protocol: "uart".into(),
        roles: [("data".to_string(), ch.name.to_string())].into(),
        score: 0.0,
        alt: None,
        layers: layers(&r),
        params: r.params,
        evidence: r.evidence,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A UART line (8N1, idle high) sending `data` at `bit` ticks a bit, starting at `t0`, `gap` bits between.
    fn uart(data: &[u8], bit: i64, t0: i64, gap: i64) -> (Vec<i64>, i64) {
        let (mut e, mut lv, mut t) = (vec![], 1u8, t0);
        for &b in data {
            let bits: Vec<u8> = std::iter::once(0)
                .chain((0..8).map(|k| (b >> k) & 1))
                .chain([1])
                .collect();
            for x in bits {
                if x != lv {
                    e.push(t);
                    lv = x;
                }
                t += bit;
            }
            t += gap * bit;
        }
        (e, t + 20 * bit)
    }

    #[test]
    fn reads_text() {
        let text = b"Hello, WireSkein! The quick brown fox jumps over the lazy dog.\r\n".repeat(3);
        let (e, n) = uart(&text, 17, 100, 1);
        let v = View::new(2e6, n, vec![Channel::new("TX", 1, &e)]).unwrap();
        let cs = crate::choose(candidates(&v));
        assert_eq!(cs.len(), 1, "{cs:?}");
        let c = &cs[0];
        assert_eq!(c.verdict, "confirmed", "{:?}", c.evidence);
        let hex: String = text.iter().map(|b| format!("{b:02x}")).collect();
        let lay: Value = serde_json::from_str(c.layers.get()).unwrap();
        assert_eq!(lay["bytes"]["hex"], json!(hex));
        let baud = c.params["baud"].as_f64().unwrap();
        assert!((baud / (2e6 / 17.0) - 1.0).abs() < 0.01, "{baud}");
    }

    /// The same short text sent again and again, `pause` ticks between two, at a bit of `bit` ticks.
    fn says(text: &[u8], times: usize, bit: i64, pause: i64) -> (Vec<i64>, i64) {
        let (mut e, mut t) = (vec![], 0);
        for _ in 0..times {
            let (one, end) = uart(text, bit, pause, 0);
            e.extend(one.iter().map(|x| x + t));
            t += end + pause;
        }
        (e, t)
    }

    #[test]
    fn a_short_text_again_and_again_is_confirmed() {
        // few distances between its rises (clock-like by that: READY 0.45, AT 0.47), every character framed
        for text in [&b"READY\r\n"[..], b"AT\r\n", b"PASS\r\n", b"OK\r\n"] {
            let (e, n) = says(text, 20, 87, 50_000);
            let v = View::new(1e7, n, vec![Channel::new("TX", 1, &e)]).unwrap();
            let cs = crate::choose(candidates(&v));
            assert_eq!(cs.len(), 1, "{cs:?}");
            assert_eq!((&*cs[0].protocol, &*cs[0].verdict), ("uart", "confirmed"), "{cs:?}");
        }
    }

    #[test]
    fn a_uart_of_another_rate_is_no_dmx512() {
        // 115200 baud read at 250 kbaud, its idle a break of the other level: nine characters in ten framed by luck,
        // the changes anywhere in the bits (0.91, over which the UART was only likely)
        let (e, n) = says(b"ok 42\r\n", 20, 87, 50_000);
        let v = View::new(1e7, n, vec![Channel::new("TX", 1, &e)]).unwrap();
        let cands = candidates(&v);
        assert!(
            cands.iter().all(|c| c.protocol != "dmx512" || c.score < 0.5),
            "{cands:?}"
        );
        assert_eq!(crate::choose(cands)[0].verdict, "confirmed");
    }

    #[test]
    fn a_baud_given_reads_a_line_too_short_to_estimate() {
        // eight characters: few runs for an estimate of their own; the baud given reads them
        let text = b"OK\r\nOK\r\n";
        let (e, n) = uart(text, 17, 100, 3);
        let v = View::new(2e6, n, vec![Channel::new("TX", 1, &e)]).unwrap();
        let mut given = std::collections::BTreeMap::new();
        given.insert(
            "TX".to_string(),
            Given {
                baud: Some(2e6 / 17.0),
                ..Default::default()
            },
        );
        let cs = candidates_with(&v, &given);
        let c = cs
            .iter()
            .find(|c| c.protocol == "uart")
            .expect("a UART reading at the baud given");
        let lay: Value = serde_json::from_str(c.layers.get()).unwrap();
        let hex: String = text.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(lay["bytes"]["hex"], json!(hex));
    }

    #[test]
    fn a_rate_switch_reads_as_two_blocks() {
        // a bootloader's 9600 baud, then 115200 after an idle (2 MS/s: 208 and 17 samples a bit)
        let a = b"Bootloader v1.2 ready. Switching to 115200 baud now.\r\n".repeat(2);
        let b = b"Application started; the quick brown fox jumps over the lazy dog.\r\n".repeat(4);
        let (mut e, t) = uart(&a, 208, 100, 1);
        let (e2, n) = uart(&b, 17, t + 20_000, 1);
        e.extend(e2);
        let v = View::new(2e6, n, vec![Channel::new("TX", 1, &e)]).unwrap();
        let cs = crate::choose(candidates(&v));
        let c = cs.iter().find(|c| c.protocol == "uart").expect("a UART");
        assert_eq!(c.params["blocks"], json!(2), "{:?}", c.params);
        let bauds: Vec<f64> = serde_json::from_value(c.params["bauds"].clone()).unwrap();
        assert_eq!(
            bauds.iter().map(|b| (b / 1e3).round()).collect::<Vec<_>>(),
            [10.0, 118.0]
        );
        let lay: Value = serde_json::from_str(c.layers.get()).unwrap();
        let hex: String = a.iter().chain(b.iter()).map(|x| format!("{x:02x}")).collect();
        assert_eq!(lay["bytes"]["hex"], json!(hex));
    }

    #[test]
    fn a_rate_that_goes_up_and_back() {
        // a loader told to go faster, and back (16 MS/s: 139, 35 and 139 samples a bit)
        let a = b"load 0x4010f000, len 3584, room 16, tail 0, chksum 0xb0\r\n".repeat(2);
        let b = b"the quick brown fox jumps over the lazy dog 0123456789\r\n".repeat(5);
        let (mut e, t) = uart(&a, 139, 100, 1);
        let (e2, t) = uart(&b, 35, t + 80_000, 1);
        let (e3, n) = uart(&a, 139, t + 80_000, 1);
        e.extend(e2);
        e.extend(e3);
        let v = View::new(16e6, n, vec![Channel::new("TX", 1, &e)]).unwrap();
        let cs = crate::choose(candidates(&v));
        let c = cs.iter().find(|c| c.protocol == "uart").expect("a UART");
        assert_eq!(
            (c.verdict.as_str(), &c.params["blocks"]),
            ("confirmed", &json!(3)),
            "{:?}",
            c.params
        );
        let lay: Value = serde_json::from_str(c.layers.get()).unwrap();
        let hex: String = a.iter().chain(&b).chain(&a).map(|x| format!("{x:02x}")).collect();
        assert_eq!(lay["bytes"]["hex"], json!(hex));
    }

    #[test]
    fn a_byte_of_one_long_run_is_no_slower_rate() {
        // text, a break, then acknowledgements far apart, each 0xF0: five bits low and nothing else
        let (mut e, t) = uart(&b"display ready, version 2.1\r\n".repeat(4), 86, 100, 1);
        e.extend([t + 3000, t + 6000]);
        let mut t = t + 40_000;
        for _ in 0..24 {
            let (ack, end) = uart(&[0xF0], 86, t, 1);
            e.extend(ack);
            t = end + 100_000;
        }
        let v = View::new(10e6, t, vec![Channel::new("TX", 1, &e)]).unwrap();
        let cs = crate::choose(candidates(&v));
        let c = cs.iter().find(|c| c.protocol == "uart").expect("a UART");
        assert_eq!(c.params["blocks"], json!(1), "{:?}", c.params);
    }

    #[test]
    fn a_line_round_another_lines_windows_reads_otherwise() {
        // an I2C bus's SDA whose SCL is too slow to read (its lows long, its highs short): a START just before each
        // low, a STOP just after it, the bits inside; read as a UART it has a rival reading as the data of SCL's lows
        let (mut sda, mut scl) = (vec![], vec![]);
        for w in 0..6 {
            let a = 1000 + w * 1240;
            scl.extend([a, a + 700]);
            let (bits, _) = uart(&[0x5A + w as u8], 10, a + 20, 0);
            sda.push(a - 5);
            sda.extend(bits.iter().filter(|&&x| x < a + 680));
            sda.push(a + 712);
        }
        let sda_ch = Channel::new("SDA", 1, &sda);
        let scl_ch = Channel::new("SCL", 1, &scl);
        assert!(enclosing(&sda_ch, &scl_ch) > 0.7, "{}", enclosing(&sda_ch, &scl_ch));
        // a UART a driver enable gates: the window round its characters, the line idle between: no rival
        let (mut tx, mut de) = (vec![], vec![]);
        for w in 0..6 {
            let a = 1000 + w * 2000;
            let (bits, end) = uart(b"OK\r\n", 10, a + 30, 1);
            de.extend([a, end - 150]);
            tx.extend(bits);
        }
        let (tx_ch, de_ch) = (Channel::new("TX", 1, &tx), Channel::new("DE", 0, &de));
        assert_eq!(enclosing(&tx_ch, &de_ch), 0.0);
    }

    #[test]
    fn a_clock_is_no_uart() {
        let e: Vec<i64> = (1..2000).map(|i| i * 7).collect();
        let v = View::new(1e6, 15000, vec![Channel::new("C", 0, &e)]).unwrap();
        assert!(crate::choose(candidates(&v)).iter().all(|c| c.verdict != "confirmed"));
    }

    #[test]
    fn the_other_idle_is_read_at_the_lines_bit_time() {
        // a debug probe's attach pulses on a one-wire debug line (idle high, 160 MS/s), the same group of pulses over
        // and over before any frame (as a LinkE's before its first SWIO frame): read with the line's low as idle at
        // the bit time of its highs (three of the line's), the group made characters of 7E1 again and again (0.62,
        // a UART likely on the bench's record); read at the line's own bit time, the time its lows' runs are whole
        // numbers of, neither idle level frames characters
        let group = [
            651, 498, 1326, 492, 1495, 504, 7950, 995, 2485, 498, 1492, 494, 2485, 15240,
        ];
        let (mut e, mut t) = (vec![], 400_000i64);
        // (first lows of a few hundred ns with the line's glitches between, then a long high)
        for k in 0..25i64 {
            e.extend([t, t + 137]);
            t += 139 + k % 2;
        }
        t += 368_011;
        for k in 0..80i64 {
            for (i, &w) in group.iter().enumerate() {
                e.push(t);
                t += w + (k * 7 + i as i64 * 3) % 5 - 2;
            }
        }
        let n = t + 400_000;
        let ch = Channel::new("SWIO", 1, &e);
        let v = View::new(160e6, n, vec![ch]).unwrap();
        let f = features(&ch, n);
        assert_eq!(f.idle, 1);
        // the reading under the other idle level at the line's bit time, not at its highs' (three of the line's)
        let r = read(&v, &ch, &f, 0, 0, 0.0, &[], 0.0, &Given::default()).expect("a reading");
        let u = f.units[0].samples;
        assert!((r.unit / u - 1.0).abs() < 0.1, "{} against {u}", r.unit);
        let cs = crate::choose(candidates(&v));
        assert!(cs.iter().all(|c| c.protocol != "uart"), "{cs:?}");
    }
}
