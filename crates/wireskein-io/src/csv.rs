//! A recording's lines as CSV (docs/interface.md §2: `convert OUT.csv`; the GUI's *Save the lines as CSV*): a row
//! where any line changes or an analog line has a sample, as Logic 2's and DSView's exports - `time_s,tick,` then a
//! column a digital line (0 / 1) and a column an analog line (its value as Python's `repr(float)` writes it, the latest
//! sample at or before the row; empty before its first). The first row is at the range's start with each line's
//! level and value there. Python's `wireskein._engine.csvio` writes the same text.
//!
//! Rows at a fixed interval instead (`--every`, `lines_csv_every`): each line's level and value at each row's tick.
//!
//! Read back (`read`): such a CSV as a capture of one part - its ticks from the first row's, its tick rate from the
//! time and tick columns, a column of only `0` and `1` a logic line, any other an analog line (`name (unit)`, its
//! samples evenly spaced on the rows). Python's `_engine.csvio.read_csv` reads the same.

use crate::pyfmt::repr_f64;
use crate::{Analog, Capture, Kind, Line, Part};
use serde_json::{Map, Value, json};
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
    lines_csv_at(digital, analog, a, None, secs)
}

/// The CSV of these columns at a row every `step` ticks from `a` until before `b` (each line's level and value at
/// the row's tick, a change or sample at that tick counted).
pub fn lines_csv_every(
    digital: &[DigitalCol],
    analog: &[AnalogCol],
    a: i64,
    b: i64,
    step: i64,
    secs: impl Fn(i64) -> f64,
) -> Result<String, String> {
    lines_csv_at(digital, analog, a, Some((b, step)), secs)
}

/// The ticks of an interval of `seconds` at `tick_hz` (rounded to whole ticks; refused under one).
pub fn every_ticks(seconds: f64, tick_hz: (i64, i64)) -> Result<i64, String> {
    let t = (seconds * (tick_hz.0 as f64 / tick_hz.1 as f64) + 0.5).floor();
    if !(t >= 1.0 && t.is_finite()) {
        return Err(format!("--every {}: shorter than a tick", repr_f64(seconds)));
    }
    Ok(t as i64)
}

fn lines_csv_at(
    digital: &[DigitalCol],
    analog: &[AnalogCol],
    a: i64,
    every: Option<(i64, i64)>,
    secs: impl Fn(i64) -> f64,
) -> Result<String, String> {
    if digital.is_empty() && analog.is_empty() {
        return Err("no line to write".into());
    }
    if let Some((b, step)) = every {
        let step = step.max(1);
        let rows = ((b - a).max(1) + step - 1) / step;
        if rows > ROWS_MAX as i64 {
            return Err(format!(
                "more than {ROWS_MAX} rows in the range at that interval: choose a longer one"
            ));
        }
    }
    let n: usize =
        digital.iter().map(|d| d.edges.len()).sum::<usize>() + analog.iter().map(|x| x.samples.len()).sum::<usize>();
    if every.is_none() && n > ROWS_MAX {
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
    if let Some((b, step)) = every {
        // a row at each interval: the changes and samples up to its tick put first
        let mut i = 0;
        let mut t = a;
        loop {
            while i < ev.len() && ev[i].0 <= t {
                let (_, k, v) = ev[i];
                if k < nd {
                    levels[k] ^= 1;
                } else {
                    values[k - nd] = Some(v);
                }
                i += 1;
            }
            row(&mut out, t, &levels, &values);
            t += step;
            if t >= b {
                break;
            }
        }
        return Ok(out);
    }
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
    capture_csv_every(cap, None)
}

/// `capture_csv`, or with a row every `every` seconds (`--every`: rounded to whole ticks).
pub fn capture_csv_every(cap: &Capture, every: Option<f64>) -> Result<String, String> {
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
    let secs = |t: i64| (t as i128 * den as i128) as f64 / num as f64;
    match every {
        Some(s) => lines_csv_every(&digital, &analog, 0, b, every_ticks(s, cap.tick_hz)?, secs),
        None => lines_csv(&digital, &analog, 0, secs),
    }
}

/// `capture_csv` written to a file.
pub fn write_csv(path: &Path, cap: &Capture) -> Result<(), String> {
    write_csv_every(path, cap, None)
}

/// `capture_csv_every` written to a file.
pub fn write_csv_every(path: &Path, cap: &Capture, every: Option<f64>) -> Result<(), String> {
    let text = capture_csv_every(cap, every)?;
    std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))
}

