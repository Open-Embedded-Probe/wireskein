//! Lines whose bits are highs of two widths at one pace (Python's `analyzers/pwmcode.py`): DShot (a flight
//! controller's command to a motor's driver) and the codes of cheap radio remotes and sensors (433 MHz: EV1527,
//! PT2262 and their kind).

use crate::Candidate;
use crate::kernels::median;
use crate::pulse::{best_of_line_views, candidate, evidence, obj};
use crate::pulsecode::{few, pulses};
use crate::view::{Channel, View};
use serde_json::{Map, Value, json};

const PACE: f64 = 0.2; // a bit's period within this share of the one before it
const SHORT_MAX: f64 = 0.42; // a 0's high, this share of the bit at most
const LONG_MIN: f64 = 0.58; // a 1's high, at least

const DSHOT_BIT_S: [(u32, f64); 4] = [(150, 6.67e-6), (300, 3.33e-6), (600, 1.67e-6), (1200, 0.833e-6)];
const DSHOT_RATE: f64 = 0.08; // the bit within this share of a rate's
const DSHOT_SAMPLES: f64 = 4.0; // samples a bit at least
const DSHOT_ONE: f64 = 0.56; // a 1's high, over this share of the bit (three quarters; a 0's three eighths)
const DSHOT_SAME: usize = 20; // frames of one value count as so many at most

const OOK_BIT_S: (f64, f64) = (0.25e-3, 6e-3);
const OOK_BITS: (usize, usize) = (12, 66); // a code's bits
const OOK_REGULAR: usize = 4; // so many bits over and over are none
const OOK_ALIKE: (f64, f64) = (0.16, 0.9); // the 0s' highs alike and the 1s', within this share of the bit: so many
const OOK_REST: f64 = 2.5; // the low after a code, this many bits at least
const CODED_PULSES: usize = 24; // this many pulses at one pace, their widths of two kinds: a code of widths

fn periods(st: &[i64]) -> Vec<f64> {
    st.windows(2).map(|w| (w[1] - w[0]) as f64).collect()
}

/// The runs of `least` pulses and more at one pace: (first, end, period), the pulse at the end none of the run's
/// periods.
fn paced(st: &[i64], least: usize) -> Vec<(usize, usize, f64)> {
    let per = periods(st);
    let (mut out, mut a) = (vec![], 0);
    for z in 1..=per.len() {
        if z < per.len() && (per[z] / per[z - 1].max(1.0) - 1.0).abs() < PACE {
            continue;
        }
        if z - a >= least {
            out.push((a, z, median(&per[a..z])));
        }
        a = z;
    }
    out
}

/// Whether nearly all the pulses of a line come at one pace, under `within` ticks apart, with highs (or lows) of two
/// widths: a code of pulses' widths, which a UART's characters of a few values look like.
pub fn coded(ch: &Channel, active: u8, within: f64) -> bool {
    let (st, w) = pulses(ch, active);
    if st.len() < CODED_PULSES {
        return false;
    }
    let per = periods(&st);
    let p = median(&per);
    let inside: Vec<usize> = (0..per.len()).filter(|&k| per[k] < 2.0 * p).collect();
    let share = |n: usize, of: usize| n as f64 / of.max(1) as f64;
    let even = inside
        .iter()
        .filter(|&&k| (per[k] / p - 1.0).abs() < PACE / 2.0)
        .count();
    if p >= within || share(even, inside.len()) < 0.95 || share(inside.len(), per.len()) < 0.8 {
        return false;
    }
    let of =
        |kind: &dyn Fn(f64) -> bool| share(inside.iter().filter(|&&k| kind(w[k] as f64 / p)).count(), inside.len());
    let (short, long) = (of(&|x| x < SHORT_MAX), of(&|x| x > LONG_MIN));
    short + long > 0.95 && short.min(long) >= 0.1
}

