//! Small kernels over a line's changes (Python's `_engine/kernels.py`, `views.py`).

use crate::view::Channel;

/// A line's runs over the part: (start, length, level) of each, the first from tick 0 and the last to the part's end.
pub fn runs(ch: &Channel, n: i64) -> (Vec<i64>, Vec<i64>, Vec<u8>) {
    let m = ch.edges.len() + 1;
    let (mut start, mut length, mut level) = (Vec::with_capacity(m), Vec::with_capacity(m), Vec::with_capacity(m));
    let mut at = 0i64;
    let mut lv = ch.initial;
    for &e in ch.edges {
        start.push(at);
        length.push(e - at);
        level.push(lv);
        at = e;
        lv ^= 1;
    }
    start.push(at);
    length.push(n - at);
    level.push(lv);
    (start, length, level)
}

/// Changes each within `w` ticks of the one before are one: an odd number of them a change at the last, an even
/// number none (a pulse). (`views.gated`)
pub fn gated(e: &[i64], w: f64) -> Vec<i64> {
    if e.len() < 2 || w < 2.0 {
        return e.to_vec();
    }
    let mut out = Vec::with_capacity(e.len());
    let mut run = 1usize;
    for i in 1..e.len() {
        if ((e[i] - e[i - 1]) as f64) >= w {
            if run % 2 == 1 {
                out.push(e[i - 1]);
            }
            run = 1;
        } else {
            run += 1;
        }
    }
    if run % 2 == 1 {
        out.push(e[e.len() - 1]);
    }
    out
}

/// The window (ticks) a clock's edges ring in, 0 when they do not: many of its groups of close changes (within 5, 8 or
/// 12 samples, the widest under 60 ns) are of three or more and leave the line at its other level. A fast clock's
/// burst is close changes too, but whole periods: an even number, the line back where it was; one that never stops is
/// a single group. (`views.ringing`)
pub fn ringing(e: &[i64], step: i64, rate: f64) -> i64 {
    if e.len() < 2 {
        return 0;
    }
    let longest = 60e-9 * rate + 1e-6;
    let w = [12, 8]
        .map(|k| k * step)
        .into_iter()
        .find(|&k| k as f64 <= longest)
        .unwrap_or(5 * step);
    let (mut groups, mut many, mut odd) = (0usize, 0usize, 0usize);
    for g in e.chunk_by(|a, b| b - a < w) {
        groups += 1;
        many += usize::from(g.len() > 1);
        odd += usize::from(g.len() > 1 && g.len() % 2 == 1);
    }
    let rung = many >= 8 && many as f64 >= 0.25 * groups as f64 && odd as f64 >= 0.95 * many as f64;
    if rung { w } else { 0 }
}

/// Each edge with its ringing (changes within `w` ticks of the one before) one change, at the first, where the line
/// first crossed; an even number of them none (a pulse). (`views.ringing_out`)
pub fn ringing_out(e: &[i64], w: i64) -> Vec<i64> {
    if w < 2 {
        return e.to_vec();
    }
    e.chunk_by(|a, b| b - a < w)
        .filter(|g| g.len() % 2 == 1)
        .map(|g| g[0])
        .collect()
}

/// The runs shorter than `k` taken out, the shortest first, each with its own two changes; of touching runs of a
/// width, every other from the first. (`kernels.shortest_first`, without `middle`)
pub fn shortest_first(edges: &[i64], k: i64) -> Vec<i64> {
    shortest_first_middle(edges, k, false)
}

