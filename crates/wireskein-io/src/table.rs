//! A table of numbers read as lines (docs/interface.md §2): what oscilloscopes save as CSV, and a table made by hand.
//! No maker's format in particular; what they have in common, whatever words stand before the numbers:
//!
//! - a column of times first, then a column a channel; or the samples' numbers first with `Start` and `Increment` in
//!   the head; or no times at all with the time between samples in the head (`tInc = 1e-9`, `Sample Interval`, `XInc`),
//!   or their rate (`Samplerate: 1 MHz`, `Sampling Rate: 100KSa/s`), as with the samples' numbers too;
//! - fields apart by commas, by semicolons or tabs (then a comma may be the decimal point); fields of words beside the
//!   numbers' own columns (the numbers begin where the last line's first field that is not empty is);
//! - the line of names and one of units (`Second,Volt`, `(ms),(mV)`) right before the numbers, or units in the names
//!   (`Time (us)`, `time_us`, `micros`, `CH1(V)`); without names (or with ones of another encoding) CH1, CH2, ...;
//!   without units seconds and volts; millivolts are made volts.
//!
//! The samples' numbers with no time between them are refused: the rate is not in the file.
//!
//! Times evenly apart to the last digit they are written with are samples at one rate, the roundest that fits (a tick a
//! sample); other times are read to the nanosecond, a row where something changes. Python's `_engine.csvtable` reads the
//! same.

use crate::csv::{Cells, gcd, reduced};
use crate::pyfmt::repr_f64;
use std::borrow::Cow;

/// Bytes looked at to tell such a table.
pub const HEAD: usize = 4096;
const COUNTS: [&str; 11] = [
    "sample",
    "samples",
    "sample number",
    "sample no",
    "sample no.",
    "sample_number",
    "index",
    "#",
    "no",
    "no.",
    "n",
];
const INTERVALS: [&str; 5] = ["sample interval", "xinc", "x inc", "x increment", "xincrement"];

/// A decimal number as written, nothing else (`inf`, `1_000`, `0x10`).
fn number(s: &str) -> Option<f64> {
    if let [c @ b'0'..=b'9'] = s.as_bytes() {
        return Some((c - b'0') as f64); // (a logic line's, most of them)
    }
    let digits = |s: &str| s.bytes().all(|c| c.is_ascii_digit());
    let (m, e) = match s.split_once(['e', 'E']) {
        Some((m, e)) => (m, Some(e)),
        None => (s, None),
    };
    let sign = |s: &str| s.strip_prefix(['+', '-']).map_or(s.len(), str::len);
    let m = &m[m.len() - sign(m)..];
    let (whole, part) = m.split_once('.').unwrap_or((m, ""));
    if whole.len() + part.len() == 0 || !digits(whole) || !digits(part) {
        return None;
    }
    if let Some(e) = e {
        let e = &e[e.len() - sign(e)..];
        if e.is_empty() || !digits(e) {
            return None;
        }
    }
    s.parse().ok().filter(|v: &f64| v.is_finite())
}

/// A line's fields without the empty ones at its end; a decimal comma made a point. As the line has them, not copied:
/// a table of a row a sample has millions.
fn split<'a>(line: &'a str, d: char, out: &mut Vec<Cow<'a, str>>) {
    out.clear();
    out.extend((line.split(d)).map(|f| Cow::Borrowed(f.trim().trim_matches('"').trim())));
    while out.last().is_some_and(|f| f.is_empty()) {
        out.pop();
    }
    if d != ',' {
        for f in out.iter_mut().filter(|f| f.bytes().filter(|&c| c == b',').count() == 1) {
            let p = f.replace(',', ".");
            if number(&p).is_some() {
                *f = Cow::Owned(p);
            }
        }
    }
}

fn bare(s: &str) -> String {
    s.trim_matches(['(', ')', '[', ']', ' ', '\t']).to_lowercase()
}

