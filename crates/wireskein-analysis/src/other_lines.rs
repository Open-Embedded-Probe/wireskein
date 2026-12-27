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
/// The rows told in words at most (the rest counted).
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
                          "duty": (high as f64 / span * 1e6 + 0.5).floor() / 1e6});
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

/// What a line does, in words.
fn what(d: &Value) -> String {
    let f = |k: &str| d[k].as_f64().unwrap_or(0.0);
    match (d["does"].as_str().unwrap_or(""), d["changes"].as_u64()) {
        ("still", _) if d["level"].is_u64() => ["stays low", "stays high"][(f("level") > 0.0) as usize].into(),
        ("still", _) => format!("stays at {} V", g(f("volts"), 4)),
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
        assert_eq!(
            voltage("A", "V", 3.28, 3.31),
            json!({"line": "A", "does": "still", "volts": 3.3})
        );
    }
}
