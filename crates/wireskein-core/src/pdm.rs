//! The bits of a microphone (PDM) on a clock beside them: one bit after another whose share of ones is the sound, with
//! no frame and no word in them (Python's `_engine/pdm.py`). No bus that is claimed; a claim of its lines that is not
//! sure (an LED string's, an SWD's) is none.

use crate::claim::Claim;
use crate::view::View;

/// The changes of a line looked at, from its first.
const MOST: usize = 100_000;
/// The clock: so often, high this share of the time, all but one period in so many within a
/// quarter of the middle one (four samples of them, one off).
const HZ: (f64, f64) = (3e5, 5e6);
const HIGH: (f64, f64) = (0.4, 0.6);
const ODD: usize = 50;
/// So many changes, this share of them so soon after the clock's edges (in periods) of one way, or of both (two
/// microphones, each with a tenth of them at least).
const CHANGES: usize = 500;
const ON_EDGES: (f64, f64) = (0.98, 0.4);
const OF_EACH: f64 = 0.1;
/// So many bits and more, a change for each five and more.
const BITS: (usize, f64) = (1024, 0.2);
/// The ones among so many in a row are nearly as many as among the next: the square of the difference (9.5 where they
/// are any bits).
const ALIKE: (usize, f64) = (19, 2.5);
/// Not the same again and again, as words are: so many bits on, this share of them.
const WORDS: [usize; 5] = [8, 16, 24, 32, 64];
const SAME: f64 = 0.9;
/// The sound: the ones among so many.
const SOUND: usize = 64;

/// What a microphone's line says: its clock, and how loud each microphone is (dB of the loudest there can be).
pub struct Pdm {
    pub freq_hz: f64,
    pub level_db: Vec<f64>,
}

/// The frequency of a line that is a microphone's clock by itself: steady, high half the time, as fast as theirs.
pub fn clock(edges: &[i64], rate: f64) -> Option<f64> {
    let e = &edges[..edges.len().min(MOST)];
    if e.len() < 2 * BITS.0 {
        return None;
    }
    // (told by its first periods, before all are looked at)
    let hz = |e: &[i64]| rate * ((e.len() - 1) / 2) as f64 / (e[(e.len() - 1) / 2 * 2] - e[0]) as f64;
    let near = |f: f64| (HZ.0 / 2.0..=HZ.1 * 2.0).contains(&f);
    if !near(hz(&e[..65])) {
        return None;
    }
    let per: Vec<i64> = e.windows(3).step_by(2).map(|w| w[2] - w[0]).collect();
    let first: i64 = e.windows(3).step_by(2).map(|w| w[1] - w[0]).sum();
    let mut sorted = per.clone();
    let (_, m, _) = sorted.select_nth_unstable(per.len() / 2);
    let m = *m;
    let odd = per.iter().filter(|p| 4 * (*p - m).abs() > m).count();
    let share = first as f64 / per.iter().sum::<i64>() as f64;
    let f = hz(e);
    (odd * ODD <= per.len() && (HIGH.0..=HIGH.1).contains(&share) && (HZ.0..=HZ.1).contains(&f)).then_some(f)
}

/// The bits after the clock's edges of one way, or of both ways; `all`, `initial`: the data line's edges and
/// its level before them.
pub fn read(ce: &[i64], (all, initial): (&[i64], u8), rate: f64) -> Option<Pdm> {
    if all.len() < CHANGES {
        return None;
    }
    let f = clock(ce, rate)?;
    let ce = &ce[..ce.len().min(MOST)];
    let from = all.partition_point(|x| *x < ce[0]);
    let de = &all[from..all.partition_point(|x| *x < ce[ce.len() - 1])];
    if de.len() < CHANGES {
        return None;
    }
    let before = (initial & 1) as usize + from;
    let n = de.len() as f64;
    let late = ON_EDGES.1 * rate / f;
    let (mut soon, mut odd, mut at) = (0usize, 0usize, 0usize);
    for x in de {
        while at + 1 < ce.len() && ce[at + 1] <= *x {
            at += 1;
        }
        soon += ((x - ce[at]) as f64 <= late) as usize;
        odd += at & 1;
    }
    if (soon as f64) < ON_EDGES.0 * n {
        return None;
    }
    // (read at the edge it does not change after)
    let ways: &[usize] = if odd as f64 >= ON_EDGES.0 * n {
        &[0]
    } else if odd as f64 <= (1.0 - ON_EDGES.0) * n {
        &[1]
    } else if odd.min(de.len() - odd) as f64 >= OF_EACH * n {
        &[0, 1]
    } else {
        return None;
    };
    let level_db = ways
        .iter()
        .map(|&w| {
            let mut k = 0;
            let taken = ce[w..].iter().step_by(2).map(|t| {
                while k < de.len() && de[k] < *t {
                    k += 1;
                }
                ((before + k) & 1) as u8
            });
            loud(&taken.collect::<Vec<u8>>())
        })
        .collect::<Option<Vec<f64>>>()?;
    Some(Pdm { freq_hz: f, level_db })
}