/// `shortest_first`; `middle`: of three touching runs of a width, the middle one (a clock whose runs are about 3
/// samples: a pulse inside a run splits it in three of a sample, the two at the ends holding the run's own edges).
///
/// A removal joins runs into a longer one, never a shorter: each run is looked at when its width's turn comes and not
/// before, the short ones sorted once and those a removal makes in a heap beside them (a pass over every change for
/// each width took a third of a noisy recording's time).
pub fn shortest_first_middle(edges: &[i64], k: i64, middle: bool) -> Vec<i64> {
    const NONE: usize = usize::MAX;
    let e = edges;
    let mut short: Vec<(i64, usize)> = (1..e.len())
        .map(|j| (e[j] - e[j - 1], j - 1))
        .filter(|&(w, _)| w > 0 && w < k)
        .collect();
    if short.is_empty() {
        return e.to_vec();
    }
    short.sort_unstable();
    let mut short = short.into_iter().peekable();
    let mut made = std::collections::BinaryHeap::new();
    // each change's neighbours among those left
    let mut next: Vec<usize> = (1..=e.len()).collect();
    next[e.len() - 1] = NONE;
    let mut prev: Vec<usize> = (0..e.len()).map(|i| i.wrapping_sub(1)).collect();
    let mut left = vec![true; e.len()];
    // the runs of a width by their first changes, and those of them to take out
    let (mut runs, mut out): (Vec<usize>, Vec<usize>) = (vec![], vec![]);
    while let Some(w) = (short.peek().map(|x| x.0).into_iter())
        .chain(made.peek().map(|x: &std::cmp::Reverse<(i64, usize)>| x.0.0))
        .min()
    {
        runs.clear();
        while let Some((_, i)) = short.next_if(|x| x.0 == w) {
            runs.push(i);
        }
        let sorted = runs.len();
        while made.peek().is_some_and(|x| x.0.0 == w) {
            runs.extend(made.pop().map(|x| x.0.1));
        }
        if runs.len() > sorted {
            runs.sort_unstable();
            runs.dedup();
        }
        // (one a removal joined to its neighbours is of this width no more)
        runs.retain(|&i| left[i] && next[i] != NONE && e[next[i]] - e[i] == w);
        out.clear();
        let mut rest = runs.as_slice();
        while !rest.is_empty() {
            let touching = 1 + rest.windows(2).take_while(|p| next[p[0]] == p[1]).count();
            let (group, after) = rest.split_at(touching);
            let from = usize::from(middle && touching == 3);
            out.extend(group.iter().skip(from).step_by(2));
            rest = after;
        }
        for &i in &out {
            let (a, j) = (prev[i], next[i]);
            let b = next[j];
            (left[i], left[j]) = (false, false);
            if a != NONE {
                next[a] = b;
            }
            if b != NONE {
                prev[b] = a;
            }
            if a != NONE && b != NONE && e[b] - e[a] < k {
                made.push(std::cmp::Reverse((e[b] - e[a], a)));
            }
        }
    }
    e.iter().zip(&left).filter(|&(_, &l)| l).map(|(&x, _)| x).collect()
}

/// Pulses shorter than `k` dropped: an edge within `k` of the previous kept edge cancels it (`kernels.deglitch`).
pub fn deglitch(e: &[i64], k: i64) -> Vec<i64> {
    deglitch_allow(e, k, None)
}

/// `deglitch`, where `allow[i]` says whether edge i may cancel.
pub fn deglitch_allow(e: &[i64], k: i64, allow: Option<&[bool]>) -> Vec<i64> {
    if e.len() < 2 {
        return e.to_vec();
    }
    let mut keep = vec![true; e.len()];
    let mut stack: Vec<usize> = Vec::new();
    for i in 0..e.len() {
        if i > 0 && e[i] - e[i - 1] >= k {
            stack.clear();
        }
        match stack.last() {
            Some(&j) if e[i] - e[j] < k && allow.is_none_or(|a| a[i]) => {
                stack.pop();
                keep[j] = false;
                keep[i] = false;
            }
            _ => stack.push(i),
        }
    }
    e.iter().zip(&keep).filter(|&(_, &k)| k).map(|(&x, _)| x).collect()
}

/// A change and the changes within `w` ticks of it (not of each other) are one edge with its bounces: an odd number a
/// change at the first, an even number none. Where bounces ring on close to the next change (a clock of a few samples
/// more than its bounces a half), `debounce`'s chain runs into it; a window from the first change does not.
pub fn settled(e: &[i64], w: i64) -> Vec<i64> {
    settled_allow(e, w, None)
}

/// `settled`, where `allow[i]` says whether change i may be taken in with the change before it (a window ends at the
/// first change that may not).
pub fn settled_allow(e: &[i64], w: i64, allow: Option<&[bool]>) -> Vec<i64> {
    let mut out = Vec::with_capacity(e.len());
    let mut i = 0;
    while i < e.len() {
        let mut j = i + e[i..].partition_point(|&x| x <= e[i] + w);
        if let Some(a) = allow
            && let Some(m) = (i + 1..j).find(|&m| !a[m])
        {
            j = m;
        }
        if (j - i) % 2 == 1 {
            out.push(e[i]);
        }
        i = j;
    }
    out
}

