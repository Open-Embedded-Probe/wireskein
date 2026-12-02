//! Where a clocked bus's width views may take a pulse out: only where the clock around is slow enough for the width
//! (Python's `staged._slow_at`, with `views.noise_runs` and `views.broken_runs`). A capture whose clock changes speed
//! (a bus at 100 kHz and at 1 MHz in one capture taken at 5 MS/s) keeps its fast clock's runs of two or three samples,
//! which a width of 4 taken over the whole capture takes out with the clock.

pub const BOUNCE_TICKS: i64 = 4; // a bounce: pulses under this many ticks, within as many of an edge (views.BOUNCE_TICKS)
pub const SLOW_PERIODS: f64 = 4.0; // a clock this many times k a period or more: slow enough to filter pulses of k
pub const NOISY_RUNS: f64 = 0.12; // a clock's runs around this share a noise's at least: its periods from it cleaned
pub const NOISY_WINDOW: usize = 64; // runs each side of an edge, for that share
pub const NOISY_WIDE: usize = 2048; // runs each side, for the share of runs breaking the clock's period
const BROKEN_OFF: f64 = 0.25;
const BROKEN_MEDIAN: usize = 33;

/// numpy's percentile (linear) of a short row, to the bit (its `_lerp`).
fn percentile_row(v: &[f64], q: f64) -> f64 {
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let m = s.len();
    let pos = q / 100.0 * (m - 1) as f64;
    let lo = pos.floor() as usize;
    let hi = (lo + 1).min(m - 1);
    let t = pos - lo as f64;
    let (a, b) = (s[lo], s[hi]);
    let d = b - a;
    if t >= 0.5 { b - d * (1.0 - t) } else { a + d * t }
}

/// The clock's period around each tick of `at`: the shorter of the `q` percentiles of the 8 intervals of `ticks`
/// before the one it falls in and the 8 after (`kernels.local_period`).
pub fn local_period_q(ticks: &[i64], at: &[i64], q: f64) -> Vec<f64> {
    if ticks.len() < 2 || at.is_empty() {
        return vec![0.0; at.len()];
    }
    let n = ticks.len() - 1;
    let m = 8.min(n);
    let iv = |j0: usize| -> f64 {
        let row: Vec<f64> = (j0..j0 + m).map(|k| (ticks[k + 1] - ticks[k]) as f64).collect();
        percentile_row(&row, q)
    };
    let mut memo: std::collections::HashMap<isize, f64> = std::collections::HashMap::new();
    at.iter()
        .map(|&t| {
            let j = ticks.partition_point(|&x| x <= t) as isize - 1;
            *memo.entry(j).or_insert_with(|| {
                let a = (j - m as isize).clamp(0, (n - m) as isize) as usize;
                let b = (j + 1).clamp(0, (n - m) as isize) as usize;
                iv(a).min(iv(b))
            })
        })
        .collect()
}

/// The running count (from 0, one per run) of a clock's runs shorter than `short` beside one of 2 x `short` or
/// longer: a noise's (`views.noise_runs`).
pub fn noise_runs(clock: &[i64], short: i64) -> Vec<usize> {
    let runs: Vec<i64> = clock.windows(2).map(|w| w[1] - w[0]).collect();
    let long: Vec<bool> = runs.iter().map(|&r| r >= 2 * short).collect();
    let mut out = Vec::with_capacity(runs.len() + 1);
    out.push(0);
    let mut c = 0;
    for i in 0..runs.len() {
        let beside = (i > 0 && long[i - 1]) || (i + 1 < runs.len() && long[i + 1]);
        c += (runs[i] < short && beside) as usize;
        out.push(c);
    }
    out
}

fn median_of(v: &[f64]) -> f64 {
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let n = s.len();
    if n % 2 == 1 {
        s[n / 2]
    } else {
        (s[n / 2 - 1] + s[n / 2]) / 2.0
    }
}

/// The running count (from 0, one per run) of the clock's runs shorter than `short` that break its period: both
/// periods through one off the median of the periods around by a quarter, and not like the same period both before
/// and after (`views.broken_runs`).
pub fn broken_runs(clock: &[i64], short: i64) -> Vec<usize> {
    let runs: Vec<i64> = clock.windows(2).map(|w| w[1] - w[0]).collect();
    let per: Vec<f64> = clock.windows(3).map(|w| (w[2] - w[0]) as f64).collect();
    let w = BROKEN_MEDIAN;
    let mid: Vec<f64> = if per.len() >= w {
        let rolled: Vec<f64> = per.windows(w).map(median_of).collect();
        let (first, last) = (rolled[0], *rolled.last().unwrap());
        std::iter::repeat_n(first, w / 2)
            .chain(rolled)
            .chain(std::iter::repeat_n(last, w / 2))
            .collect()
    } else {
        let m = if per.is_empty() { 0.0 } else { median_of(&per) };
        vec![m; per.len()]
    };
    let at = |i: isize| -> f64 {
        if i < 0 || i as usize >= per.len() {
            f64::NAN
        } else {
            per[i as usize]
        }
    };
    let o: Vec<bool> = (0..per.len())
        .map(|i| {
            let p = per[i];
            let same =
                (p - at(i as isize - 2)).abs() <= BROKEN_OFF * p && (p - at(i as isize + 2)).abs() <= BROKEN_OFF * p;
            (p - mid[i]).abs() > BROKEN_OFF * mid[i] && !same
        })
        .collect();
    let mut broken = vec![false; runs.len()];
    for i in 1..runs.len().saturating_sub(1) {
        broken[i] = o[i - 1] && o[i];
    }
    let mut out = Vec::with_capacity(runs.len() + 1);
    out.push(0);
    let mut c = 0;
    for i in 0..runs.len() {
        c += (runs[i] < short && broken[i]) as usize;
        out.push(c);
    }
    out
}