fn read_dshot(ch: &Channel, rate: f64, k: i64) -> Option<Candidate> {
    let (st, w) = pulses(ch, 1);
    if ch.initial != 0 || st.len() < 16 {
        return None;
    }
    let per = periods(&st);
    let bit = median(&per);
    let kbit = DSHOT_BIT_S
        .iter()
        .find(|x| (bit / rate / x.1 - 1.0).abs() < DSHOT_RATE)?
        .0;
    if bit < DSHOT_SAMPLES {
        return None;
    }
    let mut cut = vec![0];
    cut.extend((0..per.len()).filter(|&i| per[i] > 2.0 * bit).map(|i| i + 1));
    cut.push(st.len());
    let (mut rows, mut seen, mut ok, mut good): (Vec<Map<String, Value>>, _, _, Vec<u32>) = (vec![], 0, 0, vec![]);
    for (i, x) in cut.windows(2).enumerate() {
        let (a, z) = (x[0], x[1]);
        if z - a != 16 {
            // (one the recording cuts is no other thing)
            seen += (0 < i && i + 2 < cut.len()) as usize;
            continue;
        }
        seen += 1;
        let v = (w[a..z].iter()).fold(0u32, |v, &x| v << 1 | (x as f64 > DSHOT_ONE * bit) as u32);
        let x = v >> 4;
        let holds = (x ^ x >> 4 ^ x >> 8) & 15 == v & 15;
        ok += holds as usize;
        if holds && v != 0 {
            good.push(v);
        }
        rows.push(obj(vec![
            ("s", json!(st[a])),
            ("e", json!(st[z - 1] + (bit + 0.5) as i64)),
            ("value", json!(format!("{v:04x}"))),
            ("throttle", json!(x >> 1)),
            ("telemetry", json!(x & 1 == 1)),
            ("ok", json!(holds)),
        ]));
    }
    if good.is_empty() {
        return None;
    }
    let same = good.len().min(DSHOT_SAME);
    good.sort_unstable();
    good.dedup();
    let score = ok as f64 / seen as f64 * evidence((4 * good.len() + same) as f64);
    let ev = obj(vec![
        ("frames", json!(rows.len())),
        ("checksum_ok", json!(ok)),
        ("bit_s", json!(bit / rate)),
    ]);
    let params = obj(vec![("rate", json!(kbit))]);
    Some(candidate(
        "dshot",
        &[("data", ch.name)],
        score,
        params,
        ev,
        "frames",
        &rows,
        k,
    ))
}

struct Code {
    s: i64,
    e: i64,
    bits: String,
    bit: f64,
    /// a low as long as a code's end has follows it
    rests: bool,
}

/// A few bits over and over: something turning, no code.
fn regular(bits: &str) -> bool {
    (1..=OOK_REGULAR).any(|k| bits[k..] == bits[..bits.len() - k])
}

