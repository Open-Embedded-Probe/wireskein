//! A recording's lines as CSV (docs/interface.md §2: `convert OUT.csv`; the GUI's *Save the lines as CSV*): a row
//! where any line changes or an analog line has a sample, as Logic 2's and DSView's exports - `time_s,tick,` then a
//! column a digital line (0 / 1) and a column an analog line (its value as Python's `repr(float)` writes it, the latest
//! sample at or before the row; empty before its first). The first row is at the range's start with each line's
//! level and value there. Python's `wireskein._engine.csvio` writes the same text.

use crate::pyfmt::repr_f64;
use crate::{Analog, Capture};
use std::path::Path;

/// The most rows written: a range with more changes and samples is refused.
pub const ROWS_MAX: usize = 2_000_000;

/// A CSV field: quoted when it holds a comma, a quote or a line break (its quotes doubled).
pub fn field(s: &str) -> String {
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

/// A digital line's column: its name, its level at the range's start and its changes inside the range (after its
/// start, before its end; in order).
pub struct DigitalCol<'a> {
    pub name: &'a str,
    pub level: u8,
    pub edges: &'a [i64],
}

/// An analog line's column: its head (`analog_head`), its value at the range's start (None: no sample yet) and its
/// samples inside the range (after its start, before its end; (tick, value) in order).
pub struct AnalogCol {
    pub head: String,
    pub before: Option<f64>,
    pub samples: Vec<(i64, f64)>,
}

/// An analog line's column head: `name (unit)`, the name alone without a unit.
pub fn analog_head(name: &str, unit: &str) -> String {
    if unit.is_empty() {
        name.to_string()
    } else {
        format!("{name} ({unit})")
    }
}

/// The CSV of these columns from tick `a` on (`secs`: a tick's time in seconds, written with 12 decimals).
pub fn lines_csv(
    digital: &[DigitalCol],
    analog: &[AnalogCol],
    a: i64,
    secs: impl Fn(i64) -> f64,
) -> Result<String, String> {
    if digital.is_empty() && analog.is_empty() {
        return Err("no line to write".into());
    }
    let n: usize =
        digital.iter().map(|d| d.edges.len()).sum::<usize>() + analog.iter().map(|x| x.samples.len()).sum::<usize>();
    if n > ROWS_MAX {
        return Err(format!(
            "more than {ROWS_MAX} changes and samples in the range: choose a shorter one"
        ));
    }
    // (tick, column, value): a digital column's change, an analog column's sample
    let nd = digital.len();
    let mut ev: Vec<(i64, usize, f64)> = Vec::with_capacity(n);
    for (k, d) in digital.iter().enumerate() {
        ev.extend(d.edges.iter().map(|&t| (t, k, 0.0)));
    }
    for (k, x) in analog.iter().enumerate() {
        ev.extend(x.samples.iter().map(|&(t, v)| (t, nd + k, v)));
    }
    ev.sort_by_key(|e| e.0);
    let mut levels: Vec<u8> = digital.iter().map(|d| d.level).collect();
    let mut values: Vec<Option<f64>> = analog.iter().map(|x| x.before).collect();
    let mut out = String::with_capacity(32 * (ev.len() + 2));
    out.push_str("time_s,tick");
    for d in digital {
        out.push(',');
        out.push_str(&field(d.name));
    }
    for x in analog {
        out.push(',');
        out.push_str(&field(&x.head));
    }
    out.push('\n');
    let row = |out: &mut String, t: i64, levels: &[u8], values: &[Option<f64>]| {
        use std::fmt::Write;
        let _ = write!(out, "{:.12},{t}", secs(t));
        for l in levels {
            out.push(',');
            out.push(if *l == 1 { '1' } else { '0' });
        }
        for v in values {
            out.push(',');
            if let Some(v) = v {
                out.push_str(&repr_f64(*v));
            }
        }
        out.push('\n');
    };
    row(&mut out, a, &levels, &values);
    let mut i = 0;
    while i < ev.len() {
        let t = ev[i].0;
        while i < ev.len() && ev[i].0 == t {
            let (_, k, v) = ev[i];
            if k < nd {
                levels[k] ^= 1;
            } else {
                values[k - nd] = Some(v);
            }
            i += 1;
        }
        row(&mut out, t, &levels, &values);
    }
    Ok(out)
}

