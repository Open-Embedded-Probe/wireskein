//! What each line in no bus does (docs/analysis-format.md §4.3; Python's `_engine/other_lines.py`): a wire that never
//! moves beside a bus, a clock, an interrupt; and where no bus is read at all, why (nothing moves, a line changes faster
//! than it was sampled).

use crate::analog::LEAST_SWING_V;
use serde_json::{Value, json};
use wireskein_io::pyfmt::g;
use wireskein_io::{Analog, Line};

/// The changes of a line looked at, from its first: enough to tell, whatever its length.
const MOST: usize = 100_000;
/// A clock: this many periods at least, and all but one in ODD of them alike.
const PERIODS: usize = 5;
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
/// A character now and then (`as_uart`): the rates tried, how far a change may be off its bit's end (in bits, and more
/// each bit), and a character of so many changes among them (fewer fit a rate by chance).
const BAUDS: [u32; 13] = [
    1200, 2400, 4800, 9600, 19200, 38400, 57600, 115200, 230400, 460800, 500000, 921600, 1000000,
];
const OFF: (f64, f64) = (0.1, 0.015);
const TELLING: usize = 6;
/// The rows told in words at most (the rest counted).
pub const MOST_SAID: usize = 16;

/// A time in s, to 0.1 us.
fn secs(ticks: f64, rate: f64) -> f64 {
    (ticks / rate * 1e7 + 0.5).floor() / 1e7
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
        let (mut got, mut i, mut most) = (vec![], 0, 0);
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
            most = most.max(j - i);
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
    let rises: Vec<i64> = seen.iter().skip(l.initial as usize).step_by(2).copied().collect();
    let mut per: Vec<i64> = rises.windows(2).map(|w| w[1] - w[0]).collect();
    if per.len() >= PERIODS {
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
            } else if (most - least) as f64 > (STEADY * m as f64).max(2.0 * step as f64) {
                let share = |x: i64| ((x as f64 / m as f64).min(1.0) * 1e4 + 0.5).floor() / 1e4;
                d["duty_range"] = json!([share(least), share(most)]);
            }
            return d;
        }
    }
    if let Some(mut d) = bursts(&rises, step, rate) {
        d["line"] = json!(l.name);
        return d;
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
    }
    d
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
    let cm: Vec<f64> = (got.iter().filter(|s| **s < ECHO_S.1))
        .map(|s| (s * CM_A_S * 10.0 + 0.5).floor() / 10.0)
        .collect();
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
    // (a change between two of the other line's, near the middle of them: two halves of a bridge change together)
    let amid: Vec<(i64, i64)> = (1..turn.len())
        .filter(|&k| turn[k] && turn[k - 1])
        .map(|k| (t[k].0 - t[k - 1].0, t[k + 1].0 - t[k].0))
        .collect();
    let middle = if steady { EVEN.2 } else { QUARTER.3 };
    let near = |x: &&(i64, i64)| x.0.min(x.1) as f64 >= middle * x.0.max(x.1) as f64;
    if (amid.iter().filter(near).count() as f64) < QUARTER.2 * amid.len() as f64 {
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
    let round = |v: f64| (v * 100.0 + 0.5).floor() / 100.0;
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
    let a = s.abs();
    let (v, u) = match a {
        a if a < 1e-6 => (a * 1e9, "ns"),
        a if a < 1e-3 => (a * 1e6, "us"),
        a if a < 1.0 => (a * 1e3, "ms"),
        a => (a, "s"),
    };
    Some((format!("{} {u}", g(v, 3)), s > 0.0))
}