/// Changes each within `w` of the one before are one edge with its bounces: an odd number a change at the first, an
/// even number none (`kernels.debounce`).
pub fn debounce(e: &[i64], w: i64) -> Vec<i64> {
    if e.len() < 2 || w < 2 {
        return e.to_vec();
    }
    let mut out = Vec::with_capacity(e.len());
    let (mut first, mut run) = (e[0], 1usize);
    for i in 1..e.len() {
        if e[i] - e[i - 1] >= w {
            if run % 2 == 1 {
                out.push(first);
            }
            first = e[i];
            run = 1;
        } else {
            run += 1;
        }
    }
    if run % 2 == 1 {
        out.push(first);
    }
    out
}

/// Index of the last element <= x (`searchsorted(a, x, side="right") - 1`), or -1.
pub fn last_at_or_before(a: &[i64], x: i64) -> isize {
    a.partition_point(|&v| v <= x) as isize - 1
}

/// The level of a line at each of the given ticks (ticks clipped to the part).
pub fn level_at(ch: &Channel, tick: i64) -> u8 {
    ch.level_at(tick)
}

/// Greedy non-overlapping chain: take start i, then the first start >= busy_until[i]. (`kernels.chain`) The starts
/// are sorted; the walk only moves forward.
pub fn chain(starts: &[f64], busy_until: &[f64]) -> Vec<usize> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < starts.len() {
        out.push(i);
        let b = busy_until[i];
        let mut j = i + 1;
        while j < starts.len() && starts[j] < b {
            j += 1;
        }
        i = j;
    }
    out
}

/// The level of a line at each of the sorted ticks, walking its changes once.
pub fn levels_at_sorted(ch: &crate::view::Channel, ticks: impl Iterator<Item = i64>) -> Vec<u8> {
    let e = ch.edges;
    let mut j = 0usize;
    ticks
        .map(|t| {
            while j < e.len() && e[j] <= t {
                j += 1;
            }
            ch.initial ^ (j as u8 & 1)
        })
        .collect()
}

pub fn quantile(sorted: &[f64], q: f64) -> f64 {
    // numpy's default (linear) on sorted data
    if sorted.is_empty() {
        return f64::NAN;
    }
    let pos = q * (sorted.len() - 1) as f64;
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    sorted[lo] + (sorted[hi] - sorted[lo]) * (pos - lo as f64)
}

/// The middle value (of an even number, the middle of the two), found without sorting the rest: a long recording's
/// readers ask it of a million runs again and again.
pub fn median(v: &[f64]) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    let mut s = v.to_vec();
    let (below, &mut hi, _) = s.select_nth_unstable_by(v.len() / 2, |a, b| a.partial_cmp(b).unwrap());
    if v.len() % 2 == 1 {
        return hi;
    }
    let lo = below.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    lo + (hi - lo) * 0.5
}

/// How many of the ordered `at` come before a time, asked for one time after another: from where the last one was, so
/// a line's changes in their order are placed among a clock's edges in one walk along both.
pub struct Along<'a> {
    at: &'a [i64],
    j: usize,
}

impl<'a> Along<'a> {
    pub fn new(at: &'a [i64]) -> Self {
        Along { at, j: 0 }
    }

    /// How many are less than `v`.
    pub fn below(&mut self, v: i64) -> usize {
        while self.j < self.at.len() && self.at[self.j] < v {
            self.j += 1;
        }
        while self.j > 0 && self.at[self.j - 1] >= v {
            self.j -= 1;
        }
        self.j
    }
}

/// Changes within this many ticks of each other merged, at most, where a line is looked at as a divided clock
/// (`divided`).
pub const DIVIDED_DEBOUNCE: i64 = 5;

/// The share of a line's runs within half a `unit` of their level's median (the two levels alternate).
fn one_length(edges: &[i64], unit: f64) -> f64 {
    let runs: Vec<f64> = edges.windows(2).map(|w| (w[1] - w[0]) as f64 / unit).collect();
    let mut at_one = 0usize;
    for level in 0..2 {
        let r: Vec<f64> = runs.iter().skip(level).step_by(2).copied().collect();
        let m = median(&r);
        at_one += r.iter().filter(|&&x| (x - m).abs() < 0.5).count();
    }
    at_one as f64 / runs.len() as f64
}

