//! The two lines of an I2C bus as an I2C input sees them (Python's `timing.i2c_input`): pulses shorter than its spike
//! filter left out but SCL's clocks clipped short by a slow rise, an edge crossing the threshold more than once read as
//! one (its hysteresis), then a clock clipped shorter than a sample restored where one reading is left
//! (`timing.i2c_restore`). The engine's I2C reads it as one of its views (`i2c::candidates`) and the verify's check
//! reads it as its only one (wireskein-verify's `decoded.rs`).

use crate::kernels::{deglitch_allow, median, quantile};

pub const SPIKE_S: f64 = 50e-9; // I2C's spike filter, t_SP (Python's I2C_SPIKE_S)
pub const RISE_S: f64 = 1000e-9; // the slowest rise I2C allows (standard mode): an edge's crossings spread this far at most
pub const CLIPPED_LOW: f64 = 0.7; // a clipped clock's lows: this much of the usual low on either side ...
pub const CLIPPED_LOW_MAX: f64 = 4.0; // ... and the longer of them at most this much of it
pub const RESTORE_LOW_MAX: f64 = 2.0 * CLIPPED_LOW_MAX; // a longer SCL low is a wait: no clock restored in it
pub const PASSES: usize = 3; // the input view taken again on its own output while that changes something

/// numpy's percentile of a short row (its `_lerp`).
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

