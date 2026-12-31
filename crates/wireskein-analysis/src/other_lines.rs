//! What each line in no bus does (docs/analysis-format.md §4.3; Python's `_engine/other_lines.py`): a wire that never
//! moves beside a bus, a clock, an interrupt; and where no bus is read at all, why (nothing moves, a line changes faster
//! than it was sampled).

use crate::analog::LEAST_SWING_V;
use crate::{counter, drives, matrix};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};
use wireskein_core::pdm;
use wireskein_io::pyfmt::g;
use wireskein_io::{Analog, Line};

/// The changes of a line looked at, from its first: enough to tell, whatever its length.
const MOST: usize = 100_000;
/// A clock: this many periods at least, and all but one in ODD of them alike.
const PERIODS: usize = 5;
/// ... or, where each is as the others this nearly, this many (its rises' and its falls').
const FEW: (usize, f64) = (6, 0.02);
/// Of so many changes at most it is told how long it is high and low.
const HELD: usize = 40;
const ODD: usize = 50;
/// Of so many changes and more, three in five within three samples of the one before: too fast for the rate (half are
/// of a line of thin pulses).
const FAST: usize = 16;
/// A wave in bursts: so many and more, of so many periods each and more; the carriers infrared remotes use.
const BURSTS: (usize, usize) = (3, 4);
const REMOTE_HZ: (f64, f64) = (30e3, 60e3);
/// Pulses of one length, however far apart: so many; one in STRAY may be off, by twice at most (an interrupt while a
/// step is told).
const ALIKE: usize = 6;
const STRAY: usize = 50;
/// Its high (or its low) this share of the time or less: pulses, told by how long they are.
const PULSES: f64 = 0.1;
/// Two lines a quarter of a period apart: so many changes, this share of them one line's and the other's in turn, and
/// this share so near the middle of the two around it.
const QUARTER: (usize, f64, f64, f64) = (8, 0.85, 0.75, 0.2);
/// ... or, of so many changes where they take turns this surely, this share near the middle: one turned by hand rests at
/// each click.
const CLICKS: (usize, f64, f64) = (24, 0.9, 0.4);
/// A rotary encoder's contacts bounce: changes this near are one; then so many of each line and more, so many times as
/// far apart (the middle one).
const SETTLE_S: [f64; 4] = [3e-3, 1e-3, 0.3e-3, 0.1e-3];
const SETTLED: (usize, f64) = (8, 3.0);
/// A line at rest high, told low alone: a DHT's start or a 1-Wire reset (that long, so far apart and more) nobody
/// answers.
const ASKED: [(&str, f64, f64, f64); 2] = [("dht", 17.5e-3, 26e-3, 0.25), ("onewire", 470e-6, 520e-6, 2e-3)];
/// Two steady waves are so only where each is high about half the time, and nearer the middle.
const EVEN: (f64, f64, f64) = (0.4, 0.6, 0.6);
/// An I2S's clocks with no data beside them: so many bits a slot, two slots to one of WS; WS this near an audio's sample
/// rate, and on the bit clock's edges of one way: this near, in bits, this share of its own.
const SLOTS: [u32; 3] = [16, 24, 32];
const SAMPLE_HZ: [f64; 11] = [
    8000.0, 11025.0, 16000.0, 22050.0, 32000.0, 44100.0, 48000.0, 88200.0, 96000.0, 176400.0, 192000.0,
];
const SAMPLE_OFF: f64 = 0.02;
const IN_STEP: (f64, f64) = (0.15, 0.9);
/// A clock's high told as one share: its least and its most this near.
const STEADY: f64 = 0.02;
/// A fan tells its turns so often at most.
const TACHO_HZ: f64 = 1000.0;
/// Pulses so often, each so long: a servo's.
const SERVO_HZ: (f64, f64) = (40.0, 60.0);
const SERVO_S: (f64, f64) = (0.4e-3, 2.6e-3);
/// A radio receiver's channels, one after another on a line: so many, each told by the time from its pulse to the next,
/// then a rest; the pulses of one length.
const PPM_CHANNELS: (usize, usize) = (4, 12);
const PPM_S: (f64, f64) = (0.7e-3, 2.3e-3);
const PPM_REST_S: f64 = 2.7e-3;
const PPM_PULSE_S: (f64, f64) = (0.1e-3, 0.6e-3);
/// An ultrasonic distance sensor (HC-SR04): how long it is triggered, how much later its echo starts (all of them so
/// near), the shortest echo and the one that says nothing came back, in s; so many times and more; cm for each s of it.
const TRIGGER_S: (f64, f64) = (4e-6, 110e-6);
const ECHO_LATE_S: (f64, f64, f64) = (50e-6, 2.5e-3, 100e-6);
const ECHO_S: (f64, f64) = (100e-6, 25e-3);
const ECHOES: usize = 3;
const CM_A_S: f64 = 17150.0;
/// A contact that bounces: changes this near are of one press or release, those of two this far apart, so many at most
/// in one, so many presses and releases, so many of them bouncing.
const BOUNCE_S: (f64, f64) = (10e-3, 30e-3);
const BOUNCES: usize = 60;
const CONTACT: (usize, usize) = (3, 2);
/// The four phases of a stepper motor: so many lines alike in how often they change at most, so many steps, this share
/// of them as they must be; changes this near, of a step, are of one step.
const PHASES: (usize, usize, f64, f64) = (8, 8, 0.95, 0.2);
/// A square wave whose frequency changes (a buzzer, a fan's tacho): so many changes, each as long as the one before it
/// this near, this share of them; its highest over its lowest, at least.
const TONES: (usize, f64, f64, f64) = (24, 0.15, 0.9, 1.05);
/// A note: a frequency kept so long (a fiftieth either way); so many of them, those told at most, this near the scale's.
const NOTE_S: f64 = 0.04;
const NOTES: (usize, usize, f64) = (3, 32, 0.012);
const SCALE: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
/// A character now and then (`as_uart`): the rates tried, how far a change may be off its bit's end (in bits, and more
/// each bit), and so many changes in a character, or in those sent one after another (fewer fit a rate by chance).
const BAUDS: [u32; 13] = [
    1200, 2400, 4800, 9600, 19200, 38400, 57600, 115200, 230400, 460800, 500000, 921600, 1000000,
];
const OFF: (f64, f64) = (0.1, 0.015);
const TELLING: usize = 6;
/// So many pulses of one period after a rest are counted: a word's clocks.
const FEW_PULSES: usize = 64;
/// The rows told in words at most (the rest counted).
pub const MOST_SAID: usize = 16;

/// A time in s, to 0.1 us; a shorter one than 1 us to 1 ns.
pub(crate) fn secs(ticks: f64, rate: f64) -> f64 {
    let s = ticks / rate;
    let part = if s < 1e-6 { 1e9 } else { 1e7 };
    (s * part + 0.5).floor() / part
}

fn middle(v: &[i64]) -> f64 {
    let mut v = v.to_vec();
    v.sort_unstable();
    let n = v.len();
    if n == 0 {
        0.0
    } else {
        (v[(n - 1) / 2] + v[n / 2]) as f64 / 2.0
    }
}

/// The channels of a radio receiver's line (PPM), its pulses those from every other change of `seen`: frames of as many
/// of one length each, a rest between them; the frames a second and each channel's median time.
fn ppm(seen: &[i64], rate: f64) -> Option<(f64, Vec<f64>)> {
    let w: Vec<i64> = seen.as_chunks::<2>().0.iter().map(|p| p[1] - p[0]).collect();
    let m = middle(&w);
    let long = PPM_PULSE_S.0 * rate <= m && m <= PPM_PULSE_S.1 * rate;
    if !long || w.iter().any(|&x| 10.0 * (x as f64 - m).abs() > m.max(20.0)) {
        return None;
    }
    let lead: Vec<i64> = seen.iter().step_by(2).copied().collect();
    let per: Vec<i64> = lead.windows(2).map(|w| w[1] - w[0]).collect();
    let rests: Vec<usize> = (0..per.len()).filter(|&k| per[k] as f64 > PPM_REST_S * rate).collect();
    let frames: Vec<&[i64]> = rests.windows(2).map(|r| &per[r[0] + 1..r[1]]).collect();
    let n = frames.first()?.len();
    let told = |&&x: &&i64| (PPM_S.0 * rate..=PPM_S.1 * rate).contains(&(x as f64));
    if frames.len() < 2
        || !(PPM_CHANNELS.0..=PPM_CHANNELS.1).contains(&n)
        || frames.iter().any(|f| f.len() != n || f.iter().filter(told).count() < n)
    {
        return None;
    }
    let span = (lead[rests[rests.len() - 1]] - lead[rests[0]]) as f64;
    let channels = (0..n)
        .map(|k| secs(middle(&frames.iter().map(|f| f[k]).collect::<Vec<_>>()), rate))
        .collect();
    Some((rate * (rests.len() - 1) as f64 / span, channels))
}

/// The characters (8N1, at a usual rate) every change of a line that rests high fits, too few of them or too alike for a
/// UART to be claimed: one sent each second, say. Their rate, the first ones and how many.
fn as_uart(e: &[i64], step: i64, rate: f64) -> Option<Value> {
    for baud in BAUDS {
        let bit = rate / f64::from(baud);
        if bit < 6.0 * step as f64 {
            break;
        }
        // (run: the changes of the characters sent one after another up to here, whose starts fit the bits as well)
        let (mut got, mut i, mut most, mut run) = (vec![], 0, 0, 0);
        while i < e.len() {
            let (mut bits, mut k0, mut level, mut j) = (0u32, 0i64, 0u32, i + 1);
            let inside = |j: usize| j < e.len() && (e[j] as f64) < e[i] as f64 + 9.5 * bit;
            while inside(j) {
                let at = (e[j] - e[i]) as f64 / bit;
                let k = (at + 0.5).floor();
                if k as i64 <= k0 || (at - k).abs() > OFF.0 + OFF.1 * k + step as f64 / bit {
                    break;
                }
                bits |= ((1 << k as i64) - (1 << k0)) * level;
                (k0, level, j) = (k as i64, 1 - level, j + 1);
            }
            if level == 0 || inside(j) {
                break;
            }
            got.push(((bits | ((1 << 10) - (1 << k0))) >> 1) as u8);
            run += j - i;
            most = most.max(run);
            let next = e.get(j).map_or(f64::MAX, |x| (x - e[i]) as f64 / bit);
            if next > 11.5 || (next - next.round()).abs() > OFF.0 + 10.0 * OFF.1 + step as f64 / bit {
                run = 0;
            }
            i = j;
        }
        if i >= e.len() && most >= TELLING {
            let first = if got.iter().all(|x| *x == got[0]) { 1 } else { 16 };
            let hex: String = got.iter().take(first).map(|x| format!("{x:02x}")).collect();
            return Some(json!({"baud": baud, "hex": hex, "count": got.len()}));
        }
    }
    None
}

/// The characters of a line's `as_uart` in words: 'H' 'i', 'A' x5 (one again and again), 0x0a.
pub fn characters(u: &Value) -> String {
    let hex = u["hex"].as_str().unwrap_or("");
    let said: Vec<String> = (0..hex.len() / 2)
        .filter_map(|k| u8::from_str_radix(hex.get(2 * k..2 * k + 2)?, 16).ok())
        .map(|x| match x {
            0x21..=0x7E => format!("'{}'", x as char),
            _ => format!("0x{x:02x}"),
        })
        .collect();
    match (&said[..], u["count"].as_u64().unwrap_or(0)) {
        ([one], n) if n > 1 => format!("{one} x{n}"),
        (s, n) if n > s.len() as u64 => format!("{} ...", s.join(" ")),
        (s, _) => s.join(" "),
    }
}

/// A wave of one period in bursts with rests between them (an infrared remote's carrier), told by its rises: its
/// frequency, how many bursts and how long the shortest and the longest are.
fn bursts(rises: &[i64], step: i64, rate: f64) -> Option<Value> {
    if rises.len() <= PERIODS {
        return None;
    }
    let per: Vec<i64> = rises.windows(2).map(|w| w[1] - w[0]).collect();
    let mut sorted = per.clone();
    sorted.sort_unstable();
    let m = sorted[sorted.len() / 2];
    let in_burst = |p: &&i64| **p <= 2 * m;
    if m < 8 * step
        || per
            .iter()
            .filter(in_burst)
            .any(|p| 10 * (p - m).abs() > m.max(10 * step))
    {
        return None;
    }
    let all: Vec<&[i64]> = rises.chunk_by(|a, b| b - a <= 2 * m).collect();
    let (_, whole) = all.split_last()?;
    if all.len() < BURSTS.0 || whole.iter().any(|b| b.len() < BURSTS.1) {
        return None;
    }
    // (to its last period's end)
    let long = whole.iter().map(|b| b[b.len() - 1] - b[0] + m);
    let (least, most) = long.fold((i64::MAX, 0), |r, x| (r.0.min(x), r.1.max(x)));
    let (n, sum) = per.iter().filter(in_burst).fold((0, 0), |r, p| (r.0 + 1, r.1 + p));
    Some(
        json!({"does": "bursts", "freq_hz": rate * f64::from(n) / sum as f64, "bursts": all.len(),
                "burst_s": [secs(least as f64, rate), secs(most as f64, rate)]}),
    )
}