/// 1 unless nearly every run of a line is as long as the one before it, within a tick or 3 %, whatever its level: then
/// down to 0.05 as that share goes from 0.75 to 0.9. Such a line is square waves one after another, a buzzer's tones
/// (each `divided`, the line as a whole not); a UART's text has two runs in five so (Python's `scoring.tones`).
pub fn tones(edges: &[i64]) -> f64 {
    if edges.len() < 17 {
        return 1.0;
    }
    let d: Vec<f64> = edges.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
    let same = |w: &&[f64]| (w[1] - w[0]).abs() <= (0.03 * w[0]).max(1.0);
    let share = d.windows(2).filter(same).count() as f64 / (d.len() - 1) as f64;
    (1.0 - (share - 0.75) / 0.15).clamp(0.05, 1.0)
}

/// 1 but for a line of single pulses read as characters, by its pulses from rest (`widths`; a character of any value has
/// its start and most often more of them): every one of one width, a bit (`unit`) or so, 0.3 (a radio receiver's
/// channels, told by the time between pulses); hardly more pulses than the few characters they are read as (`chars`),
/// 0.5 (an interrupt's line, low for any time). Pulses longer than any character (NO_CHAR: a remote's leader, NEC's of
/// other timings) are looked past for the one width. Python's `scoring.pulse_train`.
pub fn pulse_train(widths: &[i64], unit: f64, chars: usize) -> f64 {
    let w: Vec<f64> = widths
        .iter()
        .map(|&x| x as f64)
        .filter(|&x| x <= NO_CHAR * unit)
        .collect();
    if w.len() >= 16 {
        let m = median(&w);
        let alike = w.iter().filter(|&&x| (x - m).abs() <= (0.1 * m).max(1.0)).count();
        if m < 1.5 * unit && alike as f64 >= 0.95 * w.len() as f64 {
            return 0.3;
        }
    }
    if (4..30).contains(&chars) && widths.len() as f64 <= 1.2 * chars as f64 {
        0.5
    } else {
        1.0
    }
}

const NO_CHAR: f64 = 12.0; // bits: a pulse longer is no character's
const CODED_PULSES: usize = 16; // fewer pulses tell no code

const STEADY_LEADS: usize = 8; // a select's windows, this many at least, for their margins to be told alike
const ONE_BY_ONE: f64 = 0.7; // half periods of a clock with one line changing, this share or more: a counter's
const ONE_BY_ONE_MIN: usize = 16; // ... of this many half periods at least

/// Whether the margins before the transfers of a select's windows (`leads`) are all of one length, within a tenth of it
/// (two ticks at least): the time a program takes from its select to its clock, however long beside a transfer of a
/// byte. A line changing at a pace of its own has them of any length. Python's `scoring.steady`.
pub fn steady(leads: &[i64]) -> bool {
    if leads.len() < STEADY_LEADS {
        return false;
    }
    let v: Vec<f64> = leads.iter().map(|&x| x as f64).collect();
    let m = median(&v);
    v.iter().filter(|&&x| (x - m).abs() <= (0.1 * m).max(2.0)).count() as f64 >= 0.9 * v.len() as f64
}

/// Whether a line is one of a Gray code's (an encoder's, a counter's), no clock: in nearly every half period of it
/// (`clock`, its changes) one of the others that change no more often does, and never two of them (`others`). A bus's
/// data lines change in the one half of its clock's period, or together. Python's `scoring.one_by_one`.
pub fn one_by_one<'a>(clock: &[i64], others: impl Iterator<Item = &'a [i64]>) -> bool {
    if clock.len() <= ONE_BY_ONE_MIN {
        return false;
    }
    let mut changed = vec![0u32; clock.len() - 1];
    let mut lines = 0;
    for l in others.filter(|l| !l.is_empty() && l.len() <= clock.len()) {
        lines += 1;
        let mut last = usize::MAX;
        for &x in l {
            let i = clock.partition_point(|&c| c <= x);
            if i > 0 && i < clock.len() && i != last {
                changed[i - 1] += 1;
                last = i;
            }
        }
    }
    let share = |f: &dyn Fn(u32) -> bool| changed.iter().filter(|&&c| f(c)).count() as f64 / changed.len() as f64;
    lines >= 2 && share(&|c| c == 1) >= ONE_BY_ONE && share(&|c| c > 1) <= 0.02
}