/// Whether a file's first bytes are such a CSV's head (`time_s,tick`, after a byte order mark).
pub fn looks_like(head: &[u8]) -> bool {
    let h = head.strip_prefix(b"\xef\xbb\xbf").unwrap_or(head);
    h.starts_with(b"time_s,tick") && matches!(h.get(11), None | Some(b',' | b'\r' | b'\n'))
}

/// A CSV's records (RFC 4180: fields quoted with their quotes doubled, a line break inside quotes kept); a line
/// ends at `\n` or `\r\n`. Empty lines are no record.
fn records(text: &str) -> Result<Vec<Vec<String>>, String> {
    let mut out = vec![];
    let mut rec: Vec<String> = vec![];
    let mut f = String::new();
    let mut quoted = false;
    let mut at_start = true;
    let mut it = text.chars().peekable();
    while let Some(c) = it.next() {
        if quoted {
            if c == '"' {
                if it.peek() == Some(&'"') {
                    it.next();
                    f.push('"');
                } else {
                    quoted = false;
                }
            } else {
                f.push(c);
            }
            continue;
        }
        match c {
            '"' if at_start => {
                quoted = true;
                at_start = false;
            }
            ',' => {
                rec.push(std::mem::take(&mut f));
                at_start = true;
            }
            '\r' if it.peek() == Some(&'\n') => {}
            '\n' => {
                rec.push(std::mem::take(&mut f));
                if !(rec.len() == 1 && rec[0].is_empty()) {
                    out.push(std::mem::take(&mut rec));
                }
                rec.clear();
                at_start = true;
            }
            _ => {
                f.push(c);
                at_start = false;
            }
        }
    }
    if quoted {
        return Err("a quoted field not closed".into());
    }
    if !f.is_empty() || !rec.is_empty() {
        rec.push(f);
        out.push(rec);
    }
    Ok(out)
}

fn gcd(a: i128, b: i128) -> i128 {
    if b == 0 { a.abs() } else { gcd(b, a % b) }
}

/// (n, d) reduced, d > 0.
fn reduced(n: i128, d: i128) -> (i64, i64) {
    let g = gcd(n, d).max(1) * if d < 0 { -1 } else { 1 };
    ((n / g) as i64, (d / g) as i64)
}

/// The tick rate of rows `dt` ticks and `ds` seconds apart: a whole number of hertz when the times fit one to the
/// 12 decimals they are written with, else to a thousandth of a hertz.
fn tick_rate(dt: i64, ds: f64) -> (i64, i64) {
    let hz = dt as f64 / ds;
    let r = (hz + 0.5).floor();
    if r >= 1.0 && (dt as f64 / r - ds).abs() <= 1e-12 + 1e-9 * ds {
        return (r as i64, 1);
    }
    let m = (hz * 1000.0 + 0.5).floor().max(1.0);
    reduced(m as i128, 1000)
}

/// ceil(n / d), d > 0.
fn ceil_div(n: i128, d: i128) -> i128 {
    n.div_euclid(d) + (n.rem_euclid(d) != 0) as i128
}