/// Whether a line's `bursts` are of a wave infrared remotes use.
pub fn as_a_remote(d: &Value) -> bool {
    (REMOTE_HZ.0..=REMOTE_HZ.1).contains(&d["freq_hz"].as_f64().unwrap_or(0.0))
}

/// A logic line: `still` at a level, a `clock` or a `servo`'s pulses, a radio receiver's channels (`ppm`), a time
/// station's seconds (`radio_clock`), `fast` for its rate, or `moves` (so many times).
fn logic(l: &Line, rate: f64) -> Value {
    let e = &l.edges;
    if e.is_empty() {
        return json!({"line": l.name, "does": "still", "level": l.initial});
    }
    let step = l.step.max(1);
    let seen = &e[..e.len().min(MOST)];
    if let Some(mut d) = crate::radio_clock::read(seen, l.initial, rate) {
        d["line"] = json!(l.name);
        return d;
    }
    if let Some(d) = asked(l, rate) {
        return d;
    }
    let rises: Vec<i64> = seen.iter().skip(l.initial as usize).step_by(2).copied().collect();
    let mut per: Vec<i64> = rises.windows(2).map(|w| w[1] - w[0]).collect();
    if per.len() >= PERIODS || few_alike(l, step, rate) {
        per.sort_unstable();
        let m = per[per.len() / 2];
        let odd = per.iter().filter(|&&p| 10 * (p - m).abs() > m.max(10 * step)).count();
        if m >= 4 * step && odd * ODD <= per.len() {
            let span = (rises[rises.len() - 1] - rises[0]) as f64;
            // (each rise's fall is the change after it)
            let highs: Vec<i64> = seen[l.initial as usize..]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|p| p[1] - p[0])
                .collect();
            let high: i64 = highs[..per.len()].iter().sum();
            let (least, most) = highs.iter().fold((i64::MAX, 0), |r, &x| (r.0.min(x), r.1.max(x)));
            let hz = rate * per.len() as f64 / span;
            let mut d = json!({"line": l.name, "does": "clock", "freq_hz": hz,
                               "duty": (high as f64 / span * 1e6 + 0.5).floor() / 1e6});
            let servo = SERVO_S.0 * rate <= least as f64 && most as f64 <= SERVO_S.1 * rate;
            if servo && (SERVO_HZ.0..=SERVO_HZ.1).contains(&hz) {
                d["does"] = json!("servo");
                d["high_s"] = json!([secs(least as f64, rate), secs(most as f64, rate)]);
            } else if high as f64 / span <= PULSES {
                d["does"] = json!("pulses");
                d["high_s"] = json!([secs(least as f64, rate), secs(most as f64, rate)]);
            } else if high as f64 / span >= 1.0 - PULSES {
                let lows = seen[l.initial as usize + 1..]
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|p| p[1] - p[0]);
                let (least, most) = lows.fold((i64::MAX, 0), |r, x| (r.0.min(x), r.1.max(x)));
                d["does"] = json!("pulses");
                d["low_s"] = json!([secs(least as f64, rate), secs(most as f64, rate)]);
            } else if crate::drives::a_tacho(&l.name) && hz < TACHO_HZ {
                d["rpm"] = json!((hz * 30.0).round());
            } else if (most - least) as f64 > (STEADY * m as f64).max(2.0 * step as f64) {
                let share = |x: i64| ((x as f64 / m as f64).min(1.0) * 1e4 + 0.5).floor() / 1e4;
                d["duty_range"] = json!([share(least), share(most)]);
            } else if e.len() <= 2 * FEW_PULSES && rises[0] > 2 * m {
                // (a few, after a rest: a word's clocks, no clock that runs)
                d["pulses"] = json!(e.len().div_ceil(2));
            }
            return d;
        }
    }
    if let Some(mut d) = bursts(&rises, step, rate) {
        // (five periods, a UART's half: its 'U's)
        let few = d["burst_s"][1].as_f64().unwrap_or(0.0) * d["freq_hz"].as_f64().unwrap_or(0.0) < 5.5;
        if !(few && l.initial == 1 && as_uart(seen, step, rate).is_some()) {
            d["line"] = json!(l.name);
            return d;
        }
    }
    // (its pulses high, or low)
    if let Some((hz, channels)) = [l.initial as usize, 1 - l.initial as usize]
        .iter()
        .find_map(|&k| ppm(&seen[k.min(seen.len())..], rate))
    {
        return json!({"line": l.name, "does": "ppm", "freq_hz": hz, "channels_s": channels});
    }
    let mut gaps: Vec<i64> = seen.windows(2).map(|w| w[1] - w[0]).collect();
    gaps.sort_unstable();
    let fast = e.len() >= FAST && gaps[gaps.len() * 3 / 5] <= 3 * step;
    let mut d = json!({"line": l.name, "does": if fast { "fast" } else { "moves" }, "changes": e.len()});
    if let Some(u) = (!fast && l.initial == 1).then(|| as_uart(seen, step, rate)).flatten() {
        d["as_uart"] = u;
    } else if !fast && let Some(mut p) = alike_pulses(seen, l.initial, step, rate) {
        d.as_object_mut().into_iter().for_each(|d| d.append(&mut p));
    } else if !fast && e.len() <= HELD {
        for (k, v) in ["high_s", "low_s"].into_iter().zip(held(e, l.initial, rate)) {
            if let Some(v) = v {
                d[k] = json!(v);
            }
        }
    }
    d
}

/// Whether a line changes a few times only, each period as the others: a light that blinks, once a second.
fn few_alike(l: &Line, step: i64, rate: f64) -> bool {
    let of: Vec<i64> = l.edges.windows(3).take(MOST).map(|w| w[2] - w[0]).collect();
    let (least, most) = of.iter().fold((i64::MAX, 0), |r, &x| (r.0.min(x), r.1.max(x)));
    of.len() >= FEW.0
        && (most - least) as f64 <= (FEW.1 * least as f64).max(2.0 * step as f64)
        && !(l.initial == 1 && as_uart(&l.edges, step, rate).is_some())
}

/// The shortest and the longest time a line is high and low, between its changes.
fn held(e: &[i64], initial: u8, rate: f64) -> [Option<[f64; 2]>; 2] {
    [1, 0].map(|level: usize| {
        let from = usize::from(initial as usize == level);
        let of = || (from..e.len().saturating_sub(1)).step_by(2).map(|k| e[k + 1] - e[k]);
        Some([of().min()?, of().max()?].map(|x| secs(x as f64, rate)))
    })
}

/// Pulses of one length that come as they please: a flow meter's, a wheel's, the steps told a motor's driver. How many,
/// how long (the shortest and the longest; high ones, or low), and the times from each to the next.
fn alike_pulses(seen: &[i64], initial: u8, step: i64, rate: f64) -> Option<serde_json::Map<String, Value>> {
    let of = |low: bool| {
        let from = ((initial == 1) != low) as usize;
        let p = seen.get(from..)?.as_chunks::<2>().0;
        let long: Vec<i64> = p.iter().map(|p| p[1] - p[0]).collect();
        let m = middle(&long);
        let off = |x: &&i64| (**x as f64 - m).abs() > (0.1 * m).max(2.0 * step as f64);
        let one = STRAY * long.iter().filter(off).count() <= long.len()
            && long.iter().all(|&x| 2.0 * x as f64 >= m && x as f64 <= 2.0 * m);
        (p.len() >= ALIKE && one && m >= 3.0 * step as f64).then_some((m, low, p, long))
    };
    let (_, low, p, long) = [of(false), of(true)]
        .into_iter()
        .flatten()
        .min_by(|a, b| a.0.total_cmp(&b.0))?;
    let ends = |v: &mut dyn Iterator<Item = i64>| {
        let (least, most) = v.fold((i64::MAX, 0), |r, x| (r.0.min(x), r.1.max(x)));
        json!([secs(least as f64, rate), secs(most as f64, rate)])
    };
    Some(serde_json::Map::from_iter([
        ("pulses".to_string(), json!(p.len())),
        (
            (if low { "low_s" } else { "high_s" }).to_string(),
            ends(&mut long.iter().copied()),
        ),
        (
            "apart_s".to_string(),
            ends(&mut p.windows(2).map(|w| w[1][0] - w[0][0])),
        ),
    ]))
}

/// An ultrasonic distance sensor's trigger and its echo: a pulse of the one, and after a while that is always the same
/// one of the other, as long as the sound took there and back. How often, how far (the least, the most, the last; in cm)
/// and how often nothing came back.
fn ultrasonic(trigger: &Line, echo: &Line, rate: f64) -> Option<Value> {
    let of = |l: &Line| -> Vec<[i64; 2]> {
        let e = &l.edges[..l.edges.len().min(MOST)];
        e.get(l.initial as usize..).unwrap_or(&[]).as_chunks::<2>().0.to_vec()
    };
    let (t, e) = (of(trigger), of(echo));
    let long = |p: &[i64; 2]| (p[1] - p[0]) as f64 / rate;
    let step = trigger.step.max(echo.step).max(1) as f64 / rate;
    if t.len() < ECHOES
        || e.len() < ECHOES
        || t.iter()
            .any(|p| !(TRIGGER_S.0 - step..=TRIGGER_S.1 + step).contains(&long(p)))
        || e.iter().any(|p| long(p) < ECHO_S.0)
    {
        return None;
    }
    // (each echo after a trigger of its own; the first may be of one before the recording)
    let (mut late, mut got) = (vec![], vec![]);
    for (k, p) in e.iter().enumerate() {
        let n = t.partition_point(|x| x[1] <= p[0]);
        if n > 0 && (k == 0 || e[k - 1][0] < t[n - 1][0]) {
            late.push(p[0] - t[n - 1][1]);
            got.push(long(p));
        }
    }
    let (least, most) = late.iter().fold((i64::MAX, 0), |r, &x| (r.0.min(x), r.1.max(x)));
    if got.len() < ECHOES
        || got.len() + 1 < e.len()
        || (got.len() as f64) < 0.8 * (t.len() - 1) as f64
        || least as f64 / rate < ECHO_LATE_S.0
        || most as f64 / rate > ECHO_LATE_S.1
        || (most - least) as f64 / rate > ECHO_LATE_S.2 + 2.0 * step
    {
        return None;
    }
    let cm: Vec<f64> = got.iter().filter_map(|s| echo_cm(*s)).collect();
    let mut d = json!({"does": "ultrasonic", "count": got.len(), "out_of_reach": got.len() - cm.len()});
    if let Some(last) = cm.last() {
        let (least, most) = cm
            .iter()
            .fold((f64::INFINITY, 0.0f64), |r, &x| (r.0.min(x), r.1.max(x)));
        d["distance_cm"] = json!([least, most]);
        d["last_cm"] = json!(last);
    }
    Some(d)
}

/// A button's or a switch's contact, that bounces: each press and release several changes close together, that end at
/// the other level. How many presses, how long the longest bounce is, how long it was held.
fn contact(l: &Line, rate: f64) -> Option<Value> {
    let e = &l.edges;
    if e.len() > MOST {
        return None;
    }
    let all: Vec<&[i64]> = e.chunk_by(|a, b| ((b - a) as f64) < BOUNCE_S.0 * rate).collect();
    let far = |w: &[&[i64]]| (w[1][0] - w[0][w[0].len() - 1]) as f64 >= BOUNCE_S.1 * rate;
    if all.len() < CONTACT.0
        || all.iter().any(|c| c.len() % 2 == 0 || c.len() > BOUNCES)
        || all.iter().filter(|c| c.len() > 1).count() < CONTACT.1
        || !all.windows(2).all(far)
    {
        return None;
    }
    let bounce = all.iter().map(|c| c[c.len() - 1] - c[0]).max().unwrap_or(0);
    let held: Vec<i64> = all.windows(2).step_by(2).map(|w| w[1][0] - w[0][0]).collect();
    let (least, most) = held.iter().fold((i64::MAX, 0), |r, &x| (r.0.min(x), r.1.max(x)));
    Some(
        json!({"does": "contact", "changes": e.len(), "presses": all.len().div_ceil(2),
                "bounce_s": secs(bounce as f64, rate), "held_s": [secs(least as f64, rate), secs(most as f64, rate)]}),
    )
}