/// The clock's period around each tick of `at` (`kernels.local_period`, w 8, q 25).
pub fn local_period(ticks: &[i64], at: &[i64]) -> Vec<f64> {
    if ticks.len() < 2 || at.is_empty() {
        return vec![0.0; at.len()];
    }
    let n = ticks.len() - 1;
    let m = 8.min(n);
    let iv = |j0: usize| -> f64 {
        let row: Vec<f64> = (j0..j0 + m).map(|k| (ticks[k + 1] - ticks[k]) as f64).collect();
        percentile_row(&row, 25.0)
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

/// For each i, the upper quartile of d[i - 4 .. i + 4] (`timing.upper_quartiles_around`).
fn upper_quartiles_around(d: &[f64]) -> Vec<f64> {
    (0..d.len())
        .map(|i| {
            let mut s = d[i.saturating_sub(4)..(i + 5).min(d.len())].to_vec();
            s.sort_by(|a, b| a.partial_cmp(b).unwrap());
            if s.len() == 9 { s[6] } else { quantile(&s, 0.75) }
        })
        .collect()
}

/// A line's rises: its changes to 1.
fn rises(e: &[i64], initial: u8) -> Vec<i64> {
    e.iter().skip(initial as usize).step_by(2).copied().collect()
}

/// How far one edge's crossings may spread, per edge of `at` (`timing.i2c_burst_ticks`): a sixth of the clock's
/// local period, RISE_S at most; none where RISE_S is under 5 samples. scl: SCL's changes and level before them.
pub fn burst_ticks(scl: (&[i64], u8), rate: f64, freq: Option<f64>, at: &[i64]) -> Vec<i64> {
    let tr = RISE_S * rate;
    let zero = vec![0; at.len()];
    if tr < 5.0 {
        return zero;
    }
    if let Some(f) = freq.filter(|&f| f != 0.0) {
        return vec![tr.min(rate / (2.0 * f) / 3.0) as i64; at.len()];
    }
    let rs = rises(scl.0, scl.1);
    if rs.len() < 3 {
        return zero;
    }
    let d: Vec<f64> = rs.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
    let m = upper_quartiles_around(&d);
    // (the clock's own rises: a bounce's rise, nearer the one before than a quarter of the periods around it, is not)
    let keep: Vec<i64> = if d.iter().zip(&m).all(|(a, b)| *a >= b / 4.0) {
        rs
    } else {
        let mut k = vec![rs[0]];
        for (r, mi) in rs[1..].iter().zip(&m) {
            if (r - k[k.len() - 1]) as f64 >= mi / 4.0 {
                k.push(*r);
            }
        }
        k
    };
    if keep.len() < 3 {
        return zero;
    }
    local_period(&keep, at)
        .iter()
        .map(|p| (p / 6.0).min(tr) as i64)
        .collect()
}

/// Runs of changes each within w of the one before, an odd number of 3 or more: [first, last) of each
/// (`timing.edge_bursts`).
pub fn edge_bursts(e: &[i64], w: &[i64]) -> Vec<(usize, usize)> {
    if e.len() < 3 {
        return vec![];
    }
    let close: Vec<bool> = (1..e.len()).map(|k| e[k] - e[k - 1] <= w[k]).collect();
    let mut out = vec![];
    let mut k = 0;
    while k < close.len() {
        if close[k] {
            let i = k;
            while k < close.len() && close[k] {
                k += 1;
            }
            if (k - i) % 2 == 0 {
                out.push((i, k));
            }
        } else {
            k += 1;
        }
    }
    out
}

/// SCL's highs shorter than k that are clocks, not spikes (`timing.clipped_clocks`): a high with a whole low on either
/// side, in a train of clocks. Per edge, whether it may cancel the one before (false for such a high's fall).
pub fn clipped_clocks(e: &[i64], initial: u8, k: i64) -> Vec<bool> {
    let mut allow = vec![true; e.len()];
    if e.len() < 6 {
        return allow;
    }
    let lv = |i: usize| initial ^ (((i + 1) & 1) as u8);
    let d: Vec<i64> = e.windows(2).map(|w| w[1] - w[0]).collect();
    let lows: Vec<f64> = (0..d.len())
        .filter(|&i| lv(i) == 0 && d[i] >= k)
        .map(|i| d[i] as f64)
        .collect();
    if lows.len() < 4 {
        return allow;
    }
    let usual = median(&lows);
    for i in 1..e.len().saturating_sub(2) {
        if lv(i) == 1 && d[i] < k {
            let (a, b) = (d[i - 1] as f64, d[i + 1] as f64);
            if a.min(b) >= CLIPPED_LOW * usual && a.max(b) <= CLIPPED_LOW_MAX * usual {
                allow[i + 1] = false;
            }
        }
    }
    allow
}

/// A clock clipped shorter than a sample restored where one reading is left (`timing.i2c_restore`): a transaction
/// (START to STOP or a repeated START) whose SCL rises are a multiple of 9, one short of a whole one's 9n + 1, with one
/// SCL low longer than 1.5 of the usual (no wait's: RESTORE_LOW_MAX) and SDA not moving from 0.6 to 0.9 of the usual
/// low into it; the clock put at 0.9 of the usual low into it, a tick long. -> the ticks restored.
pub fn restore(scl: (&[i64], u8), sda: (&[i64], u8)) -> Vec<i64> {
    let ((e, si), (de, di)) = (scl, sda);
    if e.len() < 10 || de.len() < 2 {
        return vec![];
    }
    let lv = |i: usize| si ^ (((i + 1) & 1) as u8);
    let level = |x: &[i64], init: u8, t: i64| init ^ (x.partition_point(|&v| v <= t) as u8 & 1);
    let gaps: Vec<i64> = e.windows(2).map(|w| w[1] - w[0]).collect();
    let lows: Vec<f64> = (0..gaps.len())
        .filter(|&i| lv(i) == 0)
        .map(|i| gaps[i] as f64)
        .collect();
    let usual = median(&lows);
    let (mut starts, mut stops) = (vec![], vec![]);
    for &t in de {
        if level(e, si, t) == 1 {
            if level(de, di, t) == 0 {
                starts.push(t);
            } else {
                stops.push(t);
            }
        }
    }
    let mut rise_cum = vec![0usize];
    for i in 0..e.len() {
        rise_cum.push(rise_cum[i] + (lv(i) == 1) as usize);
    }
    let long_low: Vec<bool> = (0..gaps.len())
        .map(|i| lv(i) == 0 && gaps[i] as f64 > 1.5 * usual)
        .collect();
    let mut long_cum = vec![0usize];
    for (i, &l) in long_low.iter().enumerate() {
        long_cum.push(long_cum[i] + l as usize);
    }
    let where_: Vec<usize> = (0..long_low.len()).filter(|&i| long_low[i]).collect();
    let mut add = vec![];
    for &st in &starts {
        let end = stops
            .get(stops.partition_point(|&x| x <= st))
            .copied()
            .unwrap_or(i64::MAX)
            .min(
                starts
                    .get(starts.partition_point(|&x| x <= st))
                    .copied()
                    .unwrap_or(i64::MAX),
            );
        if end == i64::MAX {
            continue;
        }
        let ia = e.partition_point(|&x| x <= st);
        let ib = e.partition_point(|&x| x < end);
        let rises = rise_cum[ib] - rise_cum[ia.min(ib)];
        let hi = ib.min(e.len() - 1);
        let longs = if ia < hi {
            long_cum[hi] - long_cum[ia.min(hi)]
        } else {
            0
        };
        if !(rises >= 9 && rises.is_multiple_of(9) && longs == 1) {
            continue;
        }
        let i = where_[where_.partition_point(|&w| w < ia)];
        if gaps[i] as f64 > RESTORE_LOW_MAX * usual {
            continue; // (a wait's: a clock lost in it may have been anywhere, the reading leaves it unread)
        }
        let at = (e[i] as f64 + 0.9 * usual) as i64;
        let lo_t = e[i] as f64 + 0.6 * usual;
        if de.partition_point(|&x| x <= at) == de.partition_point(|&x| (x as f64) <= lo_t) {
            add.push(at);
        }
    }
    add
}

/// One pass of the input (`timing.i2c_input`) over SCL's and SDA's changes and their levels before them: (SCL's
/// changes, SDA's, whether anything changed, the ticks of the clocks restored). sampled: whether each line is sampled
/// every tick (a line of a coarser step is left as it is, and no clock restored on an SCL of one).
pub fn pass(
    scl: (&[i64], u8),
    sda: (&[i64], u8),
    rate: f64,
    spike_s: f64,
    freq: Option<f64>,
    sampled: (bool, bool),
) -> (Vec<i64>, Vec<i64>, bool, Vec<i64>) {
    let k = (spike_s * rate - 1e-9).ceil() as i64;
    let mut changed = false;
    let mut line = |e: &[i64], initial: u8, is_scl: bool| -> Vec<i64> {
        if !(if is_scl { sampled.0 } else { sampled.1 }) {
            return e.to_vec();
        }
        let mut x = e.to_vec();
        if k >= 2 {
            let keep = is_scl.then(|| clipped_clocks(&x, initial, k));
            x = deglitch_allow(&x, k, keep.as_deref());
        }
        let w = burst_ticks(scl, rate, freq, &x);
        let b = edge_bursts(&x, &w);
        if !b.is_empty() {
            let mut keep = vec![true; x.len()];
            for (i, j) in b {
                keep[i..j].iter_mut().for_each(|v| *v = false);
            }
            x = x.iter().zip(&keep).filter(|(_, k)| **k).map(|(v, _)| *v).collect();
        }
        if x.len() != e.len() {
            changed = true;
        }
        x
    };
    let mut se = line(scl.0, scl.1, true);
    let de = line(sda.0, sda.1, false);
    let add = if sampled.0 {
        restore((&se, scl.1), (&de, sda.1))
    } else {
        vec![]
    };
    if !add.is_empty() {
        se.extend(&add);
        se.extend(add.iter().map(|a| a + 1));
        se.sort_unstable();
    }
    let any = changed || !add.is_empty();
    (se, de, any, add)
}

/// The input view (`timing.i2c_input` taken again on its own output while that changes something, PASSES at most,
/// as Python's engine reads an I2C group): (SCL's changes, SDA's, the ticks restored), or None where it changes
/// nothing. The ticks restored are the last pass's that restored any (Python's `meta["i2c_restored"]`).
pub fn input(
    scl: (&[i64], u8),
    sda: (&[i64], u8),
    rate: f64,
    spike_s: f64,
    freq: Option<f64>,
) -> Option<(Vec<i64>, Vec<i64>, Vec<i64>)> {
    let (mut se, mut de, changed, mut restored) = pass(scl, sda, rate, spike_s, freq, (true, true));
    if !changed {
        return None;
    }
    for _ in 0..PASSES - 1 {
        let (s2, d2, more, add) = pass((&se, scl.1), (&de, sda.1), rate, spike_s, freq, (true, true));
        if !more {
            break;
        }
        (se, de) = (s2, d2);
        if !add.is_empty() {
            restored = add;
        }
    }
    Some((se, de, restored))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// I2C at 10 samples a half: START, 9n rises (a clock lost in a byte), STOP.
    fn bus(lost: bool) -> (Vec<i64>, Vec<i64>) {
        let (mut scl, mut sda) = (vec![], vec![]);
        let mut t = 100;
        sda.push(t); // START: SDA falls while SCL is high
        t += 10;
        scl.push(t); // SCL falls
        let mut level = 0u8;
        let bits: Vec<u8> = [0xa0u8, 0x5a, 0x00]
            .iter()
            .flat_map(|b| (0..8).rev().map(move |k| (b >> k) & 1).chain([0]))
            .collect();
        for (i, &b) in bits.iter().enumerate() {
            if b != level {
                sda.push(t + 3);
                level = b;
            }
            if lost && i == 12 {
                t += 20; // the clock vanished: one long low
                continue;
            }
            scl.extend([t + 10, t + 20]);
            t += 20;
        }
        if level != 0 {
            sda.push(t + 3);
        }
        scl.push(t + 10); // SCL up, then STOP
        sda.push(t + 15);
        (scl, sda)
    }

    #[test]
    fn a_vanished_clock_is_restored_where_one_reading_is_left() {
        let (scl, sda) = bus(true);
        let add = restore((&scl, 1), (&sda, 1));
        assert_eq!(add.len(), 1);
        // at 0.9 of the usual low (10) into the long one
        let i = scl.iter().position(|&x| x > add[0]).unwrap() - 1;
        assert_eq!(add[0], scl[i] + 9);
        let (s2, _, restored) = input((&scl, 1), (&sda, 1), 10e6, SPIKE_S, None).unwrap();
        assert_eq!(restored, add);
        assert_eq!(s2.len(), scl.len() + 2);
        // a whole bus: nothing restored, nothing changed
        let (scl, sda) = bus(false);
        assert!(restore((&scl, 1), (&sda, 1)).is_empty());
        assert!(input((&scl, 1), (&sda, 1), 10e6, SPIKE_S, None).is_none());
    }
}