fn read_ook(ch: &Channel, rate: f64, k: i64) -> Option<Candidate> {
    let (st, w) = pulses(ch, 1);
    let (mut rows, mut highs): (Vec<Code>, Vec<Vec<f64>>) = (vec![], vec![]);
    for (a, z, p) in paced(&st, OOK_BITS.0) {
        if !(OOK_BIT_S.0 * rate..=OOK_BIT_S.1 * rate).contains(&p) {
            continue;
        }
        // (the pulse after the last bit is the pause's, but where the bits are then no whole number of fours)
        let last = z + ((z - a) % 4 == 3) as usize;
        let x: Vec<f64> = w[a..last].iter().map(|&x| x as f64 / p).collect();
        if !(OOK_BITS.0..=OOK_BITS.1).contains(&x.len()) || x.iter().any(|x| (SHORT_MAX..=LONG_MIN).contains(x)) {
            continue;
        }
        // (no low after it: cut out of something longer, or noise at once behind a code sent before)
        let rests = st.get(z + 1).is_none_or(|&t| (t - st[z]) as f64 >= OOK_REST * p);
        let bits: String = x.iter().map(|&x| if x > 0.5 { '1' } else { '0' }).collect();
        if !bits.contains('0') || !bits.contains('1') {
            continue;
        }
        rows.push(Code {
            s: st[a],
            e: st[last - 1] + (p + 0.5) as i64,
            bits,
            bit: p,
            rests,
        });
        highs.push(x);
    }
    let sent: Vec<String> = rows.iter().filter(|r| r.rests).map(|r| r.bits.clone()).collect();
    let mut x = highs.iter();
    let mut kept = vec![];
    rows.retain(|r| {
        let x = x.next().map_or(&[][..], |x| x);
        let keep = r.rests || sent.contains(&r.bits);
        if keep {
            kept.push(x);
        }
        keep
    });
    // (a code the recording cuts is no other code)
    let full = rows.iter().map(|r| r.bits.len()).max()?;
    let n = rows.len();
    let mut i = 0;
    rows.retain(|r| {
        i += 1;
        let keep = r.bits.len() == full || (1 < i && i < n);
        if !keep {
            kept[i - 1] = &[];
        }
        keep
    });
    // (a motor's PWM goes through every width: a few of its periods may look like a code, and again a turn later)
    if few(kept.concat(), 2, 1.0, OOK_ALIKE.0) < OOK_ALIKE.1 {
        return None;
    }
    rows.retain(|r| !regular(&r.bits));
    let again: Vec<&Code> = (rows.iter().enumerate())
        .filter(|&(i, r)| rows.iter().enumerate().any(|(j, o)| i != j && o.bits == r.bits))
        .map(|x| x.1)
        .collect();
    let first = again.first()?;
    let info: f64 = again.iter().map(|r| 3.0 + r.bits.len() as f64 / 8.0).sum();
    let score = again.len() as f64 / rows.len() as f64 * evidence(info);
    let bit = median(&rows.iter().map(|r| r.bit).collect::<Vec<_>>());
    let params = obj(vec![("bits", json!(first.bits.len())), ("bit_s", json!(bit / rate))]);
    let ev = obj(vec![("frames", json!(rows.len())), ("repeated", json!(again.len()))]);
    let rows: Vec<Map<String, Value>> = (rows.iter())
        .map(|r| {
            let n = r.bits.len();
            let v = u128::from_str_radix(&r.bits, 2).unwrap_or(0);
            obj(vec![
                ("s", json!(r.s)),
                ("e", json!(r.e)),
                ("bits", json!(n)),
                ("data", json!(r.bits)),
                ("value", json!(format!("{v:0w$x}", w = n.div_ceil(4)))),
            ])
        })
        .collect();
    Some(candidate(
        "ook",
        &[("data", ch.name)],
        score,
        params,
        ev,
        "frames",
        &rows,
        k,
    ))
}

/// The DShot frames of a part: 16 bits each (11 of throttle, one asking for telemetry, four of a checksum) at 150,
/// 300, 600 or 1200 kbit/s; each line, the best of its views.
pub fn dshot(view: &View) -> Vec<Candidate> {
    let lines = view.channels.iter().filter(|c| c.edges.len() >= 32);
    lines
        .filter_map(|ch| best_of_line_views(ch, |c, k| read_dshot(c, view.rate, k)))
        .collect()
}

