//! How a line keeps to a clock as its data (the idea of Python's `survey.pair_relation`, measured more simply): its
//! changes inside the clock's periods gather at one phase of them (or two: a line both ends drive), and it changes
//! about once a period. A UART line beside a clock changes at any phase.

use crate::view::{Channel, View};

pub const DATA_PER_PERIOD: usize = 4;
pub const DATA_DENSE: f64 = 1.5;
pub const DATA_DENSE_SPREAD: f64 = 0.9;
pub const DATA_FASTER: f64 = 0.25;
pub const DATA_DENSE_PERIODS: usize = 16;
pub const RING: i64 = 3;

/// The clock's period around a tick: the shorter of the lower quartiles of the 8 intervals of `ticks` before the one
/// it falls in and the 8 after (`kernels.local_period`). `iv`: the intervals of `ticks`.
fn local_period(ticks: &[i64], iv: &[f64], at: i64) -> f64 {
    if iv.is_empty() {
        return 0.0;
    }
    let j = ticks.partition_point(|&t| t <= at) as isize - 1;
    let q = |a: isize, b: isize| -> f64 {
        let (a, b) = (a.max(0) as usize, (b.max(0) as usize).min(iv.len()));
        if a >= b {
            return f64::INFINITY;
        }
        let mut v = iv[a..b].to_vec();
        v.sort_by(|x, y| x.partial_cmp(y).unwrap());
        crate::kernels::quantile(&v, 0.25)
    };
    let p = q(j - 8, j.max(0)).min(q(j + 1, j + 9));
    if p.is_finite() {
        p
    } else {
        iv.iter().copied().fold(f64::INFINITY, f64::min)
    }
}

/// Pulses shorter than `k` taken out where the clock's period around is 3 k or more (`kernels.deglitch_slow`): a
/// reflection ringing at the clock's edges, crosstalk from it, where no bit is that short.
pub fn spikes_out_where_slow(e: &[i64], k: i64, clock_rises: &[i64]) -> Vec<i64> {
    if e.len() < 2 {
        return e.to_vec();
    }
    let iv: Vec<f64> = clock_rises.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
    let mut allow = vec![false; e.len()];
    for i in 1..e.len() {
        if e[i] - e[i - 1] < k {
            allow[i] = local_period(clock_rises, &iv, e[i]) >= 3.0 * k as f64;
        }
    }
    crate::kernels::deglitch_allow(e, k, Some(&allow))
}

/// The edges of a clock after which it is at `level`.
pub fn edges_to(ch: &Channel, level: u8) -> Vec<i64> {
    ch.edges
        .iter()
        .enumerate()
        .filter(|&(k, _)| ch.initial ^ (((k + 1) & 1) as u8) == level)
        .map(|(_, &x)| x)
        .collect()
}

/// The phase of each x in its surrounding ref interval, gathered (`kernels.relative_phase_concentration`).
pub fn phase_concentration(x: &[i64], r: &[i64]) -> f64 {
    if r.len() < 3 || x.len() < 2 {
        return 0.0;
    }
    let iv: Vec<f64> = r.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
    let (mut c1, mut s1, mut c2, mut s2, mut n) = (0.0, 0.0, 0.0, 0.0, 0usize);
    for &v in x {
        let j = r.partition_point(|&e| e <= v);
        if j == 0 || j >= r.len() {
            continue;
        }
        let k = j - 1;
        let prev = if k > 0 { iv[k - 1] } else { f64::INFINITY };
        let nxt = if k + 1 < iv.len() { iv[k + 1] } else { f64::INFINITY };
        if iv[k] > 3.0 * prev.min(nxt) {
            continue; // a gap
        }
        let ph = 2.0 * std::f64::consts::PI * (v - r[k]) as f64 / iv[k];
        let (s, c) = ph.sin_cos();
        c1 += c;
        s1 += s;
        c2 += c * c - s * s;
        s2 += 2.0 * c * s;
        n += 1;
    }
    if n < 2 {
        return 0.0;
    }
    let n = n as f64;
    ((c1 / n).hypot(s1 / n)).max((c2 / n).hypot(s2 / n))
}