/// How loud the sound of a microphone's bits is, in dB of the loudest there can be; None: they are none.
fn loud(bits: &[u8]) -> Option<f64> {
    let n = bits.len();
    let other = |by: usize| bits.iter().zip(&bits[by..]).filter(|(a, b)| a != b).count();
    if n < BITS.0 || (other(1) as f64) < BITS.1 * n as f64 {
        return None;
    }
    if WORDS
        .iter()
        .any(|&w| (n - w - other(w)) as f64 >= SAME * (n - w) as f64)
    {
        return None;
    }
    let ones = |of: usize| -> Vec<i64> {
        (bits.chunks_exact(of))
            .map(|c| c.iter().map(|b| i64::from(*b)).sum())
            .collect()
    };
    let few = ones(ALIKE.0);
    let off: i64 = few.windows(2).map(|w| (w[1] - w[0]).pow(2)).sum();
    if off as f64 > ALIKE.1 * (few.len() - 1) as f64 {
        return None;
    }
    let sound = ones(SOUND);
    let (m, total) = (sound.len() as i64, sound.iter().sum::<i64>());
    let squares: i64 = sound.iter().map(|x| x * x).sum();
    let power = (squares * m - total * total) as f64 / (m * m) as f64 / (SOUND as f64 / 2.0).powi(2);
    Some((10.0 * (2.0 * power).max(1e-10).log10() * 10.0 + 0.5).floor() / 10.0)
}

/// The claims without those that are not sure and have a microphone's line among theirs, but where the hints name it.
pub(crate) fn no_claims(view: &View, hints: &serde_json::Value, claims: &mut Vec<Claim>) {
    let doubted = |c: &Claim| c.verdict == "ambiguous";
    if !claims.iter().any(doubted) {
        return;
    }
    let clocks: Vec<_> = (view.channels.iter())
        .filter(|c| clock(c.edges, view.rate).is_some())
        .collect();
    let mic = |l: &String| {
        hints["pins"].get(l).is_none()
            && view.channels.iter().filter(|d| d.name == l).any(|d| {
                (clocks.iter()).any(|c| c.name != d.name && read(c.edges, (d.edges, d.initial), view.rate).is_some())
            })
    };
    if !clocks.is_empty() {
        claims.retain(|c| !doubted(c) || !c.roles.values().any(mic));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A sound of so loud (1 of 1) as a microphone's bits, the noise of them shaped twice.
    fn bits(n: usize, loud: f64) -> Vec<u8> {
        let (mut a, mut b, mut out) = (0.0, 0.0, 1.0);
        (0..n)
            .map(|k| {
                let x = 0.01 + loud * (k as f64 / 163.0).sin();
                a += x - out;
                b += a - out;
                out = if b > 0.0 { 1.0 } else { -1.0 };
                (b > 0.0) as u8
            })
            .collect()
    }

    /// A clock of 20 ticks, its data changing 2 after each rise.
    fn lines(bits: &[u8]) -> (Vec<i64>, Vec<i64>) {
        let at = |k: usize| 100 + 20 * k as i64;
        let clock = (0..bits.len()).flat_map(|k| [at(k), at(k) + 10]).collect();
        let mut now = 0;
        let mut data = vec![];
        for (k, b) in bits.iter().enumerate() {
            if *b != now {
                data.push(at(k) + 2);
                now = *b;
            }
        }
        (clock, data)
    }

    #[test]
    fn a_microphone_and_no_words() {
        for (loud, db) in [(0.4, -8.0), (0.1, -20.0)] {
            let (c, d) = lines(&bits(8000, loud));
            let m = read(&c, (&d, 0), 20e6).unwrap();
            assert_eq!((m.freq_hz, m.level_db.len()), (1e6, 1));
            assert!((m.level_db[0] - db).abs() < 1.0, "{:?}", m.level_db);
        }
        // (any bits, and a word again and again)
        let mut x = 1u32;
        let any = (0..8000).map(|_| {
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (x >> 16 & 1) as u8
        });
        let (c, d) = lines(&any.collect::<Vec<_>>());
        assert!(read(&c, (&d, 0), 20e6).is_none());
        let again: Vec<u8> = (0..8000).map(|k| (0x5Bu8 >> (k % 8)) & 1).collect();
        let (c, d) = lines(&again);
        assert!(read(&c, (&d, 0), 20e6).is_none());
    }
}
