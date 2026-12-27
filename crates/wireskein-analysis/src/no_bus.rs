//! Where no bus is read: what each line does (docs/analysis-format.md §4.3; Python's `_engine/no_bus.py`), so that
//! "no bus found" says why: nothing moves (a wire, a supply, a pull-up), a line changes faster than it was sampled, a
//! clock alone.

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
/// The lines told in words at most (the rest counted).
pub const MOST_SAID: usize = 16;

/// A logic line: `still` at a level, a `clock`, `fast` for its rate, or `moves` (so many times).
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
            let high: i64 = (0..rises.len() - 1)
                .map(|k| seen[l.initial as usize + 2 * k + 1] - rises[k])
                .sum();
            return json!({"line": l.name, "does": "clock", "freq_hz": rate * per.len() as f64 / span,
                          "duty": (high as f64 / span * 1e3 + 0.5).floor() / 1e3});
        }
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

/// What the lines of a part no bus was read in do, one entry a line; `analog`: its voltages (those a line of `lines`
/// was made of are told by it).
pub fn of(lines: &[Line], analog: &[Analog], rate: f64) -> Vec<Value> {
    let mut out: Vec<Value> = lines.iter().map(|l| logic(l, rate)).collect();
    for a in analog.iter().filter(|a| !lines.iter().any(|l| l.name == a.name)) {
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

/// In words for the command lines (Python's `summary.no_bus_text`): that no bus was found, why where it is plain, and
/// what each line does.
pub fn text(does: &[Value]) -> Vec<String> {
    let still = !does.is_empty() && does.iter().all(|d| d["does"] == "still");
    let mut out = vec![
        if still {
            "no bus found: no line moves"
        } else {
            "no bus found"
        }
        .to_string(),
    ];
    let f = |d: &Value, k: &str| d[k].as_f64().unwrap_or(0.0);
    for d in does.iter().take(MOST_SAID) {
        let what = match (d["does"].as_str().unwrap_or(""), d["changes"].as_u64()) {
            ("still", _) if d["level"].is_u64() => ["stays low", "stays high"][(f(d, "level") > 0.0) as usize].into(),
            ("still", _) => format!("stays at {} V", g(f(d, "volts"), 4)),
            ("clock", _) => format!(
                "a steady square wave of {}, high {} %",
                hz(f(d, "freq_hz")),
                g(f(d, "duty") * 1e2, 3)
            ),
            ("fast", Some(n)) => format!("{n} changes, most within 2 samples of the last: capture faster"),
            ("voltage", _) => format!(
                "{} to {} {}, not a digital signal",
                g(f(d, "low"), 4),
                g(f(d, "high"), 4),
                d["unit"].as_str().unwrap_or("")
            ),
            (_, Some(1)) => "1 change".into(),
            (_, n) => format!("{} changes", n.unwrap_or(0)),
        };
        out.push(format!("  {}: {what}", d["line"].as_str().unwrap_or("")));
    }
    if does.len() > MOST_SAID {
        out.push(format!("  ... {} more lines", does.len() - MOST_SAID));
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
        let got = text(&of(&lines, &[], 1e6));
        assert_eq!(
            got,
            [
                "no bus found",
                "  SDA: stays low",
                "  SCL: stays high",
                "  PWM: a steady square wave of 10 kHz, high 75 %",
                "  HI: a steady square wave of 10 kHz, high 75 %",
                "  CLK: 400 changes, most within 2 samples of the last: capture faster",
                "  RST: 1 change",
                "  X: 4 changes",
            ]
        );
        assert_eq!(text(&of(&lines[..2], &[], 1e6))[0], "no bus found: no line moves");
        assert_eq!(
            voltage("A", "V", 3.28, 3.31),
            json!({"line": "A", "does": "still", "volts": 3.3})
        );
    }
}