/// How the line keeps to the clock as data, 0..1: the gathering of its changes at the clock's rises or falls, none
/// for a line crowding a period with its changes (another, faster line) or changing in most periods more than once
/// or twice (a pulse train of its own).
pub fn keeping(line: &[i64], clock: &Channel) -> f64 {
    let rise = edges_to(clock, 1);
    let fall = edges_to(clock, 0);
    // as the line settles: ringing and crosstalk at the clock's edges taken out where the clock is slow
    let settled = spikes_out_where_slow(&spikes_out_where_slow(line, RING, &rise), 2, &rise);
    let line: &[i64] = &settled;
    if rise.len() < 3 || line.len() < 2 {
        return 0.0;
    }
    let per_len: Vec<f64> = rise.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
    let med = crate::kernels::median(&per_len);
    // changes in each period of the clock's own length
    let mut per = vec![0usize; rise.len() + 1];
    let mut inside = 0usize;
    for &v in line {
        let j = rise.partition_point(|&e| e < v);
        if j > 0 && j < rise.len() && per_len[j - 1] <= 2.0 * med {
            per[j] += 1;
            inside += 1;
        }
    }
    if inside == 0 {
        return 0.0;
    }
    let crowded = per.iter().filter(|&&p| p > DATA_PER_PERIOD).sum::<usize>() as f64 / line.len() as f64;
    if busier(&per[..rise.len()], &per_len, med) {
        return 0.0;
    }
    // only the changes inside the clock's periods count, weighed by their share of the line's (a line changing
    // mostly where the clock rests is no data of it) and by how many they are (a few gather by chance)
    let within: Vec<i64> = line
        .iter()
        .copied()
        .filter(|&v| {
            let j = rise.partition_point(|&e| e < v);
            j > 0 && j < rise.len() && per_len[j - 1] <= 2.0 * med
        })
        .collect();
    let co = inside as f64 / line.len() as f64;
    let quantity = 1.0 - (-(inside as f64) / 8.0).exp();
    let pr = phase_concentration(&within, &rise);
    let pf = phase_concentration(&within, &fall);
    co * quantity * pr.max(pf) * (1.0 - crowded)
}

/// Of a line's changes in each of the clock's periods (`per`, those of the period's own length counted), whether it
/// changes in most periods more than once or twice (a pulse train of its own) or three times or more in many (a
/// faster line): no data of the clock (`keeping`'s, Python's survey `pair_relation`).
fn busier(per: &[usize], per_len: &[f64], med: f64) -> bool {
    let active: Vec<usize> = per.iter().copied().filter(|&p| p > 0).collect();
    let periods = per_len.iter().filter(|&&p| p <= 2.0 * med).count();
    if active.len() < DATA_DENSE_PERIODS {
        return false;
    }
    let mean = active.iter().sum::<usize>() as f64 / active.len() as f64;
    let faster = active.iter().filter(|&&p| p >= 3).count() as f64 / active.len() as f64;
    (mean > DATA_DENSE && active.len() as f64 >= DATA_DENSE_SPREAD * periods as f64) || faster >= DATA_FASTER
}

/// Whether a line as captured (settled as `keeping` settles it) is busier than the clock's data: a pulse train of its
/// own or a faster line (`busier`). A view settled for the clock's period takes a faster line's pulses out, and what
/// is left of it there keeps to the clock as data by chance (rust plan notes §79: a counter's bit beside a slower
/// one, read as I2S's SD); Python asks it of the line as captured (the survey's pairs).
pub fn busier_line(line: &[i64], clock: &Channel) -> bool {
    let rise = edges_to(clock, 1);
    let settled = spikes_out_where_slow(&spikes_out_where_slow(line, RING, &rise), 2, &rise);
    if rise.len() < 3 || settled.len() < 2 {
        return false;
    }
    let per_len: Vec<f64> = rise.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
    let med = crate::kernels::median(&per_len);
    let mut per = vec![0usize; rise.len()];
    for &v in &settled {
        let j = rise.partition_point(|&e| e < v);
        if j > 0 && j < rise.len() && per_len[j - 1] <= 2.0 * med {
            per[j] += 1;
        }
    }
    busier(&per, &per_len, med)
}

/// A clock of uneven halves: this share of each level's runs or more ...
const UNEVEN_SHARE: f64 = 0.75;
/// ... within this share of that level's middle one.
const UNEVEN_OFF: f64 = 0.25;