/// An analog column's samples on the rows: ((count, span): a sample every span / count ticks, the first sample's
/// tick times count, the values). `ticks` the rows' (from 0), `cells` the column's, `dig` whether a logic column
/// changes at the row.
#[allow(clippy::type_complexity)]
fn analog_grid(
    name: &str,
    ticks: &[i64],
    cells: &[Option<f64>],
    dig: &[bool],
) -> Result<((i128, i128), i128, Vec<f64>), String> {
    let r: Vec<usize> = (1..ticks.len()).filter(|&i| cells[i].is_some()).collect();
    let mut t: Vec<usize> = r.iter().copied().filter(|&i| !dig[i]).collect();
    if t.len() < 2 {
        t = r;
    }
    // the value held at a tick: the last row's at or before it
    let held = |x: i128| -> Option<f64> {
        let k = ticks.partition_point(|&y| (y as i128) <= x);
        k.checked_sub(1).and_then(|k| cells[k])
    };
    match t.len() {
        0 => match cells[0] {
            Some(v) => Ok(((1, 1), 0, vec![v])),
            None => Err(format!("{name}: an analog column with no value")),
        },
        1 => {
            let x = ticks[t[0]] as i128;
            let v1 = cells[t[0]].unwrap_or(0.0);
            match cells[0] {
                Some(v) => Ok(((1, x), 0, vec![v, v1])),
                None => Ok(((1, 1), x, vec![v1])),
            }
        }
        _ => {
            let tt: Vec<i128> = t.iter().map(|&i| ticks[i] as i128).collect();
            let mut diffs: Vec<i128> = tt.windows(2).map(|w| w[1] - w[0]).collect();
            diffs.sort();
            let m = diffs[(diffs.len() - 1) / 2];
            let (t0, span) = (tt[0], tt[tt.len() - 1] - tt[0]);
            let count = ((2 * span + m) / (2 * m)).max(1);
            // sample k at ceil(t0 + k * span / count)
            for &x in &tt {
                let k = (2 * (x - t0) * count + span) / (2 * span);
                if ceil_div(t0 * count + k * span, count) != x {
                    return Err(format!(
                        "{name}: an analog column whose samples are not evenly spaced on the rows"
                    ));
                }
            }
            // back to the first on the grid after the first row (a row of a logic change may be one)
            let mut first = t0 * count;
            loop {
                let c = first - span;
                let x = ceil_div(c, count);
                if x > 0 && ticks.binary_search(&(x as i64)).is_ok() {
                    first = c;
                } else {
                    break;
                }
            }
            let mut values = vec![];
            if let Some(v) = cells[0] {
                // the value at the first row: a sample a step before
                first -= span;
                values.push(v);
            }
            let last = tt[tt.len() - 1] * count;
            let mut k = values.len() as i128;
            loop {
                let c = first + k * span;
                if c > last {
                    break;
                }
                values.push(held(ceil_div(c, count)).unwrap_or(0.0));
                k += 1;
            }
            Ok(((count, span), first, values))
        }
    }
}