/// A square wave whose frequency changes: a buzzer's tune or siren, a fan's tacho as it speeds up. The lowest and the
/// highest, and the notes where they are the scale's (A4 at 440 Hz).
fn tones(l: &Line, rate: f64) -> Option<Value> {
    let (e, step) = (&l.edges[..l.edges.len().min(MOST)], l.step.max(1));
    let g: Vec<i64> = e.windows(2).map(|w| w[1] - w[0]).collect();
    if g.len() < TONES.0 {
        return None;
    }
    let near = |w: &[i64]| (w[1] - w[0]).abs() as f64 <= (TONES.1 * w[0].max(w[1]) as f64).max(2.0 * step as f64);
    let like: Vec<bool> = g.windows(2).map(near).collect();
    let mut sorted = g.clone();
    sorted.sort_unstable();
    if (like.iter().filter(|x| **x).count() as f64) < TONES.2 * like.len() as f64 || sorted[g.len() / 2] < 3 * step {
        return None;
    }
    let twice = like
        .windows(3)
        .enumerate()
        .filter(|(_, w)| w.iter().all(|x| *x))
        .map(|(k, _)| e[k + 4] - e[k]);
    let (least, most) = twice.fold((i64::MAX, 0), |r, x| (r.0.min(x), r.1.max(x)));
    if most == 0 || (most as f64) < TONES.3 * least as f64 {
        return None;
    }
    let mut d = json!({"does": "tones", "changes": l.edges.len(),
                       "freq_hz": [2.0 * rate / most as f64, 2.0 * rate / least as f64]});
    let (mut kept, mut k) = (vec![], 0);
    while k + 2 < e.len() {
        let (first, mut j) = (e[k + 2] - e[k], k + 1);
        let same = (first as f64 / 50.0).max(2.0 * step as f64);
        while j + 2 < e.len() && (e[j + 2] - e[j] - first).abs() as f64 <= same {
            j += 1;
        }
        // (the edges from k to j + 1 are its own)
        let long = (e[j + 1] - e[k]) as f64;
        if long >= NOTE_S * rate {
            kept.push((j + 1 - k) as f64 / 2.0 * rate / long);
        }
        k = j + 1;
    }
    let names: Option<Vec<String>> = kept.iter().map(|f| note(*f)).collect();
    if let Some(mut names) = names.filter(|n| n.len() >= NOTES.0 && n.iter().any(|x| *x != n[0])) {
        names.truncate(NOTES.1);
        d["notes"] = json!(names);
    }
    Some(d)
}

/// The note of the scale a frequency is: "C4", "F#5".
fn note(f: f64) -> Option<String> {
    let n = (12.0 * (f / 440.0).log2() + 0.5).floor();
    let near = (f / (440.0 * 2f64.powf(n / 12.0)) - 1.0).abs() <= NOTES.2;
    let n = n as i64 + 9;
    near.then(|| format!("{}{}", SCALE[n.rem_euclid(12) as usize], 4 + n.div_euclid(12)))
}

/// The bits of a microphone (`pdm`) on the clock beside.
fn microphone(clock: &Line, data: &Line, rate: f64) -> Option<Value> {
    let m = pdm::read(&clock.edges, (&data.edges, data.initial), rate)?;
    Some(json!({"does": "pdm", "freq_hz": m.freq_hz, "channels": m.level_db.len(), "level_db": m.level_db}))
}

/// Where in a turn four lines are, a bit each: one of them, or two beside each other.
fn turned(state: u8) -> Option<i8> {
    [1, 3, 2, 6, 4, 12, 8, 9]
        .iter()
        .position(|s| *s == state)
        .map(|k| k as i8)
}

/// Four lines as the phases of a stepper motor: one after another in a ring, alone (`wave`), two at a time (`full`) or
/// both in turn (`half`). The lines in the ring's order, the way most steps go; the steps that way and back, and how
/// many a second.
fn phases(l: [&Line; 4], rate: f64) -> Option<Value> {
    let mut t: Vec<(i64, u8)> = vec![];
    for (k, l) in l.iter().enumerate() {
        t.extend(l.edges.iter().take(MOST).map(|e| (*e, 1 << k)));
    }
    t.sort_unstable();
    let mut gaps: Vec<i64> = t.windows(2).map(|w| w[1].0 - w[0].0).collect();
    gaps.sort_unstable();
    let step = *gaps.get(gaps.len() * 3 / 4)?;
    let near = PHASES.3 * step as f64;
    let mut state = (0..4).fold(0, |s, k| s | (l[k].initial & 1) << k);
    let (mut states, mut at) = (vec![state], vec![]);
    for c in t.chunk_by(|a, b| ((b.0 - a.0) as f64) <= near) {
        state = c.iter().fold(state, |s, x| s ^ x.1);
        states.push(state);
        at.push(c[0].0);
    }
    if states.len() < PHASES.1 {
        return None;
    }
    let enough = |n: usize| n as f64 >= PHASES.2 * (states.len() - 1) as f64;
    for ring in [[0, 1, 2, 3], [0, 1, 3, 2], [0, 2, 1, 3]] {
        let of = |s: u8| turned((0..4).fold(0, |x, k| x | (s >> ring[k] & 1) << k));
        let places: Vec<Option<i8>> = states.iter().map(|s| of(*s)).collect();
        for (mode, by, odd) in [("half", 1, None), ("wave", 2, Some(0)), ("full", 2, Some(1))] {
            let (mut on, mut back) = (0, 0);
            for w in places.windows(2) {
                if let [Some(a), Some(b)] = w
                    && odd.is_none_or(|o| a % 2 == o)
                {
                    let d = (b - a + 12) % 8 - 4;
                    on += (d == by) as usize;
                    back += (d == -by) as usize;
                }
            }
            let mut been: Vec<i8> = places.iter().flatten().copied().collect();
            been.sort_unstable();
            been.dedup();
            if !enough(on + back) || been.len() < 8 / by as usize {
                continue;
            }
            // (in the order it turns, from the first of them)
            let mut order = ring;
            if back > on {
                order[1..].reverse();
            }
            let mut apart: Vec<i64> = at.windows(2).map(|w| w[1] - w[0]).collect();
            apart.sort_unstable();
            let hz = rate / apart[apart.len() / 2] as f64;
            return Some(
                json!({"does": "phases", "phases": order.map(|k| l[k].name.clone()), "mode": mode,
                               "freq_hz": hz, "steps": [on.max(back), on.min(back)]}),
            );
        }
    }
    None
}

/// The sets of four lines alike in how often they change (`at`: their places, `n`: the changes of each).
fn fours(at: &[usize], n: &[usize]) -> Vec<[usize; 4]> {
    let mut out = vec![];
    for (i, &a) in at.iter().enumerate() {
        let like = |k: &&usize| n[**k].abs_diff(n[a]) as f64 <= (0.1 * n[a] as f64).max(2.0);
        let rest: Vec<usize> = at[i + 1..].iter().filter(like).copied().collect();
        if n[a] < 4 || rest.len() >= PHASES.0 {
            continue;
        }
        for (j, &b) in rest.iter().enumerate() {
            for (k, &c) in rest.iter().enumerate().skip(j + 1) {
                out.extend(rest[k + 1..].iter().map(|&d| [a, b, c, d]));
            }
        }
    }
    out
}

/// Whether `slow` is `of` sampled more slowly (the same signal recorded at two rates, to compare them): its changes on a
/// grid of time, not one apart each, and each where the other line's level is first another on that grid.
fn sampled(of: &Line, slow: &Line) -> bool {
    let e = &slow.edges;
    let (mut grid, mut even) = (0, true);
    for w in e.windows(2) {
        let (mut a, mut b) = (w[1] - w[0], grid);
        while b != 0 {
            (a, b) = (b, a % b);
        }
        even &= grid == 0 || w[1] - w[0] == e[1] - e[0];
        grid = a;
    }
    if grid < 2 || even {
        return false;
    }
    let at = |x: i64| x + (e[0] - x).rem_euclid(grid);
    let mut seen = of
        .edges
        .chunk_by(|a, b| at(*a) == at(*b))
        .filter(|c| c.len() % 2 == 1)
        .map(|c| at(c[0]));
    // (one more may be too near the end to be seen)
    e.iter().all(|x| seen.next() == Some(*x)) && seen.count() <= 1
}

/// The steps one way and the other of two lines a quarter of a period apart, as a rotary encoder's are; None where they
/// are not. `steady`: both are a steady wave, a PWM's as likely.
fn encoder(a: &Line, b: &Line, steady: bool) -> Option<(usize, usize)> {
    let of = |l: &Line| l.edges[..l.edges.len().min(MOST)].to_vec();
    let (ea, eb) = (of(a), of(b));
    if ea.len().min(eb.len()) * 2 < QUARTER.0 {
        return None;
    }
    let mut t: Vec<(i64, bool)> = ea.into_iter().map(|x| (x, false)).collect();
    t.extend(eb.into_iter().map(|x| (x, true)));
    t.sort_by_key(|x| x.0);
    let turn: Vec<bool> = t.windows(2).map(|w| w[0].1 != w[1].1).collect();
    if (turn.iter().filter(|x| **x).count() as f64) < QUARTER.1 * turn.len() as f64 {
        return None;
    }
    // (one line's changes all exactly as far apart: nothing turned by hand)
    let even = |l: &Line| l.edges.windows(3).all(|w| w[1] - w[0] == w[2] - w[1]);
    let steady = steady || even(a) || even(b);
    // (a change between two of the other line's, near the middle of them: two halves of a bridge change together)
    let amid: Vec<(i64, i64)> = (1..turn.len())
        .filter(|&k| turn[k] && turn[k - 1])
        .map(|k| (t[k].0 - t[k - 1].0, t[k + 1].0 - t[k].0))
        .collect();
    let sure = turn.iter().filter(|x| **x).count() as f64 >= CLICKS.1 * turn.len() as f64;
    let share = if sure && !steady && t.len() >= CLICKS.0 {
        CLICKS.2
    } else {
        QUARTER.2
    };
    let middle = if steady { EVEN.2 } else { QUARTER.3 };
    let near = |x: &&(i64, i64)| x.0.min(x.1) as f64 >= middle * x.0.max(x.1) as f64;
    if (amid.iter().filter(near).count() as f64) < share * amid.len() as f64 {
        return None;
    }
    if sampled(a, b) || sampled(b, a) {
        return None;
    }
    let (mut at, mut ahead) = ([a.initial & 1, b.initial & 1], 0);
    for &(_, of_b) in &t {
        at[of_b as usize] ^= 1;
        // (after its change a line is as the other, or not: which one leads)
        ahead += ((at[0] == at[1]) == of_b) as usize;
    }
    Some((ahead, t.len() - ahead))
}

/// A line whose changes nearer than so much are one, or none where they end at the level they began at; and the longest
/// such bounce.
fn settled(l: &Line, near: f64) -> (Line, i64) {
    let e = &l.edges[..l.edges.len().min(MOST)];
    let mut long = 0;
    let mut edges = vec![];
    for c in e.chunk_by(|a, b| ((b - a) as f64) < near) {
        long = long.max(c[c.len() - 1] - c[0]);
        edges.extend((c.len() % 2 == 1).then_some(c[0]));
    }
    (Line { edges, ..l.clone() }, long)
}

/// A rotary encoder whose contacts bounce, read as its changes settle: its steps, the longest bounce, and how near the
/// changes of one are (ticks).
fn bouncing_encoder(a: &Line, b: &Line, rate: f64) -> Option<((usize, usize), f64, f64)> {
    for s in SETTLE_S {
        let ((x, long), (y, long_y)) = (settled(a, s * rate), settled(b, s * rate));
        if x.edges.len().min(y.edges.len()) < SETTLED.0 {
            continue;
        }
        let mut t = [&x.edges[..], &y.edges[..]].concat();
        t.sort_unstable();
        let gaps: Vec<i64> = t.windows(2).map(|w| w[1] - w[0]).collect();
        if middle(&gaps) >= SETTLED.1 * s * rate
            && let Some(n) = encoder(&x, &y, false)
            && !sampled(a, b)
            && !sampled(b, a)
        {
            return Some((n, secs(long.max(long_y) as f64, rate), s * rate));
        }
    }
    None
}

/// A sensor asked again and again, and no answer on the line: a DHT's start, a 1-Wire reset.
fn asked(l: &Line, rate: f64) -> Option<Value> {
    let e = &l.edges[..l.edges.len().min(MOST)];
    if l.initial == 0 || e.len() < 4 || !e.len().is_multiple_of(2) {
        return None;
    }
    let low = e.as_chunks::<2>().0.iter().map(|p| p[1] - p[0]);
    let (least, most) = low.fold((i64::MAX, 0), |r, x| (r.0.min(x), r.1.max(x)));
    let apart = e[1..].as_chunks::<2>().0.iter().map(|p| p[1] - p[0]).min()?;
    let step = l.step.max(1) as f64;
    let (to, ..) = ASKED.iter().find(|(_, a, b, far)| {
        a * rate - step <= least as f64 && most as f64 <= b * rate + step && apart as f64 >= far * rate
    })?;
    Some(json!({"line": l.name, "does": "asked", "to": to, "count": e.len() / 2,
                "low_s": [secs(least as f64, rate), secs(most as f64, rate)]}))
}