/// Half a clock's period, `run` the middle one of its runs: that, but for a clock high (or low) for a small part of its
/// period, as a program that sets the pin makes it - its highs of one length, its lows of another, the middle one of
/// all either - where it is half the middle time from one change to the next but one. (A clock whose edges ring has
/// short runs at both levels, between its long ones: no such clock, its ringing is for the views that take it out.)
pub fn half_period(clock: &[i64], run: f64) -> f64 {
    let runs: Vec<f64> = clock.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
    if runs.len() < 2 {
        return run;
    }
    let steady = |level: usize| {
        let of: Vec<f64> = runs.iter().skip(level).step_by(2).copied().collect();
        let m = crate::kernels::median(&of);
        let near = of
            .iter()
            .filter(|&&x| (x - m).abs() <= (m * UNEVEN_OFF).max(1.0))
            .count();
        near as f64 >= UNEVEN_SHARE * of.len() as f64
    };
    let two: Vec<f64> = clock.windows(3).map(|w| (w[2] - w[0]) as f64).collect();
    let half = crate::kernels::median(&two) / 2.0;
    if (0.5 * half..=1.5 * half).contains(&run) || !(steady(0) && steady(1)) {
        run
    } else {
        half
    }
}

/// Another line (none of `pins`) changes between the frames (`spans`: their (start, end) in ticks) and in none of them:
/// a chip select, the frames an SPI's.
pub fn selected(view: &View, spans: &[(i64, i64)], pins: [&str; 2]) -> bool {
    view.channels.iter().filter(|c| !pins.contains(&c.name)).any(|c| {
        let at = |t: i64| c.edges.partition_point(|&x| x < t);
        let n: Vec<(usize, usize)> = spans.iter().map(|&(s, e)| (at(s), at(e))).collect();
        let between = n.windows(2).filter(|w| w[1].0 > w[0].1).count();
        n.iter().all(|x| x.0 == x.1) && between * 2 + 1 >= n.len()
    })
}

/// A clock's bursts: its edges split where a gap is over 4 times half its period; (first edge, last edge).
pub fn bursts(clock: &[i64]) -> Vec<(i64, i64)> {
    if clock.len() < 2 {
        return vec![];
    }
    let gaps: Vec<f64> = clock.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
    let m = half_period(clock, crate::kernels::median(&gaps));
    let mut out = vec![];
    let mut a = clock[0];
    for i in 0..gaps.len() {
        if gaps[i] > 4.0 * m {
            out.push((a, clock[i]));
            a = clock[i + 1];
        }
    }
    out.push((a, clock[clock.len() - 1]));
    out
}

/// Of the line's whole windows away from its idle level, the share holding one of the clock's bursts snugly (the
/// margins before and after it together no longer than the burst; `staged._tight_windows`): a select's windows, no
/// UART's.
pub fn tight_windows(line: &Channel, idle: u8, clock: &[i64], period: f64) -> f64 {
    let e = line.edges;
    if e.len() < 3 {
        return 0.0;
    }
    let mut ws = vec![];
    for i in 0..e.len() - 1 {
        let after = line.initial ^ (((i + 1) & 1) as u8);
        if after != idle && (e[i + 1] - e[i]) as f64 >= period {
            ws.push((e[i], e[i + 1]));
        }
    }
    if ws.len() < 2 {
        return 0.0;
    }
    let starts: Vec<i64> = ws.iter().map(|w| w.0).collect();
    let mut held = std::collections::BTreeSet::new();
    for (bs, be) in bursts(clock) {
        let j = starts.partition_point(|&x| x as f64 <= bs as f64 + period) as isize - 1;
        if j < 0 {
            continue;
        }
        let (a, b) = ws[j as usize];
        if (be as f64 - period) <= b as f64 && (bs - a).max(0) + (b - be).max(0) <= be - bs {
            held.insert(j);
        }
    }
    held.len() as f64 / ws.len() as f64
}

pub const SPIKE_IDLE: f64 = 4.0; // a clock's run this many times its median or longer: idle (a pulse between two: a spike)
pub const BURST_GAP: f64 = 3.0; // an interval of the clock's rises over this many times both neighbours: a gap
pub const GATE: f64 = 4.0; // a line's changes closer than a quarter of the clock's period are one, in its gated view
pub const GATE_KEEPS: usize = 3; // a line keeping under a third of its changes through the gate: measured without it