/// 0.3 for a line whose bits are pulses, not levels, read as characters of bits of `unit`: by its pulses from rest
/// (`active`) and the times between them (`rest`). A remote's code: the times between all one bit long, the pulses one
/// or two (Sony's); or every run of the line one or two bits long (Manchester: RC-5, an RFID tag's). Else 1. Characters
/// of any values have longer runs, of both levels. Python's `scoring.pulse_coded`.
pub fn coded(active: &[i64], rest: &[i64], unit: f64) -> f64 {
    let a: Vec<f64> = active.iter().map(|&x| x as f64 / unit).collect();
    // (the longer: between the characters, or the codes)
    let b: Vec<f64> = rest.iter().map(|&x| x as f64 / unit).filter(|&x| x <= 8.0).collect();
    if a.len().min(b.len()) < CODED_PULSES {
        return 1.0;
    }
    let share = |v: &[f64], f: &dyn Fn(f64) -> bool| v.iter().filter(|&&x| f(x)).count() as f64 / v.len() as f64;
    let m = median(&b);
    let alike = share(&b, &|x| (x - m).abs() <= (0.1 * m).max(1.0 / unit));
    let two = share(&a, &|x| x <= 2.4);
    let width = m <= 1.5 && alike >= 0.95 && two >= 0.9 && share(&a, &|x| x >= 1.6) >= 0.1;
    if width || two >= 0.97 && share(&b, &|x| x <= 2.4) >= 0.97 {
        0.3
    } else {
        1.0
    }
}

