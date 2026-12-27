//! A UART whose zeros are short pulses and whose ones are nothing: IrDA's infrared (SIR: 3/16 of a bit, or 1.63 us at
//! any rate) and the KNX bus (35 us at 9600). The line is turned into the plain UART's it stands for, and read as one.

use crate::Channel;

/// The rates of the two, and how near one the line's is.
const RATES: [f64; 7] = [2400.0, 9600.0, 19200.0, 38400.0, 57600.0, 76800.0, 115_200.0];
const NEAR_RATE: f64 = 0.03;
/// Pulses at least; this share of them as long as the middle one (this near, or a tick), and whole bits apart (this
/// near) where no more than a character parts them.
const PULSES: usize = 24;
const SHARE: f64 = 0.95;
const NEAR: f64 = 0.25;
const WHOLE: f64 = 0.12;
const CHARACTER: f64 = 10.5;
/// A pulse as long as so many s: IrDA's shortest (its data sheets' 1.41 to 2.23 us, a receiver's output longer), and
/// KNX's.
const SHORT: (f64, f64) = (1.0e-6, 4.0e-6);
const KNX: (f64, f64) = (20e-6, 70e-6);
/// ... or 3/16 of a bit, from and to.
const SIXTEENTHS: (f64, f64) = (0.13, 0.26);

/// The plain line behind the pulses: its changes, the level the pulses' line rests at, which of the two it is.
pub(crate) struct Plain {
    pub edges: Vec<i64>,
    pub idle: u8,
    pub kind: &'static str,
    /// The pulses' length, s.
    pub pulse_s: f64,
}

/// The line as a plain UART's, idle high, where its pulses are such zeros.
pub(crate) fn plain(ch: &Channel, rate: f64) -> Option<Plain> {
    let e = ch.edges;
    if e.len() < 2 * PULSES {
        return None;
    }
    [0, 1].into_iter().find_map(|from| {
        let p = e[from..].as_chunks::<2>().0;
        let mut long: Vec<i64> = p.iter().map(|x| x[1] - x[0]).collect();
        long.sort_unstable();
        let w = long[long.len() / 2] as f64;
        let near = |x: f64, to: f64, by: f64| (x - to).abs() <= by.max(1.0);
        let most = |n: usize, of: usize| n as f64 >= SHARE * of as f64;
        if !most(long.iter().filter(|x| near(**x as f64, w, NEAR * w)).count(), p.len()) {
            return None;
        }
        // a bit is the least there is from a pulse to the next, then the mean of all that are near
        let apart: Vec<f64> = p.windows(2).map(|x| (x[1][0] - x[0][0]) as f64).collect();
        let mut sorted = apart.clone();
        sorted.sort_by(f64::total_cmp);
        let mut u = sorted[sorted.len() / 50];
        for _ in 0..2 {
            let inside = |x: &&f64| **x < CHARACTER * u;
            let bits: f64 = apart.iter().filter(inside).map(|x| (x / u).round()).sum();
            u = apart.iter().filter(inside).sum::<f64>() / bits.max(1.0);
        }
        let inside: Vec<f64> = apart.iter().map(|x| x / u).filter(|x| *x < CHARACTER).collect();
        let whole = |x: &&f64| near(**x * u, x.round() * u, WHOLE * u);
        let baud = rate / u;
        let rated = RATES.iter().any(|r| (baud / r - 1.0).abs() <= NEAR_RATE);
        if !rated || inside.len() < PULSES / 2 || !most(inside.iter().filter(whole).count(), inside.len()) {
            return None;
        }
        let (s, tick) = (w / rate, 1.0 / rate);
        let of = |r: (f64, f64)| (r.0 - tick..=r.1 + tick).contains(&s);
        let kind = match () {
            _ if (baud / 9600.0 - 1.0).abs() <= NEAR_RATE && of(KNX) && w / u > SIXTEENTHS.1 => "knx",
            _ if w / u <= SIXTEENTHS.1 && (of(SHORT) || w / u >= SIXTEENTHS.0) => "irda",
            _ => return None,
        };
        let mut edges = vec![];
        for (k, x) in p.iter().enumerate() {
            if k == 0 || (x[0] - p[k - 1][0]) as f64 > 1.5 * u {
                edges.push(x[0]);
            }
            if p.get(k + 1).is_none_or(|y| (y[0] - x[0]) as f64 > 1.5 * u) {
                edges.push(x[0] + u.round() as i64);
            }
        }
        Some(Plain {
            edges,
            idle: ch.initial ^ from as u8,
            kind,
            pulse_s: s,
        })
    })
}