/// A name and the unit in brackets at its end ("" without one).
fn apart(name: &str) -> (&str, &str) {
    let inner = name.strip_suffix([')', ']']);
    match inner.and_then(|n| n.rfind(['(', '[', ')', ']']).map(|i| (n, i))) {
        Some((n, i)) if n[i..].starts_with(['(', '[']) => (n[..i].trim_end(), n[i + 1..].trim()),
        _ => (name, ""),
    }
}

/// What a unit's word is, and what a value in it is times to be.
fn unit(s: &str) -> Option<(&'static str, f64)> {
    Some(match s {
        "v" | "volt" | "volts" => ("V", 1.0),
        "mv" | "millivolt" | "millivolts" => ("V", 1e-3),
        "a" | "amp" | "amps" | "ampere" | "amperes" => ("A", 1.0),
        "ma" => ("A", 1e-3),
        _ => return None,
    })
}

fn seconds(s: &str) -> Option<f64> {
    Some(match s {
        "s" | "\u{79d2}" | "sec" | "second" | "seconds" => 1.0,
        "ms" | "millisecond" | "milliseconds" | "msec" | "millis" | "\u{30df}\u{30ea}\u{79d2}" => 1e-3,
        "us"
        | "\u{b5}s"
        | "\u{3bc}s"
        | "microsecond"
        | "microseconds"
        | "usec"
        | "micros"
        | "\u{30de}\u{30a4}\u{30af}\u{30ed}\u{79d2}" => 1e-6,
        "ns" | "nanosecond" | "nanoseconds" | "nsec" | "nanos" | "\u{30ca}\u{30ce}\u{79d2}" => 1e-9,
        "ps" | "picosecond" | "picoseconds" => 1e-12,
        _ => return None,
    })
}

fn count(f: &str) -> bool {
    !f.is_empty() && f.bytes().all(|c| c.is_ascii_digit())
}

/// The last word of a name of several: `us` of `time_us` and `timeUs`.
fn unit_word(name: &str) -> String {
    let name = name.trim();
    let lower = |s: &str| s.ends_with(|c: char| c.is_ascii_lowercase());
    let camel = ["Sec", "Ms", "Us", "Ns"]
        .iter()
        .find(|u| name.strip_suffix(**u).is_some_and(lower));
    let word = name.rsplit_once([' ', '_', '.', '-']).map(|(_, w)| w);
    camel.copied().or(word).unwrap_or_default().to_lowercase()
}

/// A CSV's bytes as text: UTF-8, or UTF-16 by its byte order mark (a spreadsheet's "Unicode text").
pub fn text(b: &[u8]) -> Cow<'_, str> {
    let of: fn([u8; 2]) -> u16 = match b {
        [0xFF, 0xFE, ..] => u16::from_le_bytes,
        [0xFE, 0xFF, ..] => u16::from_be_bytes,
        _ => return String::from_utf8_lossy(b),
    };
    let units: Vec<u16> = b[2..].as_chunks().0.iter().map(|c| of(*c)).collect();
    Cow::Owned(String::from_utf16_lossy(&units))
}

/// A file's first bytes as UTF-8's, whole lines of a UTF-16 one.
pub fn head_of(b: &[u8]) -> Cow<'_, [u8]> {
    if !b.starts_with(&[0xFF, 0xFE]) && !b.starts_with(&[0xFE, 0xFF]) {
        return Cow::Borrowed(b);
    }
    let b = &b[..b.len().min(HEAD)];
    let mut t = text(b).into_owned();
    if b.len() >= HEAD {
        t.truncate(t.rfind('\n').map_or(0, |i| i + 1));
    }
    Cow::Owned(t.into_bytes())
}

/// The number after `tInc =`.
fn t_inc(line: &str) -> Option<&str> {
    line.match_indices("tInc").find_map(|(i, w)| {
        let v = line[i + w.len()..].trim_start().strip_prefix('=')?.trim_start();
        let end = v
            .find(|c: char| !(c.is_ascii_digit() || "+-.eE".contains(c)))
            .unwrap_or(v.len());
        (end > 0).then(|| &v[..end])
    })
}