/// A CSV as `lines_csv` writes it read back as a capture of one part (module doc).
pub fn read(text: &str) -> Result<Capture, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let recs = records(text)?;
    let Some((head, rows)) = recs.split_first() else {
        return Err("an empty CSV".into());
    };
    if head.len() < 2 || head[0] != "time_s" || head[1] != "tick" {
        return Err("not a CSV of lines: its head is not time_s,tick,...".into());
    }
    if rows.is_empty() {
        return Err("a CSV of no rows".into());
    }
    let mut times = Vec::with_capacity(rows.len());
    let mut ticks = Vec::with_capacity(rows.len());
    for (i, r) in rows.iter().enumerate() {
        let at = i + 2;
        if r.len() != head.len() {
            return Err(format!("line {at}: {} fields, the head has {}", r.len(), head.len()));
        }
        let s: f64 = r[0]
            .trim()
            .parse()
            .map_err(|_| format!("line {at}: time_s {:?} is no number", r[0]))?;
        let t: i64 = r[1]
            .trim()
            .parse()
            .map_err(|_| format!("line {at}: tick {:?} is no whole number", r[1]))?;
        if ticks.last().is_some_and(|&p| t <= p) {
            return Err(format!("line {at}: tick {t} not after the row before's"));
        }
        times.push(s);
        ticks.push(t);
    }
    if rows.len() < 2 {
        return Err("a CSV of one row: no time to tell its tick rate from".into());
    }
    let (dt, ds) = (ticks[ticks.len() - 1] - ticks[0], times[times.len() - 1] - times[0]);
    if ds.is_nan() || ds <= 0.0 {
        return Err("its times do not go forward: no tick rate".into());
    }
    let tick_hz = tick_rate(dt, ds);
    let base = ticks[0];
    let ticks: Vec<i64> = ticks.iter().map(|t| t - base).collect();
    let n_ticks = ticks[ticks.len() - 1] + 1;
    let ncol = head.len() - 2;
    let is_dig: Vec<bool> = (0..ncol)
        .map(|j| rows.iter().all(|r| r[j + 2] == "0" || r[j + 2] == "1"))
        .collect();
    let mut dig = vec![false; rows.len()];
    for i in 1..rows.len() {
        dig[i] = (0..ncol).any(|j| is_dig[j] && rows[i][j + 2] != rows[i - 1][j + 2]);
    }
    let mut lines = vec![];
    let mut traces = vec![];
    let mut skipped = vec![];
    for j in 0..ncol {
        let name = &head[j + 2];
        if is_dig[j] {
            let initial = (rows[0][j + 2] == "1") as u8;
            let edges = (1..rows.len())
                .filter(|&i| rows[i][j + 2] != rows[i - 1][j + 2])
                .map(|i| ticks[i])
                .collect();
            lines.push(Line {
                name: name.clone(),
                initial,
                edges,
                step: 1,
                phase: 0,
                reduction: None,
                acquisition: Map::new(),
            });
            continue;
        }
        let (name, unit) = match name.strip_suffix(')').and_then(|n| n.rsplit_once(" (")) {
            Some((n, u)) if !u.contains(['(', ')']) => (n.to_string(), u.to_string()),
            _ => (name.clone(), String::new()),
        };
        let mut cells = Vec::with_capacity(rows.len());
        let mut seen = false;
        for (i, r) in rows.iter().enumerate() {
            let c = r[j + 2].trim();
            if c.is_empty() {
                if seen {
                    return Err(format!("line {}: {name} is empty after a value", i + 2));
                }
                cells.push(None);
                continue;
            }
            seen = true;
            let v: f64 = c
                .parse()
                .map_err(|_| format!("line {}: {name}: {c:?} is no number", i + 2))?;
            cells.push(Some(v));
        }
        let ((count, span), first, values) = analog_grid(&name, &ticks, &cells, &dig)?;
        // samples a second = tick_hz * count / span; the first at first / count ticks
        let rate_hz = reduced(tick_hz.0 as i128 * count, tick_hz.1 as i128 * span);
        skipped.push(json!({"name": name, "encoding": "csv", "analog": true}));
        traces.push(Analog {
            name,
            encoding: "analog-f32".into(),
            rate_hz,
            t0_ticks: reduced(first, count),
            width: 32,
            value_bits: None,
            zero: None,
            scale_nv: None,
            unit,
            values,
            acquisition: Map::new(),
        });
    }
    let meta: Map<String, Value> = Map::new();
    Ok(Capture {
        kind: Kind::Csv,
        tick_hz,
        id: None,
        complete: true,
        lost: vec![],
        layout: "timeline".into(),
        n_parts: 1,
        meta: meta.clone(),
        parts: vec![Part {
            part: 0,
            parts: None,
            ticks: n_ticks,
            tick0: Some(0),
            meta,
            lines,
            events: vec![],
            analog: traces,
            skipped,
        }],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_at_an_interval() {
        let d = [DigitalCol {
            name: "A",
            level: 0,
            edges: &[3, 5],
        }];
        let x = [AnalogCol {
            head: analog_head("V", "V"),
            before: None,
            samples: vec![(2, 0.5)],
        }];
        let got = lines_csv_every(&d, &x, 0, 7, 2, |t| t as f64 * 1e-3).unwrap();
        assert_eq!(
            got,
            "time_s,tick,A,V (V)\n0.000000000000,0,0,\n0.002000000000,2,0,0.5\n\
             0.004000000000,4,1,0.5\n0.006000000000,6,0,0.5\n"
        );
        assert_eq!(every_ticks(1e-6, (1_000_000, 1)), Ok(1));
        assert!(every_ticks(4e-7, (1_000_000, 1)).is_err());
    }

    #[test]
    fn read_back_as_written() {
        let d = [DigitalCol {
            name: "A,1",
            level: 1,
            edges: &[3, 5, 6],
        }];
        let x = [AnalogCol {
            head: analog_head("V", "V"),
            before: Some(0.25),
            samples: (1..8).map(|k| (k * 2, k as f64 * 0.5)).collect(),
        }];
        let text = lines_csv(&d, &x, 0, |t| t as f64 * 1e-6).unwrap();
        let cap = read(&text).unwrap();
        assert_eq!(cap.tick_hz, (1_000_000, 1));
        let p = &cap.parts[0];
        assert_eq!((p.lines[0].name.as_str(), p.lines[0].initial), ("A,1", 1));
        assert_eq!(p.lines[0].edges, [3, 5, 6]);
        let a = &p.analog[0];
        assert_eq!((a.name.as_str(), a.unit.as_str()), ("V", "V"));
        assert_eq!((a.rate_hz, a.t0_ticks), ((500_000, 1), (0, 1)));
        assert_eq!(a.values, [0.25, 0.5, 1.0, 1.5, 2.0, 2.5, 3.0, 3.5]);
        // written again: the same text
        let again = capture_csv(&cap).unwrap();
        assert_eq!(again, text);
        assert!(read("time_s,tick,A\n0,0,1\n").is_err());
        assert!(read("a,b\n0,0\n").is_err());
        assert!(looks_like(b"time_s,tick,A\n") && !looks_like(b"time_s,ticks"));
    }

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
