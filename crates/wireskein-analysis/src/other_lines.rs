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
/// Of so many changes and more, half of them within two samples of the one before: too fast for the rate.
const FAST: usize = 16;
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

/// A logic line: `still` at a level, a `clock` or a `servo`'s pulses, a radio receiver's channels (`ppm`), `fast` for its
/// rate, or `moves` (so many times).
fn logic(l: &Line, rate: f64) -> Value {
    let e = &l.edges;
    if e.is_empty() {
        return json!({"line": l.name, "does": "still", "level": l.initial});
    }
    let step = l.step.max(1);
    let seen = &e[..e.len().min(MOST)];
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
            } else if (most - least) as f64 > (STEADY * m as f64).max(2.0 * step as f64) {
                let share = |x: i64| ((x as f64 / m as f64).min(1.0) * 1e4 + 0.5).floor() / 1e4;
                d["duty_range"] = json!([share(least), share(most)]);
            }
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
    let fast = e.len() >= FAST && gaps[gaps.len() / 2] <= 2 * step;
    json!({"line": l.name, "does": if fast { "fast" } else { "moves" }, "changes": e.len()})
}

/// What a voltage no digital line was made of does: `still` at a level, or a `voltage` between two.
pub fn voltage(name: &str, unit: &str, low: f64, high: f64) -> Value {
    let round = |v: f64| (v * 100.0 + 0.5).floor() / 100.0;
    if unit == "V" && high - low < LEAST_SWING_V {
        json!({"line": name, "does": "still", "volts": round((low + high) / 2.0)})
    } else {
        json!({"line": name, "does": "voltage", "low": round(low), "high": round(high), "unit": unit})
    }
}

/// What the lines of a part that no claim has (`used`: those the claims have) do, one entry a line; `analog`: its voltages (those a line of
/// `lines` was made of are told by it), of the channels `pins` alone where some are asked for.
pub fn of(lines: &[Line], analog: &[Analog], pins: Option<&[String]>, used: &[&str], rate: f64) -> Vec<Value> {
    let mut out: Vec<Value> = lines
        .iter()
        .filter(|l| !used.contains(&l.name.as_str()))
        .map(|l| logic(l, rate))
        .collect();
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
        ("clock", _) => format!(
            "a steady square wave of {}, high {} %",
            hz(f("freq_hz")),
            g(f("duty") * 1e2, 3)
        ),
        ("fast", Some(n)) => format!("{n} changes, most within 2 samples of the last: capture faster"),
        ("voltage", _) => format!(
            "{} to {} {}, not a digital signal",
            g(f("low"), 4),
            g(f("high"), 4),
            d["unit"].as_str().unwrap_or("")
        ),
        (_, Some(1)) => "1 change".into(),
        (_, n) => format!("{} changes", n.unwrap_or(0)),
    }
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
                "  CLK: 400 changes, most within 2 samples of the last: capture faster",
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
    }
}