/// What the lines of a part that no claim has (`used`: those the claims have) do, one entry a line; `analog`: its voltages (those a line of
/// `lines` was made of are told by it), of the channels `pins` alone where some are asked for.
pub fn of(lines: &[Line], analog: &[Analog], pins: Option<&[String]>, used: &[&str], rate: f64) -> Vec<Value> {
    let mut out: Vec<Value> = lines
        .iter()
        .filter(|l| !used.contains(&l.name.as_str()))
        .map(|l| same(l, lines, used, rate).unwrap_or_else(|| logic(l, rate)))
        .collect();
    for i in 0..out.len() {
        for j in i + 1..out.len() {
            let free = |k: usize| {
                let l = lines.iter().find(|l| out[k]["line"] == l.name.as_str());
                let duty = out[k]["duty"].as_f64();
                l.filter(|_| out[k]["does"] == "moves" || duty.is_some_and(|d| (EVEN.0..=EVEN.1).contains(&d)))
                    .map(|l| (l, duty.is_some()))
            };
            let (Some((a, x)), Some((b, y))) = (free(i), free(j)) else {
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
    let line_of = |d: &Value| lines.iter().find(|l| d["line"] == l.name.as_str());
    let apart = |d: &Value| {
        ["pulses", "moves", "clock", "servo", "fast"]
            .iter()
            .any(|k| d["does"] == *k)
    };
    for i in 0..out.len() {
        for j in 0..out.len() {
            // (one trigger may be of several sensors)
            let shared = out[i]["part"] == "trigger";
            let both = i != j && (shared || apart(&out[i])) && apart(&out[j]);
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
    for d in out
        .iter_mut()
        .filter(|d| d["does"] == "moves" && d["as_uart"].is_null())
    {
        if let Some(mut c) = line_of(d).and_then(|l| contact(l, rate)) {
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
                let of = |k: usize| lines.iter().find(|l| out[k]["line"] == l.name.as_str());
                let (Some(a), Some(b)) = (of(i), of(j)) else {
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
    let asked = |a: &&Analog| pins.is_none_or(|p| p.is_empty() || p.contains(&a.name));
    for a in analog
        .iter()
        .filter(asked)
        .filter(|a| !lines.iter().any(|l| l.name == a.name))
    {
        if let Some(v) = a.volts().filter(|v| !v.is_empty()) {
            let (low, high) = v
                .iter()
                .fold((f64::INFINITY, f64::NEG_INFINITY), |r, &x| (r.0.min(x), r.1.max(x)));
            out.push(voltage(&a.name, &a.unit, low, high));
        }
    }
    out
}

/// A frequency to four digits: "1 MHz", "32.77 kHz".
fn hz(f: f64) -> String {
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
fn time(s: f64) -> String {
    let (v, u) = match s {
        s if s >= 1.0 => (s, "s"),
        s if s >= 1e-3 => (s * 1e3, "ms"),
        s => (s * 1e6, "us"),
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
            format!(
                "two lines a quarter of a period apart, as a rotary encoder's or a stepper motor's: {all} steps, {ways}"
            )
        }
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
        (_, n) => format!("{} changes", n.unwrap_or(0)),
    }
}

/// So many seconds of a radio clock have a whole minute among them.
pub const RADIO_S: u64 = 120;

/// The stations a radio clock's line may be of.
pub fn stations(d: &Value, or: &str) -> String {
    let all = d["stations"].as_array().into_iter().flatten();
    all.filter_map(|s| s.as_str()).collect::<Vec<_>>().join(or)
}

/// In words for the command lines (Python's `summary.other_lines_text`): what the lines in no bus do, those that do the
/// same together; where no bus was found (`buses` false) that first, and why where it is plain.
pub fn text(does: &[Value], buses: bool) -> Vec<String> {
    let still = !does.is_empty() && does.iter().all(|d| d["does"] == "still");
    let head = match (buses, still) {
        (true, _) if does.is_empty() => return vec![],
        (true, _) => "in no bus:",
        (_, true) => "no bus found: no line moves",
        _ => "no bus found",
    };
    let mut out = vec![head.to_string()];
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
            text(&of(&lines, &[], None, &[], 1e6), false)[1..],
            [
                "  TRIG: the trigger of an ultrasonic distance sensor, 6 times (its echo: ECHO)",
                "  ECHO: the echo of an ultrasonic distance sensor: 8.6 to 17.2 cm, the last 17.2 cm",
                "  CS: low pulses of 10 us, at 100 Hz",
                "  A, B: two lines a quarter of a period apart, as a rotary encoder's or a stepper motor's: 60 steps, 40 one way, 20 the other",
                "  H: a steady square wave of 1 kHz, high 50 %",
                "  L: a steady square wave of 1 kHz, high 51 %",
            ]
        );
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
        let of_one = |e: Vec<i64>| text(&of(&[line("KEY", 1, e)], &[], None, &[], 1e6), false)[1].clone();
        assert_eq!(
            of_one(e.clone()),
            "  KEY: a button's or a switch's contact, 2 times for 100 ms to 300 ms, bouncing up to 1.9 ms"
        );
        // one that comes back to its level each time is told something, not pressed
        let data = [&e[..5], &[100_400], &e[5..6], &[400_050], &e[6..9], &[902_000]].concat();
        assert_eq!(of_one(data), "  KEY: 12 changes");
        // a sensor out of whose reach all is
        let t: Vec<i64> = (0..5).flat_map(|k| [1000 + 60_000 * k, 1010 + 60_000 * k]).collect();
        let far: Vec<i64> = (0..5).flat_map(|k| [1470 + 60_000 * k, 39_470 + 60_000 * k]).collect();
        let lines = [line("T", 0, t), line("E", 0, far)];
        assert_eq!(
            text(&of(&lines, &[], None, &[], 1e6), false)[2],
            "  E: the echo of an ultrasonic distance sensor: no distance, 5 times nothing came back"
        );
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
            text(&d, false)[1].clone()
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
            text(&of(&lines, &[], None, &["TCK"], 24e6), true)[1..],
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
            text(&of(&lines, &[], None, &[], 24.576e6), false)[1..],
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
                text(&of(&[line("IR", idle, e.clone())], &[], None, &[], 1e6), false)[1],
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
            text(&of(&lines, &[], None, &[], 1e6), false)[1..],
            [
                "  A: 24 changes; read as a UART at 9600 baud: 'A' x4",
                "  B: 6 changes; read as a UART at 115200 baud: '.'",
                "  C: 20 changes; read as a UART at 1200 baud: 'O' 'K' 0x0a",
                "  D, E: 6 changes"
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
        let got = text(&of(&lines, &[], None, &[], 1e6), false);
        assert_eq!(
            got,
            [
                "no bus found",
                "  SDA: stays low",
                "  SCL: stays high",
                "  PWM, HI: a steady square wave of 10 kHz, high 75 %",
                "  CLK: 400 changes, most within 3 samples of the last: capture faster",
                "  RST: 1 change",
                "  X: 4 changes",
            ]
        );
        assert_eq!(
            text(&of(&lines[..2], &[], None, &[], 1e6), false)[0],
            "no bus found: no line moves"
        );
        // beside a bus: the lines it has not, those that do the same together
        let bus = [json!({"protocol": "uart", "roles": {"data": "CLK"}})];
        let got = text(&of(&lines[1..6], &[], None, &used(&bus), 1e6), true);
        assert_eq!(
            got,
            [
                "in no bus:",
                "  SCL: stays high",
                "  PWM, HI: a steady square wave of 10 kHz, high 75 %",
                "  RST: 1 change"
            ]
        );
        assert!(text(&[], true).is_empty());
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
            text(&of(&got, &[], None, &[], 1e6), true)[1..],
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
    }
}