/// A clock's rises and each burst's (start, end).
type Bursts = (Vec<i64>, Vec<(i64, i64)>);

/// A clock's rises and bursts, as Python's `survey.clock_info` has them: the rises with the clock's spikes in its
/// idle taken out (a run of a sample between two of SPIKE_IDLE times its median run or longer), split where an
/// interval is over BURST_GAP times both neighbours (`kernels.burst_split`), each burst widened by half the interval
/// at each end. None under 4 rises.
fn clock_bursts(clock: &Channel) -> Option<Bursts> {
    let e = clock.edges;
    let rising = |e: &[i64]| -> Vec<i64> {
        e.iter()
            .enumerate()
            .filter(|&(k, _)| clock.initial ^ (((k + 1) & 1) as u8) == 1)
            .map(|(_, &x)| x)
            .collect()
    };
    let mut r = rising(e);
    if r.len() < 4 {
        return None;
    }
    if e.len() > 4 {
        let runs: Vec<f64> = e.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
        let med = crate::kernels::median(&runs);
        let idle: Vec<bool> = runs.iter().map(|&x| x >= SPIKE_IDLE * med).collect();
        let spike: Vec<usize> = (1..runs.len().saturating_sub(1))
            .filter(|&i| runs[i] <= 1.0 && idle[i - 1] && idle[i + 1])
            .collect();
        if !spike.is_empty() {
            let mut drop = vec![false; e.len()];
            for &k in &spike {
                drop[k] = true;
                drop[k + 1] = true;
            }
            let d: Vec<i64> = e.iter().zip(&drop).filter(|(_, x)| !**x).map(|(&v, _)| v).collect();
            let rd = rising(&d);
            if rd.len() >= 4 {
                r = rd;
            }
        }
    }
    let iv: Vec<f64> = r.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
    let mut starts = vec![0usize];
    for i in 0..iv.len() {
        let prev = if i > 0 { iv[i - 1] } else { f64::INFINITY };
        let nxt = if i + 1 < iv.len() { iv[i + 1] } else { f64::INFINITY };
        if iv[i] > BURST_GAP * prev.min(nxt) {
            starts.push(i + 1);
        }
    }
    let bursts = starts
        .iter()
        .enumerate()
        .map(|(q, &s)| {
            let end = starts.get(q + 1).map_or(r.len() - 1, |&n| n - 1);
            let m0 = if s < iv.len() { iv[s] } else { iv[iv.len() - 1] } / 2.0;
            let m1 = if end > 0 { iv[end - 1] } else { iv[0] } / 2.0;
            // (as the windows Python takes them: the bounds truncated to ticks)
            ((r[s] as f64 - m0) as i64, (r[end] as f64 + m1) as i64)
        })
        .collect();
    Some((r, bursts))
}

/// How a line keeps to a clock as its data, as Python's `survey.pair_relation` scores it (`data_score`): the share of
/// the line's changes (as it settles: ringing and crosstalk at a slow clock's edges out) inside the clock's bursts,
/// the gathering of those at one phase of the clock's rises or falls (none for changes crowding a period, a pulse
/// train of its own or a faster line), and their number (a few gather by chance). (`keeping` is SPI's and the
/// clocked groups' own measure of the same, simpler.)
pub fn pair_data(line: &[i64], clock: &Channel) -> f64 {
    let Some((_, bursts)) = clock_bursts(clock) else {
        return 0.0;
    };
    let rise = edges_to(clock, 1);
    let fall = edges_to(clock, 0);
    let de = spikes_out_where_slow(&spikes_out_where_slow(line, RING, &rise), 2, &rise);
    if de.is_empty() {
        return 0.0;
    }
    let starts: Vec<i64> = bursts.iter().map(|b| b.0).collect();
    let di: Vec<i64> = de
        .iter()
        .copied()
        .filter(|&x| {
            let k = starts.partition_point(|&s| s <= x);
            k > 0 && x < bursts[k - 1].1
        })
        .collect();
    let (mut pr, mut pf) = if di.len() >= 2 && rise.len() > 2 {
        (phase_concentration(&di, &rise), phase_concentration(&di, &fall))
    } else {
        (0.0, 0.0)
    };
    if !di.is_empty() && rise.len() > 2 {
        let per_len: Vec<f64> = rise.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
        let med = crate::kernels::median(&per_len);
        let mut per = vec![0usize; rise.len() + 1];
        for &x in &di {
            let j = rise.partition_point(|&e| e < x);
            if j > 0 && j < rise.len() && per_len[j - 1] <= 2.0 * med {
                per[j] += 1;
            }
        }
        let crowded = per.iter().filter(|&&p| p > DATA_PER_PERIOD).sum::<usize>() as f64 / di.len() as f64;
        pr *= 1.0 - crowded;
        pf *= 1.0 - crowded;
        let active: Vec<usize> = per[..rise.len()].iter().copied().filter(|&p| p > 0).collect();
        let periods = per_len.iter().filter(|&&p| p <= 2.0 * med).count();
        if active.len() >= DATA_DENSE_PERIODS {
            let mean = active.iter().sum::<usize>() as f64 / active.len() as f64;
            let faster = active.iter().filter(|&&p| p >= 3).count() as f64 / active.len() as f64;
            if (mean > DATA_DENSE && active.len() as f64 >= DATA_DENSE_SPREAD * periods as f64) || faster >= DATA_FASTER
            {
                pr = 0.0;
                pf = 0.0;
            }
        }
    }
    let co = di.len() as f64 / de.len() as f64;
    let quantity = 1.0 - (-(di.len() as f64) / 8.0).exp();
    co * pr.max(pf) * quantity
}