/// The bits a slot of an I2S whose bit clock (of the frequency `f`) and WS (`fs`) two steady lines are, or None.
fn i2s_clocks(bit: &Line, ws: &Line, f: f64, fs: f64, rate: f64) -> Option<u32> {
    let slot = SLOTS.into_iter().find(|&n| {
        let n = 2.0 * n as f64;
        (f / fs / n - 1.0).abs() < 0.5 / n
    })?;
    if SAMPLE_HZ.iter().all(|x| (fs / x - 1.0).abs() > SAMPLE_OFF) {
        return None;
    }
    let e = &bit.edges[..bit.edges.len().min(MOST)];
    let w = &ws.edges[..ws.edges.len().min(MOST)];
    let w: Vec<i64> = w.iter().copied().filter(|&x| x > e[1] && x < e[e.len() - 2]).collect();
    let near = (IN_STEP.0 * rate / f).max(bit.step.max(1) as f64);
    let in_step = |way: usize| {
        let way: Vec<i64> = e.iter().skip(way).step_by(2).copied().collect();
        let on = w.iter().filter(|&&x| {
            let k = way.partition_point(|&y| y < x).clamp(1, way.len() - 1);
            (way[k] - x).abs().min((x - way[k - 1]).abs()) as f64 <= near
        });
        !w.is_empty() && on.count() as f64 >= IN_STEP.1 * w.len() as f64
    };
    (in_step(0) || in_step(1)).then_some(slot)
}

/// A signal of volts too small to be read as digital is told by its two ends from this swing on.
const SMALL_SWING_V: f64 = 0.05;

/// What a voltage no digital line was made of does: `still` at a level, or a `voltage` between two.
pub fn voltage(name: &str, unit: &str, low: f64, high: f64) -> Value {
    // (a current of a few µA, a charge of some mAh are not nothing: another unit's to four digits)
    let round = |v: f64| match unit {
        "V" => (v * 100.0 + 0.5).floor() / 100.0,
        _ => format!("{v:.3e}").parse().unwrap_or(v),
    };
    // (a signal from zero up, too small to be read as digital: a probe's x10 that nobody told the scope of)
    let small = low <= high / 3.0 && high - low >= SMALL_SWING_V;
    if unit == "V" && high - low < LEAST_SWING_V && !small {
        json!({"line": name, "does": "still", "volts": round((low + high) / 2.0)})
    } else {
        json!({"line": name, "does": "voltage", "low": round(low), "high": round(high), "unit": unit})
    }
}

/// Whether a line's voltage (an entry of `other_lines`) moves too little for it to be read as digital unasked.
pub fn too_small(d: &Value) -> bool {
    let v = |k: &str| d[k].as_f64().unwrap_or(0.0);
    d["does"] == "voltage" && d["unit"] == "V" && v("high") - v("low") < LEAST_SWING_V
}

/// A line of a bus recorded at a second place (after a level shifter, a clock handed back): which, and how much later
/// it changes there.
fn same(line: &Line, lines: &[Line], used: &[&str], rate: f64) -> Option<Value> {
    use wireskein_core::{copies, view::Channel};
    if line.edges.len() < copies::FEWEST {
        return None;
    }
    let of = |l: &Line| copies::lag(&channel(l), &channel(line)).map(|late| (l.name.clone(), late));
    fn channel(l: &Line) -> Channel<'_> {
        Channel::new(&l.name, l.initial, &l.edges)
    }
    let (with, late) = (lines.iter())
        .filter(|l| used.contains(&l.name.as_str()))
        .find_map(of)?;
    let late_s = (late as f64 / rate * 1e10).round() / 1e10;
    Some(json!({"line": line.name, "does": "same", "with": with, "late_s": late_s}))
}

/// A time to three digits, down to ns, and whether it is after (`late_s` of a `same`): "41.7 ns".
pub fn late(d: &Value) -> Option<(String, bool)> {
    let s = d["late_s"].as_f64().filter(|s| *s != 0.0)?;
    Some((time(s.abs()), s > 0.0))
}

/// What the lines of a part that no claim has (`used`: those the claims have) do, one entry a line; `analog`: its voltages (those a line of
/// `lines` was made of are told by it), of the channels `pins` alone where some are asked for.
pub fn of(lines: &[Line], analog: &[Analog], pins: Option<&[String]>, used: &[&str], rate: f64) -> Vec<Value> {
    // (looked up by name, not searched for: a wide bus of a simulation is thousands of lines)
    let mut by_name: HashMap<&str, &Line> = HashMap::with_capacity(lines.len());
    for l in lines {
        by_name.entry(l.name.as_str()).or_insert(l);
    }
    let line_of = |d: &Value| d["line"].as_str().and_then(|n| by_name.get(n).copied());
    let taken: HashSet<&str> = used.iter().copied().collect();
    let mut out: Vec<Value> = lines
        .iter()
        .filter(|l| !taken.contains(l.name.as_str()))
        .map(|l| same(l, lines, used, rate).unwrap_or_else(|| logic(l, rate)))
        .collect();
    let own = |out: &[Value], kinds: &[&str]| -> Vec<&Line> {
        (out.iter().filter(|d| kinds.iter().any(|k| d["does"] == *k)))
            .filter_map(line_of)
            .collect()
    };
    let put = |out: &mut Vec<Value>, d: Value| {
        if let Some(x) = out.iter_mut().find(|x| x["line"] == d["line"]) {
            *x = d;
        }
    };
    let moving = ["pulses", "moves", "clock", "servo", "fast"];
    for d in matrix::find(&own(&out, &[&moving[..], &["still"]].concat()), rate) {
        put(&mut out, d);
    }
    for d in drives::find(&own(&out, &moving), rate) {
        put(&mut out, d);
    }
    for d in counter::find(&own(&out, &moving), rate) {
        put(&mut out, d);
    }
    let free = |d: &Value| {
        let duty = d["duty"].as_f64();
        let may = d["does"] == "moves" || duty.is_some_and(|d| (EVEN.0..=EVEN.1).contains(&d));
        line_of(d).filter(|_| may).map(|l| (l, duty.is_some()))
    };
    for i in 0..out.len() {
        for j in i + 1..out.len() {
            let Some((a, x)) = free(&out[i]) else {
                break;
            };
            let Some((b, y)) = free(&out[j]) else {
                continue;
            };
            if let Some((n, back)) = encoder(a, b, x && y) {
                let told = |me: &Line, other: &Line, steps: [usize; 2]| {
                    json!({"line": me.name, "does": "encoder", "changes": me.edges.len(), "with": other.name,
                           "steps": steps})
                };
                (out[i], out[j]) = (told(a, b, [n, back]), told(b, a, [back, n]));
            }
        }
    }
    let apart = |d: &Value| {
        ["pulses", "moves", "clock", "servo", "fast"]
            .iter()
            .any(|k| d["does"] == *k)
    };
    for i in 0..out.len() {
        for j in 0..out.len() {
            // (one trigger may be of several sensors)
            let shared = out[i]["part"] == "trigger";
            if !shared && !apart(&out[i]) {
                break;
            }
            let both = i != j && apart(&out[j]);
            if let (true, Some(a), Some(b)) = (both, line_of(&out[i]), line_of(&out[j]))
                && let Some(d) = ultrasonic(a, b, rate)
            {
                let told = [(i, "trigger", a, b), (j, "echo", b, a)];
                for (k, part, me, other) in told.into_iter().skip(shared as usize) {
                    out[k] = d.clone();
                    out[k]["line"] = json!(me.name);
                    out[k]["part"] = json!(part);
                    out[k]["with"] = json!(other.name);
                }
            }
        }
    }
    let changes: Vec<usize> = out.iter().map(|d| line_of(d).map_or(0, |l| l.edges.len())).collect();
    let free: Vec<usize> = (0..out.len())
        .filter(|&k| apart(&out[k]) || out[k]["does"] == "encoder")
        .collect();
    for four in fours(&free, &changes) {
        let Some(l) = four.iter().map(|&k| line_of(&out[k])).collect::<Option<Vec<_>>>() else {
            continue;
        };
        if four.iter().all(|&k| out[k]["does"] != "phases")
            && let Some(d) = phases([l[0], l[1], l[2], l[3]], rate)
        {
            for (k, l) in four.into_iter().zip(l) {
                out[k] = d.clone();
                out[k]["line"] = json!(l.name);
            }
        }
    }
    for i in 0..out.len() {
        let clock = line_of(&out[i]).filter(|_| out[i]["does"] == "clock");
        let Some(clock) = clock.filter(|c| pdm::clock(&c.edges, rate).is_some()) else {
            continue;
        };
        let read = |d: &Value| line_of(d).and_then(|l| Some((l, microphone(clock, l, rate)?)));
        let found = (0..out.len())
            .filter(|&j| out[j]["does"] == "moves")
            .find_map(|j| read(&out[j]).map(|r| (j, r)));
        if let Some((j, (data, d))) = found {
            for (k, part, me, other) in [(i, "clock", clock, data), (j, "data", data, clock)] {
                out[k] = d.clone();
                out[k]["line"] = json!(me.name);
                out[k]["part"] = json!(part);
                out[k]["with"] = json!(other.name);
            }
        }
    }
    let yet = |d: &Value| d["does"] == "moves" && d["as_uart"].is_null();
    for i in 0..out.len() {
        for j in i + 1..out.len() {
            if !yet(&out[i]) {
                break;
            }
            if yet(&out[j])
                && let (Some(a), Some(b)) = (line_of(&out[i]), line_of(&out[j]))
                && let Some(((n, back), bounce, _)) = bouncing_encoder(a, b, rate)
            {
                let told = |me: &Line, other: &Line, steps: [usize; 2]| {
                    json!({"line": me.name, "does": "encoder", "changes": me.edges.len(), "with": other.name,
                           "steps": steps, "bounce_s": bounce})
                };
                (out[i], out[j]) = (told(a, b, [n, back]), told(b, a, [back, n]));
            }
        }
    }
    for d in out
        .iter_mut()
        .filter(|d| d["does"] == "moves" && d["as_uart"].is_null())
    {
        let alike = d["pulses"].is_u64();
        let what = |l| contact(l, rate).or_else(|| if alike { None } else { tones(l, rate) });
        if let Some(mut c) = line_of(d).and_then(what) {
            c["line"] = d["line"].clone();
            *d = c;
        }
    }
    if out.iter().all(|d| d["does"] == "still" || d["does"] == "clock") {
        let hz = |d: &Value| d["freq_hz"].as_f64().unwrap_or(0.0);
        let even = |d: &Value| d["duty"].as_f64().is_some_and(|x| (EVEN.0..=EVEN.1).contains(&x));
        let mut clocks: Vec<usize> = (0..out.len()).filter(|&k| even(&out[k])).collect();
        clocks.sort_by(|&i, &j| hz(&out[j]).total_cmp(&hz(&out[i])));
        for (k, &i) in clocks.iter().enumerate() {
            for &j in &clocks[k + 1..] {
                if out[i]["does"] != "clock" || out[j]["does"] != "clock" {
                    continue;
                }
                let (Some(a), Some(b)) = (line_of(&out[i]), line_of(&out[j])) else {
                    continue;
                };
                let fs = hz(&out[j]);
                if let Some(n) = i2s_clocks(a, b, hz(&out[i]), fs, rate) {
                    let told = |me: &Line, other: &Line| {
                        json!({"line": me.name, "does": "i2s_clocks", "freq_hz": fs, "slot_bits": n,
                               "with": other.name})
                    };
                    (out[i], out[j]) = (told(a, b), told(b, a));
                }
            }
        }
    }
    let buses: Vec<&Line> = lines.iter().filter(|l| taken.contains(l.name.as_str())).collect();
    for d in crate::beside::find(&own(&out, &[&moving[..], &["contact", "tones"]].concat()), &buses, rate) {
        put(&mut out, d);
    }
    let asked = |a: &&Analog| pins.is_none_or(|p| p.is_empty() || p.contains(&a.name));
    for a in analog
        .iter()
        .filter(asked)
        .filter(|a| !by_name.contains_key(a.name.as_str()))
    {
        if let Some(v) = a.volts().filter(|v| !v.is_empty()) {
            let (low, high) = v
                .iter()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |r, &x| (r.0.min(x), r.1.max(x)));
            // (a meter's gaps have no value; one of nothing else is told of by nothing)
            if low <= high {
                out.push(voltage(&a.name, &a.unit, low, high));
            }
        }
    }
    debug_assert!(
        (out.iter().filter_map(|d| d.as_object()).flat_map(|d| d.keys()))
            .all(|k| crate::order::OTHER_LINES.contains(&k.as_str())),
        "a key with no place in order::OTHER_LINES: {out:?}"
    );
    out
}

/// A frequency to four digits: "1 MHz", "32.77 kHz".
pub fn hz(f: f64) -> String {
    let (v, u) = match f {
        f if f >= 1e6 => (f / 1e6, "MHz"),
        f if f >= 1e3 => (f / 1e3, "kHz"),
        _ => (f, "Hz"),
    };
    format!("{} {u}", g(v, 4))
}

/// The lines that claims as documents have.
pub fn used(claims: &[Value]) -> Vec<&str> {
    let roles = claims.iter().filter_map(|c| c["roles"].as_object());
    roles.flat_map(|r| r.values()).filter_map(|l| l.as_str()).collect()
}