/// 1 unless a line's runs (between its changes, `edges` as the reading sees the line) are nearly all of one length
/// for each level, within half a bit (`unit`, the reading's bit time in ticks) of that level's median: then down to
/// 0.05 as that share goes from 0.9 to 1 (the form of I2S's `square_words`). Such a line is a square wave or a pulse
/// train, the clock divided (a counter's bit: rust plan notes §79, the demo device's demo:counter read as SWD, I2S
/// and SPI), the same bits again and again whatever it is read as; data runs in the lengths its values give. In time,
/// not in the bits read: a clock that gains or loses an edge (a spike) shifts the bits a divided line reads as by
/// half a period (0 1 1 again and again, then 1 0 0), its runs as they were. The level's commonest is the median; the
/// two levels alternate; fewer than 8 runs, 1 (Python's `scoring.divided`).
///
/// The share is the best of the line as the reading sees it and of it and the line as captured (`raw`, where the
/// reading's view is another) with their changes within w ticks of each other merged (`debounce`, w 2 to
/// `DIVIDED_DEBOUNCE`, no wider than either level's median run in the reading's view, so that the line's own runs
/// stay): a bounce at an edge or a crosstalk pulse of a tick splits a divided line's runs, a tenth of its edges
/// bounced taking the share under 0.9, and a view's cleaning moves its edges by as much (rust plan notes §80: divclk
/// with bounces read as an LED string, a UART, SD's CMD). Never the line as captured as it is: another line's
/// crosstalk, pulses of a tick at its clock's edges, makes a pulse train of a real data line (mixed-396 with
/// crosstalk, an I2C's SDA). None of these takes anything from data, whose runs are a bit or more.
pub fn divided(edges: &[i64], unit: f64, raw: Option<&[i64]>) -> f64 {
    if unit.is_nan() || unit <= 0.0 || edges.len() < 9 {
        return 1.0;
    }
    let mut share = one_length(edges, unit);
    let d: Vec<f64> = edges.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
    let lv = |level: usize| median(&d.iter().skip(level).step_by(2).copied().collect::<Vec<_>>());
    let widest = DIVIDED_DEBOUNCE.min(lv(0).min(lv(1)) as i64);
    for e in std::iter::once(edges).chain(raw) {
        for w in 2..=widest {
            let m = debounce(e, w);
            if m.len() >= 9 {
                share = share.max(one_length(&m, unit));
            }
        }
    }
    if share <= 0.9 {
        1.0
    } else {
        (1.0 - (share - 0.9) / 0.1).max(0.05)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn a_divided_clock_runs_in_one_length() {
        // the clock (a bit of 10 ticks) / 4, a sample either way; a pulse train of 1 high in 3; data of its own lengths
        let quarter: Vec<i64> = (1..64).map(|i| i * 20 + (i % 3) - 1).collect();
        let pulses: Vec<i64> = (0..64)
            .map(|i| (i / 2) * 30 + if i % 2 == 0 { 0 } else { 10 })
            .collect();
        assert_eq!(divided(&quarter, 10.0, None), 0.05);
        assert_eq!(divided(&pulses, 10.0, None), 0.05);
        let bits: Vec<u8> = [0x2Bu8, 0xA0, 0x14, 0x77, 0x12, 0x34, 0x56, 0x78]
            .iter()
            .flat_map(|b| (0..8).map(move |k| (b >> k) & 1))
            .collect();
        let data: Vec<i64> = (1..bits.len())
            .filter(|&i| bits[i] != bits[i - 1])
            .map(|i| i as i64 * 10)
            .collect();
        assert_eq!(divided(&data, 10.0, None), 1.0);
        assert_eq!(divided(&[0, 10, 20, 30], 10.0, None), 1.0);
    }

    #[test]
    fn an_edge_that_rings_is_told_from_a_fast_clock_s_burst() {
        let rung: Vec<i64> = (0..40).flat_map(|k| [k * 100, k * 100 + 4, k * 100 + 8]).collect();
        let bursts: Vec<i64> = (0..40).flat_map(|b| (0..16).map(move |k| b * 200 + k * 4)).collect();
        let plain: Vec<i64> = (0..40).map(|k| k * 100).collect();
        assert_eq!(ringing(&rung, 1, 200e6), 12);
        assert_eq!(ringing_out(&rung, 12), plain);
        for e in [&bursts, &plain, &bursts[..15].to_vec(), &vec![]] {
            assert_eq!(ringing(e, 1, 200e6), 0);
        }
        // slower, only as long as an edge rings (60 ns: 6 ticks of 10 ns, so 5)
        assert_eq!(ringing(&rung, 1, 100e6), 5);
    }

    /// A bounce after one edge in `every`: the line back for a tick, a tick after the edge.
    pub(crate) fn bounced(e: &[i64], every: usize, at: usize) -> Vec<i64> {
        let mut out: Vec<i64> = e.to_vec();
        for &x in e.iter().skip(at).step_by(every) {
            out.extend([x + 1, x + 2]);
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    #[test]
    fn a_bounced_divided_clock_runs_in_one_length() {
        // a bounce at a tenth of the edges takes the share of one length under 0.9; merged, the line is the clock
        // divided as before, and data bounced the same stays data (rust plan notes §80; Python's the same test)
        let quarter: Vec<i64> = (1..1000).map(|i| i * 20).collect();
        let bq = bounced(&quarter, 10, 3);
        assert!(one_length(&bq, 10.0) < 0.9);
        assert!(divided(&bq, 10.0, None) < 0.2);
        let mut x = 80u64;
        let bits: Vec<u8> = (0..2000)
            .map(|_| {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                (x & 1) as u8
            })
            .collect();
        let data: Vec<i64> = (1..bits.len())
            .filter(|&i| bits[i] != bits[i - 1])
            .map(|i| i as i64 * 10)
            .collect();
        assert_eq!(divided(&bounced(&data, 10, 3), 10.0, None), 1.0);
        // as captured, where the reading's view moved the edges: the better of the two
        let moved: Vec<i64> = quarter
            .iter()
            .enumerate()
            .map(|(i, &e)| e + (i % 3) as i64 * 3)
            .collect();
        assert_eq!(divided(&moved, 10.0, None), 1.0);
        assert!(divided(&moved, 10.0, Some(&bq)) < 0.2);
    }

    #[test]
    fn gated_and_pulses() {
        assert_eq!(gated(&[0, 10, 11, 20, 21, 22, 40], 4.0), vec![0, 22, 40]);
        assert_eq!(shortest_first(&[0, 10, 11, 20], 3), vec![0, 20]);
        assert_eq!(shortest_first(&[0, 10, 11, 12, 20], 2), vec![0, 12, 20]);
        assert_eq!(deglitch(&[0, 1, 10, 20, 21, 22], 3), vec![10, 22]);
        assert_eq!(debounce(&[0, 1, 2, 10, 20, 21], 4), vec![0, 10]);
        // a change ringing on to its next one 10 ticks on: chained it is lost, from its first change it is kept
        let e = [0, 3, 5, 10, 13, 15];
        assert_eq!(debounce(&e, 7), Vec::<i64>::new());
        assert_eq!(settled(&e, 7), vec![0, 10]);
    }

    #[test]
    fn runs_and_chain() {
        let e = [3, 5];
        let (s, l, v) = runs(&Channel::new("A", 1, &e), 10);
        assert_eq!((s, l, v), (vec![0, 3, 5], vec![3, 2, 5], vec![1, 0, 1]));
        assert_eq!(chain(&[0.0, 1.0, 5.0, 6.0], &[4.0, 5.0, 9.0, 10.0]), vec![0, 2]);
        assert_eq!(quantile(&[1.0, 2.0, 3.0, 4.0], 0.5), 2.5);
        assert!(median(&[]).is_nan());
        let some = [7.0, 1.0, 3.0, 3.0, 9.0, 2.0, 3.0, 8.0, 0.5];
        for n in 1..=some.len() {
            let mut sorted = some[..n].to_vec();
            sorted.sort_by(f64::total_cmp);
            assert_eq!(median(&some[..n]), quantile(&sorted, 0.5), "of {n}");
        }
        let (at, mut along) = ([10, 20, 20, 30], Along::new(&[10, 20, 20, 30]));
        for v in [5, 20, 21, 40, 10, 11, 30, 0] {
            assert_eq!(along.below(v), at.partition_point(|&e| e < v), "before {v}");
        }
    }

    /// `shortest_first_middle` as it is told: the widths in turn, a pass over every change for each.
    fn width_by_width(edges: &[i64], k: i64, middle: bool) -> Vec<i64> {
        let mut e = edges.to_vec();
        // the widths in turn from the shortest, skipping those no run has (a removal joins runs into a longer one, never a
        // shorter: the same as every width from 1, and a k of hundreds of samples costs only the widths there are)
        let mut w = 0;
        while e.len() > 1 {
            let Some(next) = e.windows(2).map(|p| p[1] - p[0]).filter(|&d| d > w && d < k).min() else {
                break;
            };
            w = next;
            loop {
                if e.len() < 2 {
                    break;
                }
                let idx: Vec<usize> = (0..e.len() - 1).filter(|&i| e[i + 1] - e[i] == w).collect();
                if idx.is_empty() {
                    break;
                }
                let mut drop = vec![false; e.len()];
                // each run's place in its group of touching runs, and the group's size
                let mut pos = vec![0usize; idx.len()];
                for j in 1..idx.len() {
                    if idx[j - 1] + 1 == idx[j] {
                        pos[j] = pos[j - 1] + 1;
                    }
                }
                let mut size = vec![0usize; idx.len()];
                for j in (0..idx.len()).rev() {
                    size[j] = if j + 1 < idx.len() && pos[j + 1] == pos[j] + 1 {
                        size[j + 1]
                    } else {
                        pos[j] + 1
                    };
                }
                for (j, &i) in idx.iter().enumerate() {
                    let keep = if middle && size[j] == 3 {
                        pos[j] == 1
                    } else {
                        pos[j].is_multiple_of(2)
                    };
                    if keep {
                        drop[i] = true;
                        drop[i + 1] = true;
                    }
                }
                e = e.iter().zip(&drop).filter(|&(_, &d)| !d).map(|(&x, _)| x).collect();
            }
        }
        e
    }

    #[test]
    fn short_runs_go_as_a_pass_for_each_width_takes_them() {
        let mut x = 0x9e37_79b9_7f4a_7c15u64;
        let mut some = |n: u64| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x % n
        };
        for case in 0..3000 {
            let (n, widest) = (some(60) as usize, 1 + some(14));
            // (runs of nothing too: two changes at one tick)
            let least = u64::from(case % 3 > 0);
            let mut t = 0;
            let e: Vec<i64> = (0..n)
                .map(|_| {
                    t += (least + some(widest)) as i64;
                    t
                })
                .collect();
            let k = some(20) as i64;
            for middle in [false, true] {
                let (is, was) = (shortest_first_middle(&e, k, middle), width_by_width(&e, k, middle));
                assert_eq!(is, was, "{e:?} under {k}, middle {middle}");
            }
        }
    }
}