/// The clock's changes as they are, its rises, and its noise's running counts: what every width shares.
pub struct Clock {
    pub raw: Vec<i64>,
    pub raw_rises: Vec<i64>,
    pub noise: Vec<usize>,
    pub broken: Vec<usize>,
}

impl Clock {
    pub fn new(edges: &[i64], initial: u8) -> Clock {
        Clock {
            raw: edges.to_vec(),
            raw_rises: rises(edges, initial),
            noise: noise_runs(edges, BOUNCE_TICKS),
            broken: broken_runs(edges, BOUNCE_TICKS),
        }
    }
}

/// The changes after which a line is high.
pub fn rises(e: &[i64], initial: u8) -> Vec<i64> {
    e.iter()
        .enumerate()
        .filter(|&(i, _)| initial ^ (((i + 1) & 1) as u8) == 1)
        .map(|(_, &x)| x)
        .collect()
}

/// Per change of `edges`, whether the clock around it is slow enough to take pulses of `k` out (its period 4 k or
/// more, the median of the periods before and after): the clock cleaned of pulses of `k` (`rises`: its rises) where
/// NOISY_RUNS of its runs around are a noise's, the clock as it is elsewhere (`staged._slow_at`).
pub fn slow_at(edges: &[i64], k: i64, rises: &[i64], clock: &Clock) -> Vec<bool> {
    slow_at_periods(edges, k, rises, clock, SLOW_PERIODS)
}

/// `slow_at` with the clock's period at least `periods` times `k`.
pub fn slow_at_periods(edges: &[i64], k: i64, rises: &[i64], clock: &Clock, periods: f64) -> Vec<bool> {
    let mut allow = vec![false; edges.len()];
    let near: Vec<usize> = (1..edges.len()).filter(|&i| edges[i] - edges[i - 1] < k).collect();
    if near.is_empty() {
        return allow;
    }
    let t: Vec<i64> = near.iter().map(|&i| edges[i]).collect();
    let want = periods * k as f64;
    let clean = local_period_q(rises, &t, 50.0);
    let as_is = if clock.raw.len() > 2 {
        local_period_q(&clock.raw_rises, &t, 50.0)
    } else {
        vec![]
    };
    for (j, &i) in near.iter().enumerate() {
        let mut slow = clean[j] >= want;
        if clock.raw.len() > 2 {
            let n = clock.raw.len();
            let c = clock.raw.partition_point(|&x| x < t[j]);
            let (a, b) = (c.saturating_sub(NOISY_WINDOW), (c + NOISY_WINDOW).min(n - 1));
            let mut noisy =
                (clock.noise[b] - clock.noise[a]) as f64 >= NOISY_RUNS * (b.saturating_sub(a)).max(1) as f64;
            let (a, b) = (c.saturating_sub(NOISY_WIDE), (c + NOISY_WIDE).min(n - 1));
            noisy |= (clock.broken[b] - clock.broken[a]) as f64 >= NOISY_RUNS * (b.saturating_sub(a)).max(1) as f64;
            if !noisy {
                slow = as_is[j] >= want;
            }
        }
        allow[i] = slow;
    }
    allow
}

/// Pulses shorter than `k` taken out of `edges` where the clock around is slow enough for them (`slow_at`), the clock
/// cleaned of them first (its rises for the period where its runs are a noise's).
pub fn spikes_out_where_slow(edges: &[i64], k: i64, clock: &Clock, clock_initial: u8) -> Vec<i64> {
    let ce = crate::kernels::deglitch(&clock.raw, k);
    let r = rises(&ce, clock_initial);
    let allow = slow_at(edges, k, &r, clock);
    crate::kernels::deglitch_allow(edges, k, Some(&allow))
}

pub const OWN_SHORT_BROKEN: f64 = 0.35; // a clock's runs of a sample, under this share of them breaking its period: its own

/// A clock's runs of a sample (it has some) are its own, not a noise's pulses: most of them keep its period
/// (`views.own_short_runs`).
pub fn own_short_runs(clock: &[i64]) -> bool {
    let one = clock.windows(2).filter(|w| w[1] - w[0] <= 1).count();
    one > 0 && (*broken_runs(clock, 2).last().unwrap_or(&0) as f64) < OWN_SHORT_BROKEN * one as f64
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fast_clock_keeps_its_runs_a_slow_one_loses_its_spikes() {
        // 40 periods of 6 ticks (runs of 3), then 40 of 50 with a spike of a tick in every fourth low past the first 8
        let mut e = vec![];
        let mut t = 100;
        for _ in 0..40 {
            e.extend([t, t + 3]);
            t += 6;
        }
        t += 200;
        for i in 0..40 {
            e.extend([t, t + 25]);
            if i >= 8 && i % 4 == 0 {
                e.extend([t + 30, t + 31]);
                e.sort();
            }
            t += 50;
        }
        e.sort();
        let clock = Clock::new(&e, 1);
        let out = spikes_out_where_slow(&e, 4, &clock, 1);
        assert_eq!(out.len(), 160);
        assert_eq!(&out[..80], &e[..80]);
        assert!(crate::kernels::deglitch(&e, 4).len() < 100);
    }
}