/// The samples a second a line of the head says (`Samplerate: 1 MHz`): the line has one, and what it is.
fn rate_of(line: &str) -> Option<Option<f64>> {
    let low = line.to_ascii_lowercase();
    let at = [
        "samplerate",
        "sample rate",
        "sample_rate",
        "samplingrate",
        "sampling rate",
        "sampling_rate",
    ];
    let mut at: Vec<usize> = (at.iter())
        .flat_map(|w| low.match_indices(*w).map(|(i, w)| i + w.len()))
        .collect();
    at.sort_unstable();
    at.iter().find_map(|&i| {
        let word = |s: &str| {
            s.trim_start_matches(|c: char| !(c.is_ascii_alphanumeric() || c == '.'))
                .len()
        };
        let mut v = &line[line.len() - word(&line[i..])..];
        if let Some(n) = (["hz", "sa/s", "s/s"].iter()).find(|u| v.to_ascii_lowercase().starts_with(**u)) {
            v = &v[v.len() - word(&v[n.len()..])..];
        }
        let end = v
            .find(|c: char| !(c.is_ascii_digit() || ".eE+-".contains(c)))
            .unwrap_or(v.len());
        let by = match v[end..].trim_start().chars().next() {
            Some('k' | 'K') => 1e3,
            Some('M') => 1e6,
            Some('G') => 1e9,
            _ => 1.0,
        };
        (end > 0).then(|| number(&v[..end]).filter(|r| *r != 0.0).map(|r| r * by))
    })
}

/// The numbers' rows and what the lines before them say.
#[derive(Default)]
struct Table<'l, 'a> {
    /// (line number, line): its fields read from it each time (`row`)
    rows: &'l [(usize, &'a str)],
    /// what the fields are apart by
    d: char,
    /// the fields before the numbers' own
    skip: usize,
    /// the fields of a row
    n: usize,
    names: Vec<String>,
    units: Vec<String>,
    /// the time between samples, where the head has it
    step: Option<f64>,
    /// the first column is the samples' numbers
    counted: bool,
    /// it has a column of times (or of the samples' numbers)
    timed: bool,
}