/// The lines that do the same together, in the order they come: their names, and one's entry. `what`: what it does, told.
pub fn alike(does: &[Value], what: impl Fn(&Value) -> String) -> Vec<(Vec<&str>, &Value)> {
    let mut told: Vec<(String, Vec<&str>, &Value)> = vec![];
    for d in does {
        let (w, name) = (what(d), d["line"].as_str().unwrap_or(""));
        match told.iter_mut().find(|t| t.0 == w) {
            Some(t) => t.1.push(name),
            None => told.push((w, vec![name], d)),
        }
    }
    told.into_iter().map(|(_, names, d)| (names, d)).collect()
}

/// A time to three digits: "10 us", "1.5 ms".
pub fn time(s: f64) -> String {
    let (v, u) = match s {
        s if s >= 1.0 => (s, "s"),
        s if s >= 1e-3 => (s * 1e3, "ms"),
        s if s >= 1e-6 || s <= 0.0 => (s * 1e6, "us"),
        s => (s * 1e9, "ns"),
    };
    format!("{} {u}", g(v, 3))
}

/// How long a line's `pulses` or `bursts` are: "10 us", "1 ms to 1.5 ms" with `to` between; first, whether the pulses
/// are low ones.
pub fn long(d: &Value, to: &str) -> (bool, String) {
    let low = d["low_s"].is_array();
    let v = match d["burst_s"].is_array() {
        true => &d["burst_s"],
        false => &d[if low { "low_s" } else { "high_s" }],
    };
    let mut t: Vec<String> = [0, 1].iter().map(|&k| time(v[k].as_f64().unwrap_or(0.0))).collect();
    t.dedup();
    (low, t.join(to))
}

/// Two times, the least and the most, once where they are alike.
pub fn spread(v: &Value, to: &str) -> String {
    let mut t: Vec<String> = [0, 1].iter().map(|&k| time(v[k].as_f64().unwrap_or(0.0))).collect();
    t.dedup();
    t.join(to)
}

/// How long a line of a few changes is high and low.
pub fn levels<'a>(d: &'a Value, to: &str) -> Vec<(&'a str, String)> {
    let few = d["does"] == "moves" && !d["pulses"].is_u64();
    ([("high", "high_s"), ("low", "low_s")].into_iter())
        .filter(|(_, k)| few && d[*k].is_array())
        .map(|(n, k)| (n, spread(&d[k], to)))
        .collect()
}

/// How far apart its pulses are, the least and the most.
pub fn apart(d: &Value, to: &str) -> String {
    let mut t: Vec<String> = [0, 1].map(|k| time(d["apart_s"][k].as_f64().unwrap_or(0.0))).to_vec();
    t.dedup();
    t.join(to)
}

/// How far an ultrasonic sensor measured, the least and the most, in cm.
pub fn distances(d: &Value, to: &str) -> String {
    let mut t = list(&d["distance_cm"], 1.0);
    t.dedup();
    t.join(to)
}

/// What an ultrasonic sensor's echo of so many seconds measured, to a tenth of a cm; None: nothing came back.
pub fn echo_cm(seconds: f64) -> Option<f64> {
    (seconds < ECHO_S.1).then(|| (seconds * CM_A_S * 10.0 + 0.5).floor() / 10.0)
}

/// The presses and releases of a contact that bounces (`contact`): from the first change of each to its last, and how
/// many; those clean are left out. `with`: the other line of a rotary encoder that bounces.
pub(crate) fn bounces(l: &Line, with: Option<&Line>, rate: f64) -> impl Iterator<Item = (i64, i64, usize)> {
    let settles = with.and_then(|o| bouncing_encoder(l, o, rate)).map(|x| x.2);
    let near = settles.unwrap_or(BOUNCE_S.0 * rate);
    (l.edges.chunk_by(move |a, b| ((b - a) as f64) < near))
        .filter(|c| c.len() > 1)
        .map(|c| (c[0], c[c.len() - 1], c.len()))
}

/// The echoes of an ultrasonic sensor that say that nothing came back: from where to where.
pub(crate) fn silent_echoes(l: &Line, rate: f64) -> impl Iterator<Item = (i64, i64)> {
    (l.edges
        .get((l.initial & 1) as usize..)
        .unwrap_or(&[])
        .as_chunks::<2>()
        .0
        .iter())
    .map(|p| (p[0], p[1]))
    .filter(move |p| echo_cm((p.1 - p.0) as f64 / rate).is_none())
}

/// A servo's pulse is odd where those either side of it are alike to this and it is not, by so much of them: a few
/// degrees of its turn.
const ALIKE_S: f64 = 20e-6;
const ODD_PULSE_S: f64 = 60e-6;

/// The pulses of a servo that stands still or turns slowly that are, one alone, of another length than those before and
/// after them: from where to where, and the length they should have.
pub(crate) fn odd_pulses(l: &Line, rate: f64) -> impl Iterator<Item = (i64, i64, i64)> {
    let high = l
        .edges
        .get((l.initial & 1) as usize..)
        .unwrap_or(&[])
        .as_chunks::<2>()
        .0;
    high.windows(3).filter_map(move |p| {
        let [before, this, after] = [0, 1, 2].map(|k: usize| p[k][1] - p[k][0]);
        let near = |a: i64, b: i64| (a - b).abs() as f64 / rate;
        (near(before, after) <= ALIKE_S && near(this, before).min(near(this, after)) >= ODD_PULSE_S).then_some((
            p[1][0],
            p[1][1],
            (before + after) / 2,
        ))
    })
}

/// The lowest and the highest frequency of a wave that changes (`tones`), in Hz.
pub fn lowest_highest(d: &Value) -> (f64, f64) {
    let f = |k: usize| d["freq_hz"][k].as_f64().unwrap_or(0.0);
    (f(0), f(1))
}

/// The notes of a tune, one after another; empty: none are told.
pub fn notes(d: &Value) -> String {
    let all = d["notes"].as_array().into_iter().flatten();
    all.filter_map(|n| n.as_str()).collect::<Vec<_>>().join(" ")
}

/// How loud a microphone's channels are, in dB: "-8.1", "-8.1, -20.4" of two.
pub fn loud(d: &Value) -> String {
    list(&d["level_db"], 1.0).join(", ")
}

/// The keys of a column (`keys`): the row of each, how often it was pressed and for how long.
pub fn pressed<'a>(d: &'a Value, to: &'a str) -> impl Iterator<Item = (&'a str, u64, String)> {
    d["keys"].as_array().into_iter().flatten().map(move |k| {
        let mut held = [0, 1].map(|i| time(k["held_s"][i].as_f64().unwrap_or(0.0))).to_vec();
        held.dedup();
        (
            k["row"].as_str().unwrap_or(""),
            k["presses"].as_u64().unwrap_or(0),
            held.join(to),
        )
    })
}

/// What a display shows, one text after another: "'12.34', '12.35'"; empty: not read.
pub fn shows(d: &Value) -> String {
    let all = d["shows"].as_array().into_iter().flatten();
    let all = all.filter_map(|x| Some(format!("'{}'", x.as_str()?)));
    all.collect::<Vec<_>>().join(", ")
}

/// The dead time of a bridge, the least and the most.
pub fn dead(d: &Value, to: &str) -> String {
    let mut t = [0, 1].map(|k| time(d["dead_s"][k].as_f64().unwrap_or(0.0))).to_vec();
    t.dedup();
    t.join(to)
}

/// The Hall sensors in the order they turn, and the electrical turns a second, the slowest and the fastest.
pub fn order(d: &Value) -> String {
    let all = d["order"].as_array().into_iter().flatten();
    all.filter_map(|x| x.as_str()).collect::<Vec<_>>().join(", ")
}

pub fn turns(d: &Value, to: &str) -> String {
    let (a, b) = lowest_highest(d);
    let mut t = vec![g(a, 4), g(b, 4)];
    t.dedup();
    t.join(to)
}

/// How long a contact bounces at most, and how long it was held.
pub fn bounce(d: &Value, to: &str) -> (String, String) {
    let mut held: Vec<String> = [0, 1].map(|k| time(d["held_s"][k].as_f64().unwrap_or(0.0))).to_vec();
    held.dedup();
    (time(d["bounce_s"].as_f64().unwrap_or(0.0)), held.join(to))
}

/// An encoder's steps: all, and those of the way of most and of the other.
pub fn steps(d: &Value) -> (u64, u64, u64) {
    let n = |k: usize| d["steps"][k].as_u64().unwrap_or(0);
    (n(0) + n(1), n(0).max(n(1)), n(0).min(n(1)))
}

/// The figures of a list, `by` times each, to three digits.
pub fn list(v: &Value, by: f64) -> Vec<String> {
    let v = v.as_array().map_or(&[][..], |v| v);
    v.iter().map(|x| g(x.as_f64().unwrap_or(0.0) * by, 3)).collect()
}

