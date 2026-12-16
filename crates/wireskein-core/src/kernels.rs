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

/// The runs shorter than `k` taken out, the shortest first, each with its own two changes; of touching runs of a
/// width, every other from the first. (`kernels.shortest_first`, without `middle`)
pub fn shortest_first(edges: &[i64], k: i64) -> Vec<i64> {
    shortest_first_middle(edges, k, false)
}

/// `shortest_first`; `middle`: of three touching runs of a width, the middle one (a clock whose runs are about 3
/// samples: a pulse inside a run splits it in three of a sample, the two at the ends holding the run's own edges).
pub fn shortest_first_middle(edges: &[i64], k: i64, middle: bool) -> Vec<i64> {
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

pub fn median(v: &[f64]) -> f64 {
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    quantile(&s, 0.5)
}

/// 1 unless a line's runs (between its changes, `edges` as the reading sees the line) are nearly all of one length
/// for each level, within half a bit (`unit`, the reading's bit time in ticks) of that level's median: then down to
/// 0.05 as that share goes from 0.9 to 1 (the form of I2S's `square_words`). Such a line is a square wave or a pulse
/// train, the clock divided (a counter's bit: rust plan notes §79, the demo device's demo:counter read as SWD, I2S
/// and SPI), the same bits again and again whatever it is read as; data runs in the lengths its values give. In time,
/// not in the bits read: a clock that gains or loses an edge (a spike) shifts the bits a divided line reads as by
/// half a period (0 1 1 again and again, then 1 0 0), its runs as they were. The level's commonest is the median; the
/// two levels alternate; fewer than 8 runs, 1 (Python's `scoring.divided`).
pub fn divided(edges: &[i64], unit: f64) -> f64 {
    if edges.len() < 9 || unit.is_nan() || unit <= 0.0 {
        return 1.0;
    }
    let runs: Vec<f64> = edges.windows(2).map(|w| (w[1] - w[0]) as f64 / unit).collect();
    let mut at_one = 0usize;
    for level in 0..2 {
        let r: Vec<f64> = runs.iter().skip(level).step_by(2).copied().collect();
        let m = median(&r);
        at_one += r.iter().filter(|&&x| (x - m).abs() < 0.5).count();
    }
    let share = at_one as f64 / runs.len() as f64;
    if share <= 0.9 {
        1.0
    } else {
        (1.0 - (share - 0.9) / 0.1).max(0.05)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_divided_clock_runs_in_one_length() {
        // the clock (a bit of 10 ticks) / 4, a sample either way; a pulse train of 1 high in 3; data of its own lengths
        let quarter: Vec<i64> = (1..64).map(|i| i * 20 + (i % 3) - 1).collect();
        let pulses: Vec<i64> = (0..64)
            .map(|i| (i / 2) * 30 + if i % 2 == 0 { 0 } else { 10 })
            .collect();
        assert_eq!(divided(&quarter, 10.0), 0.05);
        assert_eq!(divided(&pulses, 10.0), 0.05);
        let bits: Vec<u8> = [0x2Bu8, 0xA0, 0x14, 0x77, 0x12, 0x34, 0x56, 0x78]
            .iter()
            .flat_map(|b| (0..8).map(move |k| (b >> k) & 1))
            .collect();
        let data: Vec<i64> = (1..bits.len())
            .filter(|&i| bits[i] != bits[i - 1])
            .map(|i| i as i64 * 10)
            .collect();
        assert_eq!(divided(&data, 10.0), 1.0);
        assert_eq!(divided(&[0, 10, 20, 30], 10.0), 1.0);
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
    }
}