impl<'l, 'a> Table<'l, 'a> {
    fn new(lines: &'l [(usize, &'a str)], d: char) -> Self {
        let mut r = vec![];
        split(lines[lines.len() - 1].1, d, &mut r);
        // (words beside the numbers of the first rows)
        let skip = r.iter().position(|f| !f.is_empty()).unwrap_or(0);
        // the first of two rows of as many numbers
        let mut last = None;
        let first = lines.iter().position(|(_, x)| {
            split(x, d, &mut r);
            let r = r.get(skip..).unwrap_or_default();
            let numbers =
                r.first().is_some_and(|f| !f.is_empty()) && r.iter().all(|f| f.is_empty() || number(f).is_some());
            let n = numbers.then_some(r.len());
            std::mem::replace(&mut last, n) == n && n.is_some()
        });
        let Some(first) = first.map(|i| i - 1) else {
            return Self::default();
        };
        let mut t = Self {
            rows: &lines[first..],
            d,
            skip,
            timed: true,
            ..Self::default()
        };
        t.row(0, &mut r);
        t.n = r.len();
        // the lines before, and the first of the numbers' where words stand beside them
        let said: Vec<Vec<String>> = (lines[..(first + if skip > 0 { 20 } else { 0 }).min(lines.len())].iter())
            .map(|(_, x)| {
                split(x, d, &mut r);
                r.iter().map(|f| f.to_string()).collect()
            })
            .collect();
        let rate = lines[..first].iter().find_map(|(_, x)| rate_of(x).flatten());
        let mut before: Vec<Vec<String>> = (said[..first].iter().zip(lines))
            .filter(|(_, (_, x))| rate_of(x).is_none())
            .map(|(r, _)| r.get(skip..).unwrap_or_default().to_vec())
            .collect();
        // the units' line and the names'
        let values = |r: &[String]| r.iter().take(t.n).skip(1).cloned().collect::<Vec<_>>();
        if before.len() >= 2 {
            let u = values(&before[before.len() - 1]);
            if u.iter().any(|f| !f.is_empty()) && u.iter().all(|f| f.is_empty() || unit(&bare(f)).is_some()) {
                t.units = before.pop().unwrap_or_default();
            }
        }
        if let Some(r) = before.pop()
            && (r.len() >= t.n.max(2) || r.len() == t.n && rate.is_some() && !r[0].contains(':'))
            && r.iter().take(t.n).any(|f| number(f).is_none())
        {
            t.names = r;
        }
        // (a data frame's own numbers of the rows)
        if t.names.len() == t.n && t.n > 2 && t.rows_numbered() {
            t.skip += 1;
            t.names.remove(0);
            t.units.drain(..t.units.len().min(1));
            t.n -= 1;
        }
        // the time between samples
        for (j, f) in t.names.iter().enumerate().skip(t.n) {
            if f.to_lowercase() == "increment"
                && let Some(u) = t.units.get(j)
            {
                t.step = number(u);
            }
        }
        t.counted = t.step.is_some();
        if t.step.is_none()
            && let Some(x) = lines[..first].iter().find_map(|&(_, x)| t_inc(x))
        {
            t.step = number(x);
            let head = t.names.first().map(|n| n.to_lowercase()).unwrap_or_default();
            t.timed = ["time", "x", "second"].iter().any(|w| head.starts_with(w));
        }
        if t.step.is_none() {
            let key = |r: &[String]| {
                r.first()
                    .is_some_and(|f| INTERVALS.contains(&f.trim_end_matches(':').trim().to_lowercase().as_str()))
            };
            if let Some(r) = said.iter().find(|r| key(r)) {
                t.step = (r[1..].iter()).find_map(|f| number(f.rsplit(':').next().unwrap_or("").trim()));
                t.timed = t.n > 1;
            }
        }
        if let (None, Some(rate)) = (t.step, rate) {
            t.step = Some(1.0 / rate);
            let at = t.firsts();
            let name = t.names.first().map(|n| n.trim().to_lowercase()).unwrap_or_default();
            t.counted = COUNTS.contains(&name.as_str());
            let on = at.iter().any(|v| *v != 0.0 && *v != 1.0) || !at.contains(&0.0) || !at.contains(&1.0);
            t.timed = t.n > 1
                && (t.counted
                    || t.unit().is_some()
                    || on && at.is_sorted() && at.first().zip(at.last()).is_some_and(|(a, b)| a < b));
        }
        t.step = t.step.filter(|&s| s > 0.0);
        if t.names.is_empty() && skip > 0 && t.n == 2 {
            let of = said.iter().find(|r| r.len() > 1 && r[0].to_lowercase() == "source");
            if let Some(r) = of.filter(|r| !r[1].is_empty()) {
                t.names = vec![String::new(), r[1].clone()];
            }
        }
        t
    }

    /// Row `i`'s fields.
    fn row(&self, i: usize, out: &mut Vec<Cow<'a, str>>) {
        split(self.rows[i].1, self.d, out);
        out.drain(..self.skip.min(out.len()));
    }

    /// Whether every row's first field (None: it has no fields) is so.
    fn every(&self, so: impl Fn(Option<&str>) -> bool) -> bool {
        let mut r = vec![];
        (0..self.rows.len()).all(|i| {
            self.row(i, &mut r);
            so(r.first().map(|f| &**f))
        })
    }

    /// The numbers among the rows' first fields.
    fn firsts(&self) -> Vec<f64> {
        let mut r = vec![];
        let of = (0..self.rows.len()).filter_map(|i| {
            self.row(i, &mut r);
            number(r.first()?)
        });
        of.collect()
    }

    /// Whether the first column numbers the rows, the times in the second.
    fn rows_numbered(&self) -> bool {
        let first = self.names[0].trim().to_lowercase();
        let name = apart(&self.names[1]).0;
        let times = ["time", "second"].iter().any(|w| name.to_lowercase().starts_with(w));
        (first.is_empty() || COUNTS.contains(&first.as_str()))
            && self.units.first().is_none_or(String::is_empty)
            && (times || seconds(&bare(name)).or(seconds(&unit_word(name))).is_some())
            && self.every(|f| f.is_some_and(count))
    }

    /// The first row's time in seconds, 0 where the file has none.
    fn start(&self) -> f64 {
        let mut r = vec![];
        self.row(0, &mut r);
        let first = r.first().and_then(|f| number(f)).unwrap_or(0.0);
        let head = (self.names.iter()).position(|n| n.to_lowercase() == "start");
        match self.step {
            Some(step) if self.counted => {
                let from = head.and_then(|j| number(self.units.get(j)?)).unwrap_or(0.0);
                from + first * step
            }
            _ if self.timed => first * self.seconds(),
            _ => 0.0,
        }
    }

    /// Whether what would be the times are a line's 0s and 1s: nothing says they are times (a name, a time between
    /// samples), and there is no other number among them.
    fn levels_first(&self) -> bool {
        let name = self.names.first().map_or("", String::as_str);
        let said = self.step.is_some()
            || (["time", "x", "second"].iter()).any(|w| name.to_lowercase().starts_with(w))
            || self.unit().is_some();
        !said && self.every(|f| f.is_none_or(|f| matches!(number(f), Some(v) if v == 0.0 || v == 1.0)))
    }

    fn ok(&self) -> bool {
        if self.n > 0 && self.timed && self.levels_first() {
            return false;
        }
        self.n >= 2 || self.n == 1 && self.step.is_some() && !self.timed
    }

    /// A value column's name, unit and what its values are times to be in it.
    fn column(&self, j: usize) -> (String, String, f64) {
        let (name, mut of) = self.names.get(j).map_or(("", String::new()), |n| {
            let (n, u) = apart(n);
            (n, u.to_string())
        });
        if let Some(u) = self.units.get(j).filter(|u| !u.is_empty()) {
            of = bare(u);
        }
        let mut name = name;
        let word = unit_word(name);
        if of.is_empty() && ["mv", "ma"].contains(&word.as_str()) {
            name = name.trim();
            name = &name[..name.len() - 3];
            of = word;
        }
        let digits = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit());
        let name = match name.strip_suffix('V') {
            Some(n) if n.strip_prefix("CH").is_some_and(digits) => n,
            _ => name,
        };
        let name = match name {
            n if n.is_empty() || n.contains('\u{fffd}') => format!("CH{}", j + !self.timed as usize),
            n if digits(n) => format!("CH{n}"),
            n => n.to_string(),
        };
        match unit(&of.to_lowercase()) {
            Some((u, by)) => (name, u.into(), by),
            None if of.is_empty() => (name, "V".into(), 1.0),
            None => (name, of, 1.0),
        }
    }

    /// The unit of the times, where the head says one.
    fn unit(&self) -> Option<f64> {
        let (name, of) = self.names.first().map_or(("", ""), |n| apart(n));
        let u = self.units.first().map_or("", String::as_str);
        let said = [bare(u), bare(of), bare(name), unit_word(name)];
        said.iter().find_map(|s| seconds(s))
    }

    /// The unit of the times.
    fn seconds(&self) -> f64 {
        self.unit().unwrap_or(1.0)
    }

    /// Whether its first column is the samples' numbers and nothing says the time between them.
    fn only_counts(&self) -> bool {
        self.timed
            && self.step.is_none()
            && (self.names.first()).is_some_and(|n| COUNTS.contains(&n.trim().to_lowercase().as_str()))
            && self.unit().is_none()
            && self.every(|f| f.is_none_or(count))
    }
}