/// The radio remotes' codes of a part: bits at one pace, a high of a quarter or a third of the bit a 0 and one of
/// three quarters or two thirds a 1, then a short pulse and a long low, the whole sent several times over.
pub fn ook(view: &View) -> Vec<Candidate> {
    let lines = view.channels.iter().filter(|c| c.edges.len() >= 4 * OOK_BITS.0);
    lines
        .filter_map(|ch| best_of_line_views(ch, |c, k| read_ook(c, view.rate, k)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A line of highs: (its rise after the last's, its width) each.
    fn line(p: &[(i64, i64)]) -> (Vec<i64>, i64) {
        let (mut e, mut t) = (vec![], 1000);
        for &(period, width) in p {
            e.extend([t, t + width]);
            t += period;
        }
        (e, t + 1000)
    }

    fn rows(c: &Candidate) -> Vec<Value> {
        let lay: Value = serde_json::from_str(c.layers.get()).unwrap();
        lay["frames"].as_array().unwrap().clone()
    }

    #[test]
    fn a_motors_commands_are_no_string_of_leds() {
        let mut p = vec![];
        for t in 0..20u32 {
            let x = (48 + 37 * t) << 1;
            let v = x << 4 | ((x ^ x >> 4 ^ x >> 8) & 15);
            for b in (0..16).rev() {
                let one = v >> b & 1 == 1;
                p.push((if b == 0 { 2400 } else { 40 }, if one { 30 } else { 15 }));
            }
        }
        let (e, n) = line(&p);
        let v = View::new(24e6, n, vec![Channel::new("M", 0, &e)]).unwrap();
        let c = crate::candidates(&v);
        assert!(!c.iter().any(|c| c.protocol == "rgb_led"));
        let c = c.iter().find(|c| c.protocol == "dshot").unwrap();
        assert!(c.score > 0.95 && c.params["rate"] == 600);
        let r = rows(c);
        assert_eq!(
            (r.len(), &r[1]["throttle"], &r[1]["ok"]),
            (20, &json!(85), &json!(true))
        );
    }

    #[test]
    fn a_remotes_code_is_no_uart() {
        let mut p = vec![];
        for _ in 0..5 {
            for b in (0..24).rev() {
                p.push((1400, if 0xa5c3f1 >> b & 1 == 1 { 1050 } else { 350 }));
            }
            p.push((350 * 32, 350)); // the pause's own pulse
        }
        let (e, n) = line(&p);
        let v = View::new(1e6, n, vec![Channel::new("DATA", 0, &e)]).unwrap();
        let c = crate::candidates(&v);
        assert!(!c.iter().any(|c| c.protocol == "uart"));
        let c = c.iter().find(|c| c.protocol == "ook").unwrap();
        assert!(c.score > 0.85 && c.params["bits"] == 24);
        assert!(rows(c).iter().all(|r| r["value"] == "a5c3f1"));
    }

    /// A motor's PWM, a sine at `f` periods a turn: a few of its periods look like a code's bits, again each turn.
    #[test]
    fn a_motors_pwm_is_no_code() {
        for (rate, period, turn) in [
            (1e6, 1000, 16.0),
            (1e6, 1000, 20.0),
            (8e6, 1000, 40.0),
            (8e6, 1000, 53.0),
        ] {
            let p: Vec<(i64, i64)> = (0..400)
                .map(|k| {
                    let d = 0.5 + 0.45 * (k as f64 / turn * std::f64::consts::TAU).sin();
                    (period, (period as f64 * d) as i64)
                })
                .collect();
            let (e, n) = line(&p);
            let v = View::new(rate, n, vec![Channel::new("U", 0, &e)]).unwrap();
            for c in crate::candidates(&v) {
                assert!(
                    c.score < 0.5 || !["ook", "onewire"].contains(&c.protocol.as_ref()),
                    "{} {} at {rate} {turn}",
                    c.protocol,
                    c.score
                );
            }
        }
    }

    #[test]
    fn text_is_no_code_of_widths() {
        // (8N1: "Hello, wireskein" twice, 100 ticks a bit)
        let (mut e, mut t, mut level) = (vec![], 1000i64, 1u32);
        for b in "Hello, wireskeinHello, wireskein".bytes() {
            for x in std::iter::once(0).chain((0..8).map(|k| b as u32 >> k & 1)).chain([1]) {
                if x != level {
                    e.push(t);
                    level = x;
                }
                t += 100;
            }
        }
        let ch = Channel::new("TX", 1, &e);
        assert!(!coded(&ch, 0, 800.0) && !coded(&ch, 1, 800.0));
    }
}