/// What a line does, in words.
fn what(d: &Value) -> String {
    let f = |k: &str| d[k].as_f64().unwrap_or(0.0);
    match (d["does"].as_str().unwrap_or(""), d["changes"].as_u64()) {
        ("still", _) if d["level"].is_u64() => ["stays low", "stays high"][(f("level") > 0.0) as usize].into(),
        ("still", _) => format!("stays at {} V", g(f("volts"), 4)),
        ("clock", _) if d["duty_range"].is_array() => format!(
            "a PWM of {}, high {} %",
            hz(f("freq_hz")),
            list(&d["duty_range"], 1e2).join(" to ")
        ),
        ("pulses", _) => {
            let (low, long) = long(d, " to ");
            format!(
                "{}pulses of {long}, at {}",
                if low { "low " } else { "" },
                hz(f("freq_hz"))
            )
        }
        ("bursts", _) => format!(
            "{} bursts of a wave of {}{}, each {} long",
            d["bursts"],
            hz(f("freq_hz")),
            if as_a_remote(d) {
                " (an infrared remote's carrier?)"
            } else {
                ""
            },
            long(d, " to ").1
        ),
        ("encoder", _) => {
            let (all, most, least) = steps(d);
            let ways = match least {
                0 => "all one way".into(),
                _ => format!("{most} one way, {least} the other"),
            };
            if d["bounce_s"].is_number() {
                let long = time(f("bounce_s"));
                return format!("a rotary encoder: {all} steps, {ways}, its contacts bouncing up to {long}");
            }
            format!(
                "two lines a quarter of a period apart, as a rotary encoder's or a stepper motor's: {all} steps, {ways}"
            )
        }
        ("asked", _) => {
            let who = match d["to"].as_str() {
                Some("dht") => "a DHT sensor is asked",
                _ => "1-Wire devices are asked who is there",
            };
            let low = long(d, " to ").1;
            format!("{who} {} times (low for {low}), and nothing answers", d["count"])
        }
        ("latch", _) => format!(
            "a {} pulse of {} {} each transfer on {}, as a shift register's latch or load: {} of them",
            if d["low"] == true { "low" } else { "high" },
            time(f("width_s")),
            d["when"].as_str().unwrap_or(""),
            d["with"].as_str().unwrap_or(""),
            d["pulses"]
        ),
        ("enable", _) => format!(
            "{} while {} is busy and only then, {} times: an enable (an RS-485 driver's, a select){}",
            if d["low"] == true { "low" } else { "high" },
            d["with"].as_str().unwrap_or(""),
            d["count"],
            (d["early"].as_u64()).map_or(String::new(), |n| format!(
                "; let go before the last character is out, {n} times"
            ))
        ),
        ("flow", _) => format!(
            "{} waits while it is {}, {} times: flow control (RTS / CTS) or a busy line",
            d["with"].as_str().unwrap_or(""),
            if d["low"] == true { "low" } else { "high" },
            d["count"]
        ),
        ("phases", _) => {
            let (all, most, least) = steps(d);
            let ways = match least {
                0 => "all one way".into(),
                _ => format!("{most} one way, {least} the other"),
            };
            let what = match d["mode"].as_str() {
                Some("wave") => {
                    "one after another, as a stepper motor's four phases (one at a time) or the digits of a display"
                }
                Some("half") => "a stepper motor's four phases, half steps",
                _ => "a stepper motor's four phases, full steps",
            };
            format!("{what}: {all} steps, {ways}, {} a second", g(f("freq_hz"), 4))
        }
        ("ultrasonic", _) if d["part"] == "trigger" => format!(
            "the trigger of an ultrasonic distance sensor, {} times (its echo: {})",
            d["count"],
            d["with"].as_str().unwrap_or("")
        ),
        ("ultrasonic", _) => {
            let none = match d["out_of_reach"].as_u64().unwrap_or(0) {
                0 => String::new(),
                n => format!(", {n} times nothing came back"),
            };
            let far = match d["last_cm"].is_number() {
                true => format!("{} cm, the last {} cm", distances(d, " to "), g(f("last_cm"), 3)),
                false => "no distance".into(),
            };
            format!("the echo of an ultrasonic distance sensor: {far}{none}")
        }
        ("contact", _) => {
            let (long, held) = bounce(d, " to ");
            let n = d["presses"].as_u64().unwrap_or(0);
            format!("a button's or a switch's contact, {n} times for {held}, bouncing up to {long}")
        }
        ("counter", _) => {
            let (from, to) = if d["down"] == true {
                (&d["top"], &json!(0))
            } else {
                (&json!(0), &d["top"])
            };
            format!(
                "bit {} of a number counted from {from} to {to} ({}), a step every {}",
                d["bit"],
                counted(d),
                time(1.0 / f("freq_hz").max(1e-9))
            )
        }
        ("keys", _) if d["part"] == "row" => {
            format!("the rows of a key matrix, read {} times a second", g(f("freq_hz"), 4))
        }
        ("keys", _) => {
            let each = |(row, n, held): (&str, u64, String)| {
                format!("the key at {row} {n} time{} for {held}", if n == 1 { "" } else { "s" })
            };
            let all: Vec<String> = pressed(d, " to ").map(each).collect();
            format!("a column of a key matrix: {}", all.join(", "))
        }
        ("digits", _) if d["part"] == "segment" && d["digits"].is_null() => {
            format!("the segments of a digit; it shows {}", shows(d))
        }
        ("digits", _) if d["part"] == "segment" => "the segments of a display".into(),
        ("digits", _) => {
            let shows = match shows(d) {
                s if s.is_empty() => s,
                s => format!("; it shows {s}"),
            };
            format!(
                "the digits of a display, lit in turn {} times a second{shows}",
                g(f("freq_hz"), 4)
            )
        }
        ("bridge", _) => {
            let both = match d["both_on"].as_u64().unwrap_or(0) {
                0 => String::new(),
                1 => ", both on 1 time".into(),
                n => format!(", both on {n} times"),
            };
            let phase = (d["phase"].as_u64()).map_or(String::new(), |k| format!(" (phase {k} of three)"));
            format!(
                "the two halves of a bridge{phase}, {}, both off for {} between{}{both}",
                hz(f("freq_hz")),
                dead(d, " to "),
                if d["on"] == 1 {
                    ""
                } else {
                    " if on is low (if it is high, both on for that long)"
                }
            )
        }
        ("halls", _) => {
            let (all, most, least) = steps(d);
            let ways = match least {
                0 => "all one way".into(),
                _ => format!("{most} one way, {least} the other"),
            };
            format!(
                "the Hall sensors of a brushless motor ({} in turn): {all} steps, {ways}, {} electrical turns a second",
                order(d),
                turns(d, " to ")
            )
        }
        ("steps", _) if d["part"] == "dir" => format!(
            "which way a stepper motor's driver is told to step (its steps: {})",
            d["with"].as_str().unwrap_or("")
        ),
        ("steps", _) => format!(
            "a stepper motor's steps: {} with {} high, {} with it low, {} at the fastest",
            d["steps"][0],
            d["with"].as_str().unwrap_or(""),
            d["steps"][1],
            hz(f("most_hz"))
        ),
        ("tones", _) => {
            let (a, b) = lowest_highest(d);
            let notes = match notes(d) {
                n if n.is_empty() => n,
                n => format!(", the notes {n}"),
            };
            format!("a square wave whose frequency changes, {} to {}{notes}", hz(a), hz(b))
        }
        ("pdm", _) => {
            let (two, at) = (d["channels"] == 2, hz(f("freq_hz")));
            let of = if two { "two microphones" } else { "a microphone" };
            match d["part"].as_str() {
                Some("clock") => format!(
                    "the clock of {of} (PDM), {at} (their bits: {})",
                    d["with"].as_str().unwrap_or("")
                )
                .replace("their", if two { "their" } else { "its" }),
                _ => format!("the bits of {of} (PDM), {at}; the sound at {} dB", loud(d)),
            }
        }
        ("i2s_clocks", _) => format!(
            "an I2S's clocks, {} with {} bits a slot, and no data: its data line silent, or not captured",
            hz(f("freq_hz")),
            d["slot_bits"]
        ),
        ("servo", _) => {
            let mut ms = list(&d["high_s"], 1e3);
            ms.dedup();
            format!("a servo's pulses of {} ms, at {}", ms.join(" to "), hz(f("freq_hz")))
        }
        ("ppm", _) => {
            let ms = list(&d["channels_s"], 1e3);
            let (n, at) = (ms.len(), hz(f("freq_hz")));
            format!("a radio receiver's {n} channels (PPM), at {at}: {} ms", ms.join(", "))
        }
        ("radio_clock", _) => {
            let (of, seconds) = (stations(d, " or "), d["seconds"].as_u64().unwrap_or(0));
            let time = match (d["time"].as_str(), seconds) {
                (Some(t), _) => format!(": {t} {}, at {} s", d["zone"].as_str().unwrap_or(""), g(f("time_s"), 6)),
                (_, ..RADIO_S) => format!(", {seconds} s of it: record two minutes to read the time"),
                _ => format!(", {seconds} s of it: no minute whole enough to read the time"),
            };
            format!("a radio clock's signal ({of}){time}")
        }
        ("same", _) => {
            let when = late(d).map(|(t, after)| format!(", {t} {} it", if after { "after" } else { "before" }));
            let with = d["with"].as_str().unwrap_or("");
            format!("the same as {with}{}", when.unwrap_or_default())
        }
        ("dimmer", _) if d["part"] == "zero" => format!(
            "the zero crossings of the mains, {} Hz, a dimmer's gate {} fired after each",
            d["mains_hz"],
            d["with"].as_str().unwrap_or("")
        ),
        ("dimmer", _) => format!(
            "a dimmer's gate, fired {} after each zero crossing on {}: {} % of the power",
            spread(&d["delay_s"], " to "),
            d["with"].as_str().unwrap_or(""),
            list(&d["power"], 1e2).join(" to ")
        ),
        ("clock", _) if d["rpm"].is_number() => format!(
            "a steady square wave of {}, high {} %: {} rpm of a fan of two pulses a turn",
            hz(f("freq_hz")),
            g(f("duty") * 1e2, 3),
            g(f("rpm"), 4)
        ),
        ("clock", _) if d["pulses"].is_number() => format!(
            "{} pulses in a row at {}, high {} %",
            d["pulses"],
            hz(f("freq_hz")),
            g(f("duty") * 1e2, 3)
        ),
        ("clock", _) => format!(
            "a steady square wave of {}, high {} %",
            hz(f("freq_hz")),
            g(f("duty") * 1e2, 3)
        ),
        ("fast", Some(n)) => format!("{n} changes, most within 3 samples of the last: capture faster"),
        ("voltage", _) if too_small(d) => format!(
            "{} to {} V, too small to be taken for a digital signal (a x10 probe the scope was not told of?): \
             --threshold {}={} reads it as one",
            g(f("low"), 4),
            g(f("high"), 4),
            d["line"].as_str().unwrap_or(""),
            g((f("low") + f("high")) / 2.0, 2)
        ),
        ("voltage", _) => format!(
            "{} to {} {}, not a digital signal",
            g(f("low"), 4),
            g(f("high"), 4),
            d["unit"].as_str().unwrap_or("")
        ),
        (_, Some(n)) if d["as_uart"].is_object() => format!(
            "{n} changes; read as a UART at {} baud: {}",
            d["as_uart"]["baud"],
            characters(&d["as_uart"])
        ),
        (_, Some(_)) if d["pulses"].is_u64() => {
            let (low, long) = long(d, " to ");
            format!(
                "{} {}pulses of {long}, {} apart",
                d["pulses"],
                if low { "low " } else { "" },
                apart(d, " to ")
            )
        }
        (_, Some(1)) => "1 change".into(),
        (_, Some(n)) if !levels(d, " to ").is_empty() => {
            let of = levels(d, " to ").into_iter().map(|(k, t)| format!("{k} for {t}"));
            format!("{n} changes, {}", of.collect::<Vec<_>>().join(", "))
        }
        (_, n) => format!("{} changes", n.unwrap_or(0)),
    }
}

/// The lines of a counter, the lowest bit first.
pub fn counted(d: &Value) -> String {
    let all = d["of"].as_array().into_iter().flatten();
    all.filter_map(|x| x.as_str()).collect::<Vec<_>>().join(", ")
}

/// So many seconds of a radio clock have a whole minute among them.
pub const RADIO_S: u64 = 120;

/// The stations a radio clock's line may be of.
pub fn stations(d: &Value, or: &str) -> String {
    let all = d["stations"].as_array().into_iter().flatten();
    all.filter_map(|s| s.as_str()).collect::<Vec<_>>().join(or)
}