/// A text's lines that are not empty, each with its number. `whole`: to the end, else cut in the middle of the last.
fn lines_of(text: &str, whole: bool) -> Vec<(usize, &str)> {
    let text = match whole {
        true => text,
        false => text.rsplit_once('\n').map_or("", |x| x.0),
    };
    (text.split('\n').enumerate())
        .map(|(k, x)| (k + 1, x.trim_end_matches('\r')))
        .filter(|(_, x)| !x.trim().is_empty())
        .collect()
}

fn table<'l, 'a>(lines: &'l [(usize, &'a str)]) -> Option<Table<'l, 'a>> {
    if lines.len() < 2 {
        return None;
    }
    let mut one = None;
    for d in ['\t', ';', ','] {
        let t = Table::new(lines, d);
        if t.ok() {
            if t.n >= 2 {
                return Some(t);
            }
            one.get_or_insert(t);
        }
    }
    one
}

/// Whether a file's first bytes are fields apart by commas, semicolons or tabs, though not such a table's.
pub fn of_other_values(bytes: &[u8]) -> bool {
    let b = &*head_of(&bytes[..bytes.len().min(HEAD)]);
    if b.iter().any(|c| *c < 32 && !b"\t\r\n".contains(c)) {
        return false;
    }
    let text = String::from_utf8_lossy(b);
    let mut lines: Vec<&str> = text.split('\n').collect();
    if b.len() >= HEAD {
        lines.pop();
    }
    lines.retain(|x| !x.trim().is_empty());
    let Some(last) = lines.last_chunk::<3>() else {
        return false;
    };
    ['\t', ';', ','].iter().any(|&d| {
        let n = last.map(|x| x.matches(d).count());
        n[0] > 0 && n[0] == n[1] && n[1] == n[2]
    })
}