/// `pair_data` on the lines as they are and on the clock's gated view (every line's changes closer than a quarter of
/// the clock's period merged: a bounce's, a spike's), the better (Python's `survey.better_relation` for the line as
/// data): the gated view only where it changes a line, the clock has 8 changes or more in it, and the line keeps a
/// third of its changes through it or more (those of a couple of ticks aside). A clock too fast for a quarter of its
/// period to reach two ticks is measured as it is.
pub fn pair_data_better(line: &[i64], clock: &Channel) -> f64 {
    let raw = pair_data(line, clock);
    let Some((r, _)) = clock_bursts(clock) else {
        return raw;
    };
    let iv: Vec<f64> = r.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
    let w = crate::kernels::median(&iv) / GATE;
    if w < 2.0 {
        return raw;
    }
    let (gc, gd) = (crate::kernels::gated(clock.edges, w), crate::kernels::gated(line, w));
    if gc.len() < 8 || (gc.len() == clock.edges.len() && gd.len() == line.len()) {
        return raw;
    }
    let vc = Channel::new(clock.name, clock.initial, &gc);
    if clock_bursts(&vc).is_none() || gd.len() * GATE_KEEPS < crate::kernels::gated(line, 3.0).len() {
        return raw;
    }
    raw.max(pair_data(&gd, &vc))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_a_period_of_uneven_halves_and_not_of_ringing() {
        // high 10 of 100 samples; halves of 100 whose every edge goes back and forth once more, 4 samples each
        let thin: Vec<i64> = (0..40).flat_map(|k| [k * 100, k * 100 + 10]).collect();
        let rings: Vec<i64> = (0..40).flat_map(|k| [k * 100, k * 100 + 4, k * 100 + 8]).collect();
        assert_eq!(half_period(&thin, 10.0), 50.0);
        assert_eq!(half_period(&thin, 90.0), 50.0);
        assert_eq!(half_period(&rings, 4.0), 4.0);
    }

    #[test]
    fn data_keeps_and_a_uart_does_not() {
        // a clock of period 10, a data line changing at some of its falls, a line at its own pace
        let clk: Vec<i64> = (1..400).map(|i| i * 5).collect();
        let data: Vec<i64> = (1..195)
            .filter(|i| i % 4 == 1 || i % 7 == 2)
            .map(|i| i * 10 + 5)
            .collect();
        let lone: Vec<i64> = (1..120).map(|i| i * 17 + (i * i) % 13).collect();
        let c = Channel::new("C", 0, &clk);
        assert!(keeping(&data, &c) > 0.9, "{}", keeping(&data, &c));
        assert!(keeping(&lone, &c) < 0.3, "{}", keeping(&lone, &c));
        // and as Python's survey scores the pair (pair_data: DATA_PAIR 0.3 groups them)
        assert!(pair_data_better(&data, &c) > 0.9, "{}", pair_data_better(&data, &c));
        assert!(pair_data_better(&lone, &c) < 0.3, "{}", pair_data_better(&lone, &c));
    }
}