/// The tick of an analog channel's sample k: the first tick at or after it (t0_ticks + k * tick_hz / rate_hz, exact).
pub fn sample_tick(x: &Analog, tick_hz: (i64, i64), k: usize) -> i64 {
    // t0 = a / b, a sample = (tn * rd) / (td * rn) ticks
    let (a, b) = (x.t0_ticks.0 as i128, x.t0_ticks.1 as i128);
    let (tn, td) = (tick_hz.0 as i128, tick_hz.1 as i128);
    let (rn, rd) = (x.rate_hz.0 as i128, x.rate_hz.1 as i128);
    let num = a * td * rn + k as i128 * tn * rd * b;
    let den = b * td * rn;
    num.div_euclid(den) as i64 + (num.rem_euclid(den) != 0) as i64
}

/// The only part of a capture as CSV over its whole length (`convert OUT.csv`): its logic lines, then its analog ones
/// (in volts when they convert, else their raw values with the unit "raw"). Refused for lines kept as changes whose
/// quanta hide changes (no form in it, as in a .sr or a VCD).
pub fn capture_csv(cap: &Capture) -> Result<String, String> {
    let [p] = cap.parts.as_slice() else {
        return Err(format!(
            "a CSV holds one gapless run, not {} parts: --part K writes one",
            cap.parts.len()
        ));
    };
    let hid: Vec<String> = p
        .events
        .iter()
        .filter(|t| t.hidden() > 0)
        .map(|t| t.name.clone())
        .collect();
    if !hid.is_empty() {
        return Err(format!(
            "a CSV has no form for lines kept as changes whose quanta hide changes: {} (keep it as a WireSkein file)",
            hid.join(", ")
        ));
    }
    let b = p.ticks;
    let digital: Vec<DigitalCol> = p
        .lines
        .iter()
        .map(|l| {
            let at0 = l.edges.partition_point(|&e| e <= 0);
            let end = l.edges.partition_point(|&e| e < b);
            DigitalCol {
                name: &l.name,
                level: l.initial ^ (at0 % 2) as u8,
                edges: &l.edges[at0..end.max(at0)],
            }
        })
        .collect();
    let analog: Vec<AnalogCol> = p
        .analog
        .iter()
        .map(|x| {
            let (vals, unit) = match x.volts() {
                Some(v) => (v, x.unit.as_str()),
                None => (x.values.clone(), "raw"),
            };
            let mut before = None;
            let mut samples = vec![];
            for (k, &v) in vals.iter().enumerate() {
                let t = sample_tick(x, cap.tick_hz, k);
                if t <= 0 {
                    before = Some(v);
                } else if t < b {
                    samples.push((t, v));
                }
            }
            AnalogCol {
                head: analog_head(&x.name, unit),
                before,
                samples,
            }
        })
        .collect();
    let (num, den) = cap.tick_hz;
    lines_csv(&digital, &analog, 0, |t| (t as i128 * den as i128) as f64 / num as f64)
}

/// `capture_csv` written to a file.
pub fn write_csv(path: &Path, cap: &Capture) -> Result<(), String> {
    let text = capture_csv(cap)?;
    std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_where_anything_changes_or_is_sampled() {
        let d = [DigitalCol {
            name: "A,1",
            level: 1,
            edges: &[3, 5],
        }];
        let x = [AnalogCol {
            head: analog_head("V", "V"),
            before: None,
            samples: vec![(2, 0.5), (5, 1e-7)],
        }];
        let got = lines_csv(&d, &x, 0, |t| t as f64 * 1e-3).unwrap();
        assert_eq!(
            got,
            "time_s,tick,\"A,1\",V (V)\n0.000000000000,0,1,\n0.002000000000,2,1,0.5\n\
             0.003000000000,3,0,0.5\n0.005000000000,5,1,1e-07\n"
        );
    }
}