/// Whether a file's first bytes (`HEAD` of them) are such a table's.
pub fn looks_like(bytes: &[u8]) -> bool {
    let b = &*head_of(&bytes[..bytes.len().min(HEAD)]);
    if b.iter().any(|c| *c < 32 && !b"\t\r\n".contains(c)) {
        return false;
    }
    let text = String::from_utf8_lossy(b);
    let lines = lines_of(text.strip_prefix('\u{feff}').unwrap_or(&text), b.len() < HEAD);
    let Some(t) = table(&lines) else {
        return false;
    };
    let at = t.firsts();
    !t.timed || at.is_sorted() && at[0] < at[at.len() - 1]
}

/// The worth of the last digit each time is written with: of those with an exponent each its own, of the others the
/// finest (zeros at the end may be left out).
pub(crate) fn quanta<S: AsRef<str>>(texts: &[S]) -> Vec<f64> {
    let each: Vec<(bool, i32)> = texts
        .iter()
        .map(|s| {
            let s = s.as_ref();
            let (m, e) = s.split_once(['e', 'E']).unwrap_or((s, ""));
            let part = m.split_once('.').map_or(0, |(_, p)| p.len() as i32);
            (!e.is_empty(), e.parse::<i32>().unwrap_or(0) - part)
        })
        .collect();
    let plain = each.iter().filter(|x| !x.0).map(|x| x.1).min().unwrap_or(0);
    each.iter()
        .map(|&(own, q)| 10f64.powi(if own { q } else { plain }))
        .collect()
}

/// The roundest rate within `off` of `rate` (a share of it): of the fewest digits, itself or its period.
pub(crate) fn round_rate(rate: f64, off: f64) -> (i64, i64) {
    for k in 0..12usize {
        for (x, up) in [(rate, false), (1.0 / rate, true)] {
            let s = format!("{x:.k$e}");
            let of: f64 = s.parse().unwrap_or(0.0);
            if (of / x - 1.0).abs() > off {
                continue;
            }
            let (m, e) = s.split_once('e').unwrap_or((&s, "0"));
            let m: i128 = m.replace('.', "").parse().unwrap_or(0);
            let e = e.parse::<i32>().unwrap_or(0) - k as i32;
            let Some(p) = 10i128.checked_pow(e.unsigned_abs()) else {
                continue;
            };
            let (n, d) = if e < 0 { (m, p) } else { (m.saturating_mul(p), 1) };
            let f = if up { reduced(d, n) } else { reduced(n, d) };
            if f.0 > 0 && f.1 > 0 {
                return f;
            }
        }
    }
    reduced(((rate * 1000.0 + 0.5).floor() as i128).max(1), 1000)
}