/// In words for the command lines (Python's `summary.other_lines_text`): what the lines in no bus do, those that do the
/// same together; where no bus was found (`buses` false) that first, and why where it is plain. `to_s`: they were
/// looked at in so many seconds of a long recording alone.
pub fn text(does: &[Value], buses: bool, to_s: Option<f64>) -> Vec<String> {
    let still = !does.is_empty() && does.iter().all(|d| d["does"] == "still");
    let head = match (buses, still) {
        (true, _) if does.is_empty() => return vec![],
        (true, _) => "in no bus:",
        (_, true) => "no bus found: no line moves",
        _ => "no bus found",
    };
    let head = match to_s {
        Some(s) => {
            let end = if buses { ":" } else { "" };
            format!("{} (in the first {}){end}", head.trim_end_matches(':'), time(s))
        }
        None => head.to_string(),
    };
    let mut out = vec![head];
    let told = alike(does, what);
    let (said, rest) = told.split_at(told.len().min(MOST_SAID));
    out.extend(
        said.iter()
            .map(|(names, d)| format!("  {}: {}", names.join(", "), what(d))),
    );
    if !rest.is_empty() {
        let n: usize = rest.iter().map(|r| r.0.len()).sum();
        out.push(format!("  ... {n} more lines"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(name: &str, initial: u8, edges: Vec<i64>) -> Line {
        Line {
            name: name.into(),
            initial,
            edges,
            step: 1,
            phase: 0,
            reduction: None,
            acquisition: Default::default(),
        }
    }

    #[test]
    fn pulses_and_an_encoder() {
        let ups = |n: i64, f: &dyn Fn(i64) -> [i64; 2]| -> Vec<i64> { (0..n).flat_map(f).collect() };
        let trig = ups(6, &|k| [1000 + 10_000 * k, 1010 + 10_000 * k]);
        // (40 steps one way, then 20 back; a half bridge's two halves, changing together)
        let (mut a, mut b, mut x) = (vec![], vec![], 0);
        for k in 0..60 {
            let way = if k < 40 { 1 } else { -1 };
            let of_a = (if way > 0 { x } else { x + 1 }) % 2 == 0;
            if of_a { &mut a } else { &mut b }.push(1000 * (k + 1));
            x += way;
        }
        let lines = [
            line("TRIG", 0, trig.clone()),
            line("ECHO", 0, ups(6, &|k| [1460 + 10_000 * k, 1960 + 10_100 * k])),
            line("CS", 1, trig),
            line("A", 0, a),
            line("B", 0, b),
            line("H", 0, ups(20, &|k| [1000 * k + 100, 1000 * k + 600])),
            line("L", 1, ups(20, &|k| [1000 * k + 105, 1000 * k + 595])),
        ];
        assert_eq!(
            text(&of(&lines, &[], None, &[], 1e6), false, None)[1..],
            [
                "  TRIG: the trigger of an ultrasonic distance sensor, 6 times (its echo: ECHO)",
                "  ECHO: the echo of an ultrasonic distance sensor: 8.6 to 17.2 cm, the last 17.2 cm",
                "  CS: low pulses of 10 us, at 100 Hz",
                "  A, B: two lines a quarter of a period apart, as a rotary encoder's or a stepper motor's: 60 steps, 40 one way, 20 the other",
                "  H, L: the two halves of a bridge, 1 kHz, both off for 5 us between if on is low (if it is high, both on for that long)",
            ]
        );
    }

    /// One signal and what a slower rate makes of it (each change at the next of its samples) are no encoder's lines.
    #[test]
    fn a_signal_and_its_slower_sampling_are_no_encoder() {
        let fast: Vec<i64> = (0..32).map(|k| 105 + 25 * k).collect();
        let slow: Vec<i64> = fast.iter().map(|x| (x + 19) / 20 * 20).collect();
        // (a slow one whose samples the signal's changes are all as far from; the other caught one of its spikes)
        let even: Vec<i64> = (1..13).map(|k| 1000 * k).collect();
        let mut spike: Vec<i64> = even.iter().map(|x| x - 180).chain([3400, 3420]).collect();
        spike.sort_unstable();
        let both = of(&[line("A", 0, even), line("B", 0, spike)], &[], None, &[], 200e6);
        assert!(both.iter().all(|d| d["does"] != "encoder"), "{both:?}");
        let late: Vec<i64> = fast.iter().map(|x| x + 12).collect();
        let does = |b: &Vec<i64>| {
            of(
                &[line("A", 0, fast.clone()), line("B", 0, b.clone())],
                &[],
                None,
                &[],
                200e6,
            )
        };
        assert!(does(&slow).iter().all(|d| d["does"] != "encoder"), "{:?}", does(&slow));
        assert!(does(&late).iter().all(|d| d["does"] == "encoder"), "{:?}", does(&late));
    }

    #[test]
    fn a_contact_that_bounces_is_no_line_of_data() {
        // (pressed twice; each change of the contact, and how long after the first it bounces)
        let press = |at: i64, bounces: &[i64]| -> Vec<i64> { bounces.iter().map(|b| at + b).collect() };
        let e = [
            press(100_000, &[0, 40, 90, 300, 320]),
            press(400_000, &[0]),
            press(900_000, &[0, 1200, 1900]),
            press(1_000_000, &[0, 15, 60]),
        ]
        .concat();
        let of_one = |e: Vec<i64>| text(&of(&[line("KEY", 1, e)], &[], None, &[], 1e6), false, None)[1].clone();
        assert_eq!(
            of_one(e.clone()),
            "  KEY: a button's or a switch's contact, 2 times for 100 ms to 300 ms, bouncing up to 1.9 ms"
        );
        // one that comes back to its level each time is told something, not pressed
        let data = [&e[..5], &[100_400], &e[5..6], &[400_050], &e[6..9], &[902_000]].concat();
        assert_eq!(
            of_one(data),
            "  KEY: 12 changes, high for 20 us to 500 ms, low for 40 us to 1.2 ms"
        );
        // a sensor out of whose reach all is
        let t: Vec<i64> = (0..5).flat_map(|k| [1000 + 60_000 * k, 1010 + 60_000 * k]).collect();
        let far: Vec<i64> = (0..5).flat_map(|k| [1470 + 60_000 * k, 39_470 + 60_000 * k]).collect();
        let lines = [line("T", 0, t), line("E", 0, far)];
        assert_eq!(
            text(&of(&lines, &[], None, &[], 1e6), false, None)[2],
            "  E: the echo of an ultrasonic distance sensor: no distance, 5 times nothing came back"
        );
    }

    #[test]
    fn a_wave_whose_frequency_changes() {
        let square = |steps: &[(f64, usize)]| {
            let (mut e, mut at) = (vec![], 5000.0f64);
            for (hz, _) in steps.iter().flat_map(|s| std::iter::repeat_n(s, s.1)) {
                e.extend([at.round() as i64, (at + 5e5 / hz).round() as i64]);
                at += 1e6 / hz;
            }
            e
        };
        let fan: Vec<(f64, usize)> = (0..60).map(|k| (30.0 + k as f64, 1)).collect();
        let lines = [
            line("BUZ", 0, square(&[(262.0, 52), (294.0, 59), (330.0, 66), (262.0, 52)])),
            line("TACH", 0, square(&fan)),
            line("W", 0, square(&[(262.0, 200)])),
        ];
        assert_eq!(
            text(&of(&lines, &[], None, &[], 1e6), false, None)[1..],
            [
                "  BUZ: a square wave whose frequency changes, 262 Hz to 330 Hz, the notes C4 D4 E4 C4",
                "  TACH: a square wave whose frequency changes, 30.49 Hz to 87.99 Hz",
                "  W: a steady square wave of 262 Hz, high 50 %",
            ]
        );
    }

    #[test]
    fn a_key_matrix() {
        // (four rows told low 100 us each, 5 ms apart; the key at R2 and C1 held from the 60th round to the 119th)
        let at = |k: i64, row: i64| 1000 + 5_440 * k + 110 * row;
        let row = |r: i64| (0..200).flat_map(|k| [at(k, r), at(k, r) + 100]).collect();
        let column = (60..120).flat_map(|k| [at(k, 2) + 1, at(k, 2) + 101]).collect();
        let lines = [
            line("R0", 1, row(0)),
            line("R1", 1, row(1)),
            line("R2", 1, row(2)),
            line("R3", 1, row(3)),
            line("C0", 1, vec![]),
            line("C1", 1, column),
        ];
        assert_eq!(
            text(&of(&lines, &[], None, &[], 1e6), false, None)[1..],
            [
                "  R0, R1, R2, R3: the rows of a key matrix, read 183.8 times a second",
                "  C0: stays high",
                "  C1: a column of a key matrix: the key at R2 1 time for 326 ms",
            ]
        );
        // (no key: pulses, one line after another)
        assert!(of(&lines[..5], &[], None, &[], 1e6).iter().all(|d| d["does"] != "keys"));
    }

    #[test]
    fn a_display_whose_digits_are_lit_in_turn() {
        let seg = [0x3Fu8, 0x06, 0x5B, 0x4F, 0x66, 0x6D];
        let mut now = [0u8; 12];
        let mut e: Vec<Vec<i64>> = vec![vec![]; 12];
        let mut put = |t: i64, l: usize, x: u8| {
            if now[l] != x {
                e[l].push(t);
                now[l] = x;
            }
        };
        // (a digit is lit low)
        (0..4).for_each(|k| put(100, k, 1));
        for s in 0..60 {
            for (k, x) in [1, 2, 3, if s < 30 { 4 } else { 5 }].into_iter().enumerate() {
                let t = 1000 + 2050 * (4 * s + k as i64);
                (0..7).for_each(|i| put(t, 4 + i, seg[x] >> i & 1));
                put(t, 11, (k == 1) as u8);
                put(t + 2, k, 0);
                put(t + 2000, k, 1);
            }
        }
        let named = ["DIG1", "DIG2", "DIG3", "DIG4", "A", "B", "C", "D", "E", "F", "G", "DP"];
        let lines: Vec<Line> = named.iter().zip(&e).map(|(n, e)| line(n, 0, e.clone())).collect();
        assert_eq!(
            text(&of(&lines, &[], None, &[], 1e6), false, None)[1..],
            [
                "  DIG1, DIG2, DIG3, DIG4: the digits of a display, lit in turn 122 times a second; it shows '12.34', '12.35'",
                "  A, B, C, D, E, F, G, DP: the segments of a display",
            ]
        );
        let lines: Vec<Line> = e
            .iter()
            .enumerate()
            .map(|(k, e)| line(&format!("D{k}"), 0, e.clone()))
            .collect();
        assert_eq!(of(&lines, &[], None, &[], 1e6)[0]["shows"], json!(["12.34", "12.35"]));
    }

    #[test]
    fn a_digit_alone_is_read_from_its_segments_names() {
        // (0, 1, 2, 6, b; and 0, 1, 0, 1: too few to be sure)
        for (figures, off, shows) in [
            (
                &[0x3Fu8, 0x06, 0x5B, 0x7D, 0x7C][..],
                0,
                json!(["0", "1", "2", "6", "b"]),
            ),
            (&[0x3F, 0x06, 0x5B, 0x7D, 0x7C], 1, json!(["0", "1", "2", "6", "b"])),
            (&[0x3F, 0x06, 0x3F, 0x06], 0, json!(null)),
        ] {
            let mut e: Vec<Vec<i64>> = vec![vec![]; 7];
            let mut now = 0;
            for (k, x) in figures.iter().enumerate() {
                (0..7)
                    .filter(|i| (x ^ now) >> i & 1 == 1)
                    .for_each(|i| e[i].push(100_000 * (k as i64 + 1) + 3 * i as i64));
                now = *x;
            }
            let lines: Vec<Line> = ["a", "b", "c", "d", "e", "f", "g"]
                .iter()
                .zip(e)
                .map(|(n, e)| line(n, off, e))
                .collect();
            let does = of(&lines, &[], None, &[], 1e6);
            assert!(does.iter().all(|d| d["shows"] == shows), "{does:?}");
        }
    }

    #[test]
    fn motors_by_their_lines() {
        let high: Vec<i64> = (0..60).flat_map(|k| [50 * k + 101, 50 * k + 110 + k / 3]).collect();
        let mut low: Vec<i64> = (0..60).flat_map(|k| [50 * k + 100, 50 * k + 112 + k / 3]).collect();
        let told = |low: &[i64]| {
            of(
                &[line("HO", 0, high.clone()), line("LO", 1, low.to_vec())],
                &[],
                None,
                &[],
                1e6,
            )
        };
        let d = &told(&low)[0];
        assert_eq!(
            (&d["does"], &d["on"], &d["both_on"]),
            (&json!("bridge"), &json!(1), &json!(0))
        );
        assert_eq!((&d["with"], &d["dead_s"]), (&json!("LO"), &json!([1e-6, 2e-6])));
        // (once the one comes on before the other is off)
        low[1] = high[1] - 3;
        let d = told(&low);
        assert_eq!(d[0]["both_on"], 1);
        let mut found = vec![];
        let lines = [line("HO", 0, high.clone()), line("LO", 1, low.clone())];
        crate::findings::of_other_lines(&d, &lines, 1e6, &mut found);
        assert_eq!(found.len(), 1);
        assert_eq!((&found[0]["kind"], &found[0]["s"]), (&json!("both_on"), &json!(low[1])));
        assert_eq!(found[0]["lines"], json!(["HO", "LO"]));
        let turn = [0b101u8, 0b100, 0b110, 0b010, 0b011, 0b001];
        let hall = |i: usize| {
            let e = (1..61usize).filter(|k| (turn[k % 6] ^ turn[(k + 5) % 6]) >> i & 1 == 1);
            line(&format!("H{i}"), turn[0] >> i & 1, e.map(|k| 1000 * k as i64).collect())
        };
        let step = (0..30).flat_map(|k| [1000 * k + 500, 1000 * k + 505]).collect();
        let said = |l: &[Line]| text(&of(l, &[], None, &[], 1e6), false, None)[1..].to_vec();
        assert_eq!(
            said(&[hall(0), hall(1), hall(2)]),
            [
                "  H0, H1, H2: the Hall sensors of a brushless motor (H0, H2, H1 in turn): 60 steps, all one way, 166.7 electrical turns a second"
            ]
        );
        assert_eq!(
            said(&[line("X_STEP", 0, step), line("X_DIR", 0, vec![10_000])]),
            [
                "  X_STEP: a stepper motor's steps: 20 with X_DIR high, 10 with it low, 1 kHz at the fastest",
                "  X_DIR: which way a stepper motor's driver is told to step (its steps: X_STEP)",
            ]
        );
        // (DIR changing 200 ns, 3 us and 10 us before a step, of one that steps as STEP rises and of one as it falls)
        for rest in [0, 1] {
            let step = line(
                "STEP",
                rest,
                (0..30).flat_map(|k| [100_000 * k + 1000, 100_000 * k + 1500]).collect(),
            );
            let way = line("DIR", 0, vec![500_980, 1_000_700, 1_500_000]);
            let mut found = vec![];
            let lines = [step, way];
            crate::findings::of_other_lines(&of(&lines, &[], None, &[], 1e8), &lines, 1e8, &mut found);
            let told: Vec<_> = (found.iter())
                .map(|f| {
                    (
                        f["kind"].as_str().unwrap(),
                        f["level"].as_str().unwrap(),
                        f["setup_s"].as_f64().unwrap(),
                    )
                })
                .collect();
            assert_eq!(told, [("dir_late", "warn", 2e-7), ("dir_late", "note", 3e-6)]);
            assert_eq!((&found[0]["s"], &found[0]["e"]), (&json!(500_980), &json!(501_000)));
        }
    }

    #[test]
    fn a_rotary_encoder_that_bounces() {
        let mut e = [vec![], vec![]];
        // (40 steps one way, then 20 back; it rests at each click, every fourth step)
        let order = [0, 1].repeat(20).into_iter().chain([1, 0].repeat(10));
        for (k, l) in order.enumerate() {
            let (at, bounces) = (k as i64, [0, 60, 150, 200, 260]);
            let n = if k % 3 == 0 { 1 } else { 5 };
            let at = 5000 * (at + 1) + 50_000 * (at / 4);
            e[l].extend(bounces[..n].iter().map(|b| at + b));
        }
        let [a, b] = e;
        let lines = [line("CLK", 1, a), line("DT", 1, b)];
        assert_eq!(
            text(&of(&lines, &[], None, &[], 1e6), false, None)[1..],
            ["  CLK, DT: a rotary encoder: 60 steps, 40 one way, 20 the other, its contacts bouncing up to 260 us"]
        );
        let mut found = vec![];
        crate::findings::of_other_lines(&of(&lines, &[], None, &[], 1e6), &lines, 1e6, &mut found);
        assert_eq!(
            (found.len(), &found[0]["kind"], &found[0]["changes"]),
            (40, &json!("contact_bounce"), &json!(5))
        );
        assert_eq!(found[0]["e"].as_i64().unwrap() - found[0]["s"].as_i64().unwrap(), 260);
    }

    #[test]
    fn a_servo_s_pulse_too_long() {
        let servo = |high: &[i64]| {
            let e = high.iter().enumerate();
            let l = [line(
                "SERVO",
                0,
                e.flat_map(|(k, h)| [20_000 * k as i64 + 2000, 20_000 * k as i64 + 2000 + h])
                    .collect(),
            )];
            let mut found = vec![];
            crate::findings::of_other_lines(&of(&l, &[], None, &[], 1e6), &l, 1e6, &mut found);
            found
        };
        let found = servo(&[1500, 1500, 1501, 1500, 2210, 1500, 1500, 1500]);
        assert_eq!(found.len(), 1);
        let f = &found[0];
        assert_eq!(
            (&f["kind"], &f["s"], &f["e"]),
            (&json!("odd_pulse"), &json!(82_000), &json!(84_210))
        );
        assert_eq!(f["usual_s"].as_f64(), Some(1.5e-3));
        // one that is told to turn: by steps, all at once, there and back
        assert!(servo(&[1200, 1300, 1400, 1500, 1600, 1700, 1600, 1500]).len() <= 1);
        assert!(servo(&[1200, 1200, 1200, 1200, 1700, 1700, 1700, 1700]).is_empty());
        assert!(servo(&[1500, 1510, 1500, 1490, 1500, 1512, 1500, 1500]).is_empty());
    }

    #[test]
    fn a_sensor_that_does_not_answer() {
        let lows = |s: i64, n: i64| {
            (0..n)
                .flat_map(|k| [1_000_000 * k + 5000, 1_000_000 * k + 5000 + s])
                .collect()
        };
        let lines = [
            line("DHT", 1, lows(20_000, 4)),
            line("DQ", 1, lows(480, 8)),
            line("X", 1, lows(100_000, 4)),
        ];
        assert_eq!(
            text(&of(&lines, &[], None, &[], 1e6), false, None)[1..],
            [
                "  DHT: a DHT sensor is asked 4 times (low for 20 ms), and nothing answers",
                "  DQ: 1-Wire devices are asked who is there 8 times (low for 480 us), and nothing answers",
                "  X: low pulses of 100 ms, at 1 Hz",
            ]
        );
        let mut found = vec![];
        crate::findings::of_other_lines(&of(&lines, &[], None, &[], 1e6), &lines, 1e6, &mut found);
        let kinds = |k: &str| found.iter().filter(|f| f["kind"] == k).count();
        assert_eq!((kinds("no_answer"), kinds("no_device"), found.len()), (4, 8, 12));
    }

    #[test]
    fn the_four_phases_of_a_stepper_motor() {
        // (its lines wired in another order; each change of a step a little after the last)
        let told = |seq: &[u8], back: usize| {
            let mut e = [const { vec![] }; 4];
            let mut now = seq[0];
            for k in 1..60 {
                let way = if k < 60 - back { k } else { 2 * (59 - back) - k };
                let next = seq[way % seq.len()];
                for (b, e) in e.iter_mut().enumerate() {
                    if (now ^ next) >> b & 1 != 0 {
                        e.push(2000 * k as i64 + 3 * b as i64);
                    }
                }
                now = next;
            }
            let [a, b, c, d] = e;
            let up = |k: u8| seq[0] >> k & 1;
            let lines = [
                line("IN1", up(0), a),
                line("IN3", up(2), c),
                line("IN2", up(1), b),
                line("IN4", up(3), d),
            ];
            let d = of(&lines, &[], None, &[], 1e6);
            let ring = json!(["IN1", "IN2", "IN3", "IN4"]);
            assert!(d[0]["does"] != "phases" || d[0]["phases"] == ring, "{}", d[0]);
            text(&d, false, None)[1].clone()
        };
        assert_eq!(
            told(&[1, 3, 2, 6, 4, 12, 8, 9], 0),
            "  IN1, IN3, IN2, IN4: a stepper motor's four phases, half steps: 59 steps, all one way, 500.8 a second"
        );
        assert_eq!(
            told(&[3, 6, 12, 9], 20),
            "  IN1, IN3, IN2, IN4: a stepper motor's four phases, full steps: 59 steps, 39 one way, 20 the other, 499.3 a second"
        );
        assert!(told(&[1, 2, 4, 8], 0).contains("or the digits of a display: 59 steps"));
        // a counter's bits are none
        assert!(!told(&[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15], 0).contains("phases"));
    }

    #[test]
    fn a_few_steps_late_are_steps_still() {
        let step = |k: i64| [0, 10 + 4 * (k == 77) as i64].map(|w| 1000 + 300 * k + k * k % 97 + w);
        let mut e: Vec<i64> = (0..200).flat_map(step).collect();
        let of_one = |e: &[i64]| of(&[line("STEP", 0, e.to_vec())], &[], None, &[], 1e6).remove(0);
        let d = of_one(&e);
        assert_eq!((&d["pulses"], &d["high_s"]), (&json!(200), &json!([1e-5, 1.4e-5])));
        e[161] += 40;
        assert!(of_one(&e)["pulses"].is_null());
    }

    #[test]
    fn a_line_of_a_bus_at_a_second_place() {
        let tck: Vec<i64> = (0..40).map(|k| 100 + 10 * k + k % 3).collect();
        let lines = [
            line("TCK", 0, tck.clone()),
            line("RTCK", 0, tck.iter().map(|t| t + 2).collect()),
            line("OUT", 0, tck.iter().map(|t| t - 1).collect()),
            line("SAME", 0, tck),
        ];
        assert_eq!(
            text(&of(&lines, &[], None, &["TCK"], 24e6), true, None)[1..],
            [
                "  RTCK: the same as TCK, 83.3 ns after it",
                "  OUT: the same as TCK, 41.7 ns before it",
                "  SAME: the same as TCK",
            ]
        );
    }

    #[test]
    fn an_i2s_with_no_data() {
        let square = |half: i64, n: i64, at: i64| (0..n).map(|k| at + k * half).collect::<Vec<_>>();
        // (48 kHz of 32 bits a slot at 24.576 MHz: 8 ticks a bit, WS on its falls; another clock beside it, of no part)
        let lines = [
            line("BCLK", 0, square(4, 5120, 100)),
            line("WS", 0, square(256, 78, 104 + 256)),
            line("SD", 0, vec![]),
            line("PWM", 0, square(1000, 20, 50)),
        ];
        assert_eq!(
            text(&of(&lines, &[], None, &[], 24.576e6), false, None)[1..],
            [
                "  BCLK, WS: an I2S's clocks, 48 kHz with 32 bits a slot, and no data: its data line silent, or not captured",
                "  SD: stays low",
                "  PWM: a steady square wave of 12.29 kHz, high 50 %",
            ]
        );
        // (WS off the bit clock's edges, and beside a line that moves: no more is said than each does)
        let off = [
            line("A", 0, square(4, 5120, 100)),
            line("B", 0, square(256, 78, 102 + 256)),
        ];
        assert!(of(&off, &[], None, &[], 24.576e6).iter().all(|d| d["does"] == "clock"));
        let beside = [&lines[..2], &[line("X", 0, vec![5, 90, 900])]].concat();
        assert!(
            of(&beside, &[], None, &[], 24.576e6)
                .iter()
                .all(|d| d["does"] != "i2s_clocks")
        );
    }

    #[test]
    fn a_wave_in_bursts() {
        // (Sony's marks of 2.4, 1.2 and 0.6 ms, of a format that is not read)
        let (mut e, mut t) = (vec![], 1000);
        for us in [2400, 1200, 600, 600, 1200, 600, 1200] {
            e.extend((0..(us + 13) / 26).flat_map(|k| [t + 26 * k, t + 26 * k + 9]));
            t += us + 600;
        }
        for idle in [0, 1] {
            assert_eq!(
                text(&of(&[line("IR", idle, e.clone())], &[], None, &[], 1e6), false, None)[1],
                "  IR: 7 bursts of a wave of 38.46 kHz (an infrared remote's carrier?), each 598 us to 2.39 ms long"
            );
        }
    }

    #[test]
    fn a_character_now_and_then() {
        let sent = |data: &[u8], baud: f64| -> Vec<i64> {
            let (mut e, bit) = (vec![], 1e6 / baud);
            for (n, &x) in data.iter().enumerate() {
                let (word, mut level) = ((u32::from(x) | 0x100) << 1, 1);
                for k in 0..10 {
                    if word >> k & 1 != level {
                        e.push((1000.0 + 20_000.0 * n as f64 + k as f64 * bit).round() as i64);
                        level ^= 1;
                    }
                }
            }
            e
        };
        let lines = [
            line("A", 1, sent(b"AAAA", 9600.0)),
            line("B", 1, sent(b".", 116300.0)),
            line("C", 1, sent(b"OK\n", 1200.0)),
            line("D", 1, sent(&[255; 3], 9600.0)),
            line("E", 1, vec![100, 230, 700, 790, 1500, 1610]),
        ];
        assert_eq!(
            text(&of(&lines, &[], None, &[], 1e6), false, None)[1..],
            [
                "  A: 24 changes; read as a UART at 9600 baud: 'A' x4",
                "  B: 6 changes; read as a UART at 115200 baud: '.'",
                "  C: 20 changes; read as a UART at 1200 baud: 'O' 'K' 0x0a",
                "  D: 6 changes, high for 19.9 ms, low for 104 us",
                "  E: 6 changes, high for 470 us to 710 us, low for 90 us to 130 us"
            ]
        );
    }

    #[test]
    fn each_line_by_what_it_does() {
        let every = |p: &[i64], n: usize| -> Vec<i64> {
            (0..n)
                .scan(100, |t, k| {
                    *t += p[k % p.len()];
                    Some(*t)
                })
                .collect()
        };
        let lines = [
            line("SDA", 0, vec![]),
            line("SCL", 1, vec![]),
            line("PWM", 0, every(&[25, 75], 40)),
            line("HI", 1, every(&[75, 25], 41)),
            line("CLK", 0, every(&[1, 2, 1, 1], 400)),
            line("RST", 0, vec![500]),
            line("X", 0, vec![500, 900, 1500, 1800]),
        ];
        let got = text(&of(&lines, &[], None, &[], 1e6), false, None);
        assert_eq!(
            got,
            [
                "no bus found",
                "  SDA: stays low",
                "  SCL: stays high",
                "  PWM, HI: a steady square wave of 10 kHz, high 75 %",
                "  CLK: 400 changes, most within 3 samples of the last: capture faster",
                "  RST: 1 change",
                "  X: 4 changes, high for 300 us to 400 us, low for 600 us",
            ]
        );
        assert_eq!(
            text(&of(&lines[..2], &[], None, &[], 1e6), false, None)[0],
            "no bus found: no line moves"
        );
        // beside a bus: the lines it has not, those that do the same together
        let bus = [json!({"protocol": "uart", "roles": {"data": "CLK"}})];
        let got = text(&of(&lines[1..6], &[], None, &used(&bus), 1e6), true, None);
        assert_eq!(
            got,
            [
                "in no bus:",
                "  SCL: stays high",
                "  PWM, HI: a steady square wave of 10 kHz, high 75 %",
                "  RST: 1 change"
            ]
        );
        assert!(text(&[], true, None).is_empty());
        // a servo's, a motor's, a radio receiver's (its pulses low as well)
        let ups = |n: i64, per: i64, high: &dyn Fn(i64) -> i64| -> Vec<i64> {
            (0..n).flat_map(|k| [per * k + 100, per * k + 100 + high(k)]).collect()
        };
        let mut rx = vec![];
        for k in 0..5 {
            let mut t = 5000 + 22_000 * k;
            for c in [1500, 1200, 1000, 1500, 1800, 2000, 0] {
                rx.extend([t, t + 300]);
                t += c;
            }
        }
        let got = [
            line("S1", 0, ups(20, 20_000, &|k| 1200 + 30 * k)),
            line("S2", 0, ups(20, 20_000, &|_| 1500)),
            line("P", 0, ups(40, 1000, &|k| 100 + 20 * k)),
            line("RX", 0, rx.clone()),
            line("RXN", 1, rx),
        ];
        assert_eq!(
            text(&of(&got, &[], None, &[], 1e6), true, None)[1..],
            [
                "  S1: a servo's pulses of 1.2 to 1.77 ms, at 50 Hz",
                "  S2: a servo's pulses of 1.5 ms, at 50 Hz",
                "  P: a PWM of 1 kHz, high 10 to 88 %",
                "  RX, RXN: a radio receiver's 6 channels (PPM), at 45.45 Hz: 1.5, 1.2, 1, 1.5, 1.8, 2 ms",
            ]
        );
        assert_eq!(
            voltage("A", "V", 3.28, 3.31),
            json!({"line": "A", "does": "still", "volts": 3.3})
        );
        // a supply that ripples is still; a signal of 80 mV from zero is not
        assert_eq!(
            voltage("A", "V", 0.0, 0.08),
            json!({"line": "A", "does": "voltage", "low": 0.0, "high": 0.08, "unit": "V"})
        );
        // a current as small as it is
        assert_eq!(
            voltage("I", "A", 2.3456e-6, 0.0049),
            json!({"line": "I", "does": "voltage", "low": 2.346e-6, "high": 0.0049, "unit": "A"})
        );
    }
}