/// Such a table's value columns at its rows' ticks.
pub struct Read<'a> {
    /// each column's name and unit
    pub heads: Vec<(String, String)>,
    pub cols: Cells<'a>,
    /// from 0
    pub ticks: Vec<i64>,
    pub tick_hz: (i64, i64),
    /// the first row's time as the file has it, in seconds (0 where it has none)
    pub start: f64,
}

/// The table read; None: the text is none.
pub fn read(text: &str) -> Result<Option<Read<'_>>, String> {
    let lines = lines_of(text, true);
    let Some(t) = table(&lines) else {
        return Ok(None);
    };
    let from = t.timed as usize;
    let of: Vec<_> = (from..t.n).map(|j| t.column(j)).collect();
    let mut cols = Cells::new(of.len(), t.rows.len());
    let mut texts = Vec::with_capacity(if from > 0 { t.rows.len() } else { 0 });
    let mut r = vec![];
    for (i, (at, _)) in t.rows.iter().enumerate() {
        t.row(i, &mut r);
        if r.len() != t.n {
            return Err(format!(
                "line {at}: {} fields, the first numbers' line has {}",
                r.len(),
                t.n
            ));
        }
        if let Some(f) = r.iter().find(|f| !f.is_empty() && number(f).is_none()) {
            return Err(format!("line {at}: {f} is no number"));
        }
        if r[0].is_empty() {
            return Err(format!("line {at}: its first field is empty"));
        }
        let mut row = r.drain(..);
        texts.extend(row.by_ref().take(from));
        cols.extend(
            row.zip(&of)
                .map(|(f, (_, _, by))| match (*by != 1.0).then(|| number(&f)).flatten() {
                    Some(v) => Cow::Owned(repr_f64(v * by)),
                    None => f,
                }),
        );
    }
    if t.only_counts() {
        return Err(format!(
            "its first column ({}) is the samples' numbers, not times, and nothing says the rate: write times there, \
             in seconds or with their unit in its name (time_us)",
            t.names[0]
        ));
    }
    let n = t.rows.len();
    let each = || (0..n as i64).collect::<Vec<_>>();
    let (ticks, tick_hz) = match t.step {
        Some(step) if !t.timed => (each(), round_rate(1.0 / step, 1e-9)),
        _ => {
            let unit = t.step.filter(|_| t.counted).unwrap_or_else(|| t.seconds());
            let x: Vec<f64> = texts.iter().filter_map(|s| number(s)).collect();
            if let Some(i) = (1..n).find(|&i| x[i] < x[i - 1]) {
                return Err(format!(
                    "line {}: time {} before the row before's",
                    t.rows[i].0, texts[i]
                ));
            }
            let span = x[n - 1] - x[0];
            if span <= 0.0 {
                return Err("its times do not go forward: no tick rate".into());
            }
            let q = quanta(&texts);
            let (dt, ends) = (span / (n - 1) as f64, q[0].max(q[n - 1]));
            if (0..n).all(|i| (x[i] - x[0] - i as f64 * dt).abs() <= q[i] + ends + 1e-9 * span) {
                let mut off = 1e-9 + if t.counted { 0.0 } else { 2.0 * ends / span };
                let mut rate = 1.0 / (dt * unit);
                if let Some(s) = t.step.filter(|s| !t.counted && (s * rate - 1.0).abs() <= off + 1e-6) {
                    (rate, off) = (1.0 / s, 1e-9);
                }
                (each(), round_rate(rate, off))
            } else {
                let ns: Vec<i64> = x
                    .iter()
                    .map(|v| ((v - x[0]) * unit * 1e9 + 0.5).floor() as i64)
                    .collect();
                if let Some(i) = (1..n).find(|&i| ns[i] <= ns[i - 1]) {
                    return Err(format!(
                        "line {}: its time is the row before's to the nanosecond",
                        t.rows[i].0
                    ));
                }
                let g = ns.iter().fold(0i128, |g, &v| gcd(g, v as i128)).max(1) as i64;
                (ns.iter().map(|v| v / g).collect(), reduced(1_000_000_000, g as i128))
            }
        }
    };
    Ok(Some(Read {
        heads: of.into_iter().map(|(name, unit, _)| (name, unit)).collect(),
        cols,
        ticks,
        tick_hz,
        start: t.start(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read_of(text: &str) -> Read<'_> {
        assert!(looks_like(text.as_bytes()), "{text}");
        read(text).unwrap().unwrap()
    }

    #[test]
    fn what_oscilloscopes_save() {
        let v = [0.5, 3.25, 3.0, 0.25];
        let rows = |f: &dyn Fn(usize, f64) -> String| v.iter().enumerate().map(|(k, &x)| f(k, x)).collect::<String>();
        for text in [
            "x-axis,1\nsecond,Volt\n".to_string() + &rows(&|k, x| format!("{:.6e},{x}\n", k as f64 * 4e-7 - 1e-6)),
            "X,CH1,Start,Increment,\nSequence,Volt,-1.0e-03,4.0e-07\n".to_string()
                + &rows(&|k, x| format!("{k},{x},\n")),
            "CH1V,t0 =-1.25e-03, tInc = 4.0e-07,\n".to_string() + &rows(&|_, x| format!("{x},,\n")),
            "Time,CH1\n(us),(mV)\n\n".to_string()
                + &rows(&|k, x| format!("{:.1},{}\n", k as f64 * 0.4 - 1.0, x * 1000.0)),
            "Zeit (ms);CH1 (V)\r\n".to_string()
                + &rows(&|k, x| format!("{:.4};{x}\r\n", k as f64 * 4e-4).replace('.', ",")),
            "Record Length,4,,-1.0e-06,0.5\nSample Interval,4.0e-07,s,-6.0e-07,3.25\n,,,-2.0e-07,3\n,,,2.0e-07,0.25\n"
                .into(),
        ] {
            let r = read_of(&text);
            assert_eq!(r.heads, [("CH1".to_string(), "V".to_string())], "{text}");
            assert_eq!((r.tick_hz, r.ticks.len()), ((2_500_000, 1), 4), "{text}");
            let got: Vec<f64> = r.cols.col(0).map(|c| c.parse().unwrap()).collect();
            assert_eq!(got, v, "{text}");
        }
    }

    #[test]
    fn times_not_evenly_apart_and_what_is_no_table() {
        let r = read_of("Time,SCL\n0,1\n0.000010,0\n0.000013,1\n0.000020,0\n");
        assert_eq!((r.tick_hz, r.ticks), ((1_000_000, 1), vec![0, 10, 13, 20]));
        for text in [
            "a,b\nhello,1\n",
            "3,1\n2,5\n9,1\n",
            "0.5\n0.6\n",
            "1,2\n",
            "",
            "x\n1;2;3\n",
            "0,1\n0,2\n",
        ] {
            assert!(!looks_like(text.as_bytes()), "{text}");
        }
        let e = read("Time,V\n0,1.5\n0.1,2.5\n0.2,x\n").err().unwrap();
        assert_eq!(e, "line 4: x is no number");
    }

    #[test]
    fn a_number_is_written_so() {
        for (s, v) in [
            ("-1.5e-3", Some(-1.5e-3)),
            (".5", Some(0.5)),
            ("+3.", Some(3.0)),
            ("inf", None),
        ] {
            assert_eq!(number(s), v, "{s}");
        }
        for s in ["", "+", ".", "1e", "1_0", "0x1", "1,5", "1e+", "--1", "1.2.3"] {
            assert_eq!(number(s), None, "{s}");
        }
    }
}
