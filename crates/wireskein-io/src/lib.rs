//! WireSkein's capture files read in plain Rust (docs/wireskein-format.md; Python's `_fileformat.py`,
//! `_engine/fileio.py`, `_engine/srio.py`, `_engine/vcdio.py`): a WireSkein file (`.wireskein`), a sigrok session
//! (`.sr`) or a VCD, told apart by content (§2.3), read as its parts' logic lines - each line's level before the part
//! and the ticks it changes at, what the core reads.
//!
//! A WireSkein file's channels: `bits`, `events` (a line kept as its changes; at a step of 2 or more read at that
//! step where no quantum hides a change), the reductions `any_high` / `any_low` (each interval a sample at its first
//! tick) and `change_latch` (as events), analog left out (named), an encoding this reader does not know left out and
//! named (never read as another). Parts of a timeline that follow on without a gap are joined into one stretch of
//! time, as `fileio.load_runs` does. Kept apart from the core: the zip reader is this crate's dependency, not the
//! core's.
//!
//! The readers' pair (`write`): a capture written as a WireSkein file, a sigrok session or a VCD, as Python writes
//! it. JSON as Python holds it (`j`: dicts in their keys' order) and numbers as Python writes them (`pyfmt`), shared
//! by the crates that answer as Python does.

pub mod alignment;
pub mod attach;
pub mod csv;
pub mod j;
pub mod joined;
pub mod markers;
pub mod mathexpr;
pub mod pyfmt;
pub mod sound;
pub mod sr;
pub mod stream;
pub mod table;
pub mod vcd;
pub mod waves;
pub mod write;
pub mod wsk;

/// A zip's entry names, in its order. A name the zip crate cannot read as text is left out: it is no name a
/// WireSkein file or a sigrok session uses, and readers pass over names they do not know (wireskein-format §2.3).
pub fn zip_names<R: std::io::Read + std::io::Seek>(z: &zip::ZipArchive<R>) -> Vec<String> {
    z.file_names().filter_map(|n| n.ok().map(|n| n.into_owned())).collect()
}

use serde_json::{Map, Value};
use std::path::Path;

/// A logic line of a part: its level before tick 0 (its first sample's), the ticks it changes at, its step.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub name: String,
    pub initial: u8,
    pub edges: Vec<i64>,
    pub step: i64,
    /// the tick of its first sample
    pub phase: i64,
    /// a reduced line (wireskein-format §4.5): "any_high", "any_low" or "change_latch"
    pub reduction: Option<String>,
    /// how it was taken (pin, ...: wireskein-format §3.1.1)
    pub acquisition: Map<String, Value>,
}

/// A line kept as its changes at a step of 2 or more (an `events` or `change_latch` channel, Python's EventTrace):
/// quantum k is ticks [phase + k * step, phase + (k + 1) * step); in each quantum listed the line changed counts[i]
/// times (127: at least; change_latch: 1 an odd number, 2 an even one) and ended at levels[i].
#[derive(Debug, Clone, PartialEq)]
pub struct Events {
    pub name: String,
    pub step: i64,
    pub phase: i64,
    /// quanta covered
    pub n: i64,
    pub start_level: u8,
    pub quanta: Vec<i64>,
    pub levels: Vec<u8>,
    pub counts: Vec<u8>,
    /// "change_latch" for a reduced line
    pub reduction: Option<String>,
    pub acquisition: Map<String, Value>,
}

/// An analog channel of a WireSkein file (wireskein-format §4.2, §4.3): sample k at tick t0_ticks + k * tick_hz /
/// rate_hz; raw integers ("analog": volts are (raw - zero) * scale_nv * 1e-9 when both are known) or volts
/// ("analog-f32").
#[derive(Debug, Clone, PartialEq)]
pub struct Analog {
    pub name: String,
    pub encoding: String,
    /// samples a second, exact
    pub rate_hz: (i64, i64),
    /// the tick of the first sample, exact
    pub t0_ticks: (i64, i64),
    pub width: i64,
    pub value_bits: Option<i64>,
    pub zero: Option<f64>,
    pub scale_nv: Option<f64>,
    pub unit: String,
    /// the raw integers, or volts
    pub values: Vec<f64>,
    pub acquisition: Map<String, Value>,
}

impl Analog {
    /// The samples in volts, or None without a conversion.
    pub fn volts(&self) -> Option<Vec<f64>> {
        if self.encoding == "analog-f32" {
            return Some(self.values.clone());
        }
        let (z, s) = (self.zero?, self.scale_nv?);
        Some(self.values.iter().map(|v| (v - z) * s * 1e-9).collect())
    }
}

impl Events {
    /// Quanta holding more than one change.
    pub fn hidden(&self) -> usize {
        self.counts.iter().filter(|&&c| c > 1).count()
    }
}

/// A part (or a run of parts read as one): its ticks, where it starts, its lines, what it left out.
#[derive(Debug, Clone)]
pub struct Part {
    /// its number (of a run: its first part's)
    pub part: usize,
    /// a run of parts joined: its first and last part
    pub parts: Option<(usize, usize)>,
    pub ticks: i64,
    pub tick0: Option<i64>,
    /// the capture's and the part's meta together
    pub meta: Map<String, Value>,
    pub lines: Vec<Line>,
    /// the lines kept as changes at a step of 2 or more (also in `lines` where no quantum hides a change); none in
    /// a run of parts joined
    pub events: Vec<Events>,
    /// the analog channels (also named in `skipped`, as channels not read as logic)
    pub analog: Vec<Analog>,
    /// channels not read as logic: [{"name", "encoding"}] (analog, an unknown encoding, events hiding changes)
    pub skipped: Vec<Value>,
}

/// What kind of file it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    WireSkein,
    Sr,
    Vcd,
    /// the lines as CSV (`csv::lines_csv`'s form)
    Csv,
    /// a channel as an oscilloscope or Logic 2 saves it (`waves`): Tektronix's `.isf`, LeCroy's `.trc`, `.bin`
    Isf,
    Trc,
    Saleae,
    /// a Keysight's, a RIGOL's or a Siglent's `.bin`: every channel of the oscilloscope
    Bin,
}

/// A capture: its tick (exact, numerator and denominator), whether it is complete, its parts.
#[derive(Debug, Clone)]
pub struct Capture {
    pub kind: Kind,
    pub tick_hz: (i64, i64),
    pub id: Option<String>,
    pub complete: bool,
    pub lost: Vec<Value>,
    pub layout: String,
    /// the parts in the file
    pub n_parts: usize,
    pub meta: Map<String, Value>,
    /// the parts as read (runs of parts joined)
    pub parts: Vec<Part>,
}

impl Capture {
    /// Ticks a second.
    pub fn rate(&self) -> f64 {
        self.tick_hz.0 as f64 / self.tick_hz.1 as f64
    }
}

/// What a file is, by its content (§2.3).
pub fn sniff(bytes: &[u8]) -> Option<Kind> {
    if bytes.starts_with(b"PK\x03\x04") {
        let names = wsk::names(bytes).ok()?;
        if names.iter().any(|n| n == wsk::IDENT) {
            let id = wsk::entry(bytes, wsk::IDENT).ok()?;
            let v: Value = serde_json::from_slice(&id).ok()?;
            if v["format"].as_str().is_some_and(|f| f.starts_with("wireskein/")) {
                return Some(Kind::WireSkein);
            }
        }
        return (names.iter().any(|n| n == "version") && names.iter().any(|n| n == "metadata")).then_some(Kind::Sr);
    }
    if let Some(k) = waves::kind_of(bytes) {
        return Some(k);
    }
    if csv::looks_like(bytes) {
        return Some(Kind::Csv);
    }
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(4096)]);
    let t = head.trim_start();
    ["$date", "$version", "$timescale", "$comment", "$scope", "$var"]
        .iter()
        .any(|k| t.starts_with(k) && !t[k.len()..].starts_with(|c: char| c.is_alphanumeric() || c == '_'))
        .then_some(Kind::Vcd)
}

/// A capture file's bytes read.
pub fn read_bytes(bytes: &[u8]) -> Result<Capture, String> {
    match sniff(bytes) {
        Some(Kind::WireSkein) => wsk::read(bytes),
        Some(Kind::Sr) => sr::read(bytes),
        Some(Kind::Vcd) => vcd::read(&String::from_utf8_lossy(bytes)),
        Some(Kind::Csv) => csv::read(&table::text(bytes)),
        Some(Kind::Isf | Kind::Trc | Kind::Saleae | Kind::Bin) => waves::read(bytes),
        None => Err(not_read(bytes).unwrap_or(NotRead::Other).to_string()),
    }
}

/// Why a file is none this reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotRead {
    /// not there
    Missing,
    Forbidden,
    Directory,
    Empty,
    /// a zip whose list of entries (at its end) is not there: a download that did not finish
    Cut,
    /// a table (a CSV) not of times and values
    Table,
    /// another kind of file
    Other,
    /// what the system said
    Disk(String),
}

impl std::fmt::Display for NotRead {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(match self {
            NotRead::Missing => "no such file",
            NotRead::Forbidden => "not allowed to read it",
            NotRead::Directory => "a directory, not a file",
            NotRead::Empty => "an empty file",
            NotRead::Cut => {
                "a WireSkein file or a .sr cut short or damaged (a zip whose list of entries cannot be read)"
            }
            NotRead::Table => {
                "a table, but not one of times and values: its first column is the times (in seconds, or with their \
                 unit in its name, as time_us), going forward, and each column after it a line's values, in numbers"
            }
            NotRead::Other => {
                "not a WireSkein file, a sigrok session (.sr), a VCD, a CSV of times and values, nor a wave as an \
                 oscilloscope or Logic 2 saves it (.isf, .trc, .bin)"
            }
            NotRead::Disk(e) => e,
        })
    }
}

/// Why these bytes are no file this reads; None: they are one (`sniff`), whatever may be wrong inside it.
pub fn not_read(bytes: &[u8]) -> Option<NotRead> {
    match () {
        _ if sniff(bytes).is_some() => None,
        _ if bytes.is_empty() => Some(NotRead::Empty),
        _ if bytes.starts_with(b"PK\x03\x04") && wsk::names(bytes).is_err() => Some(NotRead::Cut),
        _ if table::of_other_values(bytes) => Some(NotRead::Table),
        _ => Some(NotRead::Other),
    }
}

/// The same for a file on disk, which may not be there at all.
pub fn not_read_at(path: &Path) -> Option<NotRead> {
    use std::io::{ErrorKind, Read};
    if path.is_dir() {
        return Some(NotRead::Directory);
    }
    let mut head = vec![];
    match std::fs::File::open(path).and_then(|f| f.take(4096).read_to_end(&mut head)) {
        Ok(_) => match () {
            _ if sniff_path(path).is_some() => None,
            _ if head.is_empty() => Some(NotRead::Empty),
            _ if head.starts_with(b"PK\x03\x04")
                && !std::fs::File::open(path).is_ok_and(|f| zip::ZipArchive::new(f).is_ok()) =>
            {
                Some(NotRead::Cut)
            }
            _ if table::of_other_values(&head) => Some(NotRead::Table),
            _ => Some(NotRead::Other),
        },
        Err(e) if e.kind() == ErrorKind::NotFound => Some(NotRead::Missing),
        Err(e) if e.kind() == ErrorKind::PermissionDenied => Some(NotRead::Forbidden),
        Err(e) => Some(NotRead::Disk(e.to_string())),
    }
}

/// What a file on disk is, by its content (its zip directory read, not the whole file).
pub fn sniff_path(path: &Path) -> Option<Kind> {
    use std::io::Read;
    let mut head = vec![0u8; 4096];
    let mut f = std::fs::File::open(path).ok()?;
    let k = f.read(&mut head).ok()?;
    head.truncate(k);
    if !head.starts_with(b"PK\x03\x04") {
        return sniff(&head);
    }
    let mut z = zip::ZipArchive::new(std::fs::File::open(path).ok()?).ok()?;
    let names: Vec<String> = zip_names(&z);
    if names.iter().any(|n| n == wsk::IDENT) {
        let mut s = String::new();
        z.by_name(wsk::IDENT).ok()?.read_to_string(&mut s).ok()?;
        let v: Value = serde_json::from_str(&s).ok()?;
        if v["format"].as_str().is_some_and(|f| f.starts_with("wireskein/")) {
            return Some(Kind::WireSkein);
        }
    }
    (names.iter().any(|n| n == "version") && names.iter().any(|n| n == "metadata")).then_some(Kind::Sr)
}

/// A capture file read (a zip from the disk as its entries are needed, not loaded whole).
pub fn read(path: &Path) -> Result<Capture, String> {
    let at = |e: String| format!("{}: {e}", path.display());
    let file = || std::fs::File::open(path).map_err(|e| at(e.to_string()));
    match sniff_path(path) {
        Some(Kind::WireSkein) => wsk::read_from(file()?).map_err(at),
        Some(Kind::Sr) => sr::read_from(file()?).map_err(at),
        Some(Kind::Vcd) => {
            let t = std::fs::read(path).map_err(|e| at(e.to_string()))?;
            vcd::read(&String::from_utf8_lossy(&t)).map_err(at)
        }
        Some(Kind::Csv) => {
            let t = std::fs::read(path).map_err(|e| at(e.to_string()))?;
            csv::read(&table::text(&t)).map_err(at)
        }
        Some(Kind::Isf | Kind::Trc | Kind::Saleae | Kind::Bin) => {
            let t = std::fs::read(path).map_err(|e| at(e.to_string()))?;
            waves::read(&t).map_err(at)
        }
        None => Err(at(not_known(path))),
    }
}

/// Why a file is none `sniff_path` knows, in words, and what to do (Python's `_fileformat.not_known`).
pub fn not_known(path: &Path) -> String {
    match not_read_at(path).unwrap_or(NotRead::Other) {
        NotRead::Other => format!(
            "{} (another format: convert it to a WireSkein file with wireskein.capture)",
            NotRead::Other
        ),
        why => why.to_string(),
    }
}

/// ", did you mean X?" of the choice nearest a word mistyped (two letters apart at most, and half its letters right or
/// the same ones in another order); "" when none is near.
pub fn meant(word: &str, choices: &[&str]) -> String {
    let apart = |to: &str| {
        let to: Vec<char> = to.chars().collect();
        let mut row: Vec<usize> = (0..=to.len()).collect();
        for (i, x) in word.chars().enumerate() {
            let mut last = std::mem::replace(&mut row[0], i + 1);
            for (j, y) in to.iter().enumerate() {
                let new = (row[j + 1] + 1).min(row[j] + 1).min(last + usize::from(x != *y));
                last = std::mem::replace(&mut row[j + 1], new);
            }
        }
        row[to.len()]
    };
    let letters = |w: &str| {
        let mut all: Vec<char> = w.chars().collect();
        all.sort_unstable();
        all
    };
    choices
        .iter()
        .map(|c| (apart(c), *c))
        .filter(|(d, c)| {
            *d <= 2 && (2 * d <= word.chars().count().max(c.chars().count()) || letters(word) == letters(c))
        })
        .min()
        .map_or(String::new(), |(_, c)| format!(", did you mean {c}?"))
}

/// A part asked for that a recording has not, with those it has (Python's `given.no_part`).
pub fn no_part(k: usize, n: usize) -> String {
    match n {
        1 => format!("no part {k} (its parts: 0)"),
        _ => format!("no part {k} (its parts: 0 to {})", n.saturating_sub(1)),
    }
}

/// Names asked for that are not in a recording, with those that are (Python's `given.not_there`).
pub fn not_there(what: &str, miss: &[&str], there: &[&str]) -> String {
    // (an analog line read as logic is there twice)
    let mut each: Vec<&str> = vec![];
    for x in there {
        if !each.contains(x) {
            each.push(x);
        }
    }
    format!(
        "{what} not in the capture: {} (those there are: {})",
        miss.join(", "),
        each.join(", ")
    )
}

/// A capture file read with a WireSkein file's parts each on its own (none joined: Python's `fileio.load_parts`), or
/// only part `only` of it; a .sr or a VCD (one part) as `read` reads it.
pub fn read_parts(path: &Path, only: Option<usize>) -> Result<Capture, String> {
    if sniff_path(path) != Some(Kind::WireSkein) {
        let mut cap = read(path)?;
        cap.parts.retain(|p| only.is_none_or(|k| p.part == k));
        return Ok(cap);
    }
    let at = |e: String| format!("{}: {e}", path.display());
    let f = std::fs::File::open(path).map_err(|e| at(e.to_string()))?;
    wsk::read_parts_from(f, only).map_err(at)
}

/// (level at the first sample, the ticks of the changes) of samples at ticks phase + k * step.
pub fn dense_edges(samples: impl IntoIterator<Item = u8>, step: i64, phase: i64) -> (u8, Vec<i64>) {
    let mut it = samples.into_iter();
    let Some(first) = it.next() else {
        return (0, vec![]);
    };
    let (mut last, mut out) = (first, vec![]);
    for (k, v) in it.enumerate() {
        if v != last {
            out.push(phase + (k as i64 + 1) * step);
            last = v;
        }
    }
    (first, out)
}

/// `dense_edges` of n samples packed a bit each (sample k at bit k % 8 of byte k / 8; bytes past the data read as
/// 0), with no sample list made (`flips`).
pub fn packed_edges(data: &[u8], n: usize, step: i64, phase: i64) -> (u8, Vec<i64>) {
    if n == 0 {
        return (0, vec![]);
    }
    let first = data.first().map_or(0, |b| b & 1);
    let (mut level, mut out) = (first, vec![]);
    let there = n.min(8 * data.len());
    flips(data, there, &mut level, |k| out.push(phase + k as i64 * step));
    // (past the data the line is 0: its last change is at the first sample there)
    if there < n && level == 1 {
        out.push(phase + there as i64 * step);
    }
    (first, out)
}

/// The samples of `data`'s first n (packed as `packed_edges` has them, n of them there) that differ from the one
/// before, the first from `level`, which is the last one's after: 64 at a time, a stretch without a change passed over.
pub(crate) fn flips(data: &[u8], n: usize, level: &mut u8, mut at: impl FnMut(usize)) {
    let data = &data[..n.div_ceil(8)];
    let mut from = 0;
    while from < data.len() {
        // (512 samples as the one before: most of a line that hardly changes)
        if let Some(block) = data[from..].first_chunk::<64>() {
            let still = (*level as u64).wrapping_neg();
            let of = block.as_chunks::<8>().0.iter();
            if of.fold(0, |d, c| d | (u64::from_le_bytes(*c) ^ still)) == 0 {
                from += 64;
                continue;
            }
        }
        let to = (from + 64).min(data.len());
        for (i, eight) in (from / 8..).zip(data[from..to].chunks(8)) {
            let w = match eight.first_chunk() {
                Some(c) => u64::from_le_bytes(*c),
                None => eight.iter().rfold(0, |w, &b| w << 8 | b as u64),
            };
            let here = (n - 64 * i).min(64);
            let mut d = w ^ (w << 1 | *level as u64);
            if here < 64 {
                d &= (1 << here) - 1;
            }
            *level = (w >> (here - 1)) as u8 & 1;
            while d != 0 {
                at(64 * i + d.trailing_zeros() as usize);
                d &= d - 1;
            }
        }
        from = to;
    }
}

/// Names as a form writes them that cannot hold any text: `safe` of each, each its own (a later one of a name
/// `NAME_2`). The form's own part keeps the names as they are (`names`, in the same order: `own_names`).
pub(crate) fn plain(names: &[&str], safe: fn(&str) -> String) -> Vec<String> {
    let mut taken = std::collections::HashSet::new();
    let each = names.iter().map(|n| {
        let n = safe(n);
        let mut own = n.clone();
        let mut k = 2;
        while !taken.insert(own.clone()) {
            own = format!("{n}_{k}");
            k += 1;
        }
        own
    });
    each.collect()
}

/// The names that WireSkein's own part of a form keeps (`extra["names"]`) in place of those the form has, in order;
/// as they are when it keeps none, or not as many.
pub(crate) fn own_names<'a>(names: impl Iterator<Item = &'a mut String>, extra: &Value) {
    let names: Vec<&mut String> = names.collect();
    let own: Vec<&str> = extra["names"]
        .as_array()
        .map_or(vec![], |v| v.iter().filter_map(|n| n.as_str()).collect());
    if own.len() == names.len() {
        for (n, own) in names.into_iter().zip(own) {
            *n = own.to_string();
        }
    }
}

/// Names made each its own: a later one of a name is `NAME (2)`, then `NAME (3)`. (A line is told by its name
/// everywhere; another tool's file may name two the same.)
pub fn distinct<'a>(names: impl Iterator<Item = &'a mut String>) {
    let mut taken = std::collections::HashSet::new();
    let mut names: Vec<&mut String> = names.collect();
    let all: std::collections::HashSet<String> = names.iter().map(|n| n.to_string()).collect();
    for n in &mut names {
        if !taken.insert(n.to_string()) {
            let free = (2..)
                .map(|k| format!("{n} ({k})"))
                .find(|x| !all.contains(x) && !taken.contains(x))
                .unwrap();
            taken.insert(free.clone());
            **n = free;
        }
    }
}

/// A fraction reduced.
pub fn fraction(n: i64, d: i64) -> (i64, i64) {
    fn gcd(a: i128, b: i128) -> i128 {
        if b == 0 { a.abs() } else { gcd(b, a % b) }
    }
    let (n, d) = (n as i128, d as i128);
    let g = gcd(n, d).max(1) * if d < 0 { -1 } else { 1 };
    // (i64::MIN over -1 alone does not fit)
    let whole = |x: i128| i64::try_from(x).unwrap_or(i64::MAX);
    (whole(n / g), whole(d / g))
}

/// A float as a fraction of denominator at most 10^9 (Python's `Fraction(x).limit_denominator(10**9)`, on the
/// float's exact value).
pub fn limit_denominator(x: f64) -> (i64, i64) {
    const MAX: i128 = 1_000_000_000;
    // the float's exact value: mantissa * 2^exp
    let bits = x.to_bits();
    let (sign, exp, man) = (
        (bits >> 63) as i128,
        ((bits >> 52) & 0x7FF) as i32,
        (bits & ((1 << 52) - 1)) as i128,
    );
    let (man, exp) = if exp == 0 {
        (man, -1074)
    } else {
        (man | (1 << 52), exp - 1075)
    };
    let s = if sign == 1 { -1 } else { 1 };
    if exp >= 0 {
        return ((s * (man << exp.min(10))) as i64, 1);
    }
    if exp < -120 {
        return (0, 1);
    }
    let (mut n, mut d) = (man, 1i128 << (-exp));
    let g = {
        let (mut a, mut b) = (n, d);
        while b != 0 {
            (a, b) = (b, a % b);
        }
        a
    };
    (n, d) = (n / g, d / g);
    if d <= MAX {
        return ((s * n) as i64, d as i64);
    }
    let den = d;
    let (mut p0, mut q0, mut p1, mut q1) = (0i128, 1i128, 1i128, 0i128);
    loop {
        let a = n / d;
        let q2 = q0 + a * q1;
        if q2 > MAX {
            break;
        }
        (p0, q0, p1, q1) = (p1, q1, p0 + a * p1, q2);
        (n, d) = (d, n - a * d);
    }
    let k = (MAX - q0) / q1;
    let (pn, pd) = if 2 * d * (q0 + k * q1) <= den {
        (p1, q1)
    } else {
        (p0 + k * p1, q0 + k * q1)
    };
    fraction((s * pn) as i64, pd as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dense_and_fractions() {
        assert_eq!(dense_edges([1, 1, 0, 0, 1], 2, 3), (1, vec![7, 11]));
        // packed: the same as the samples unpacked, over runs of whole bytes, a short last byte, missing bytes
        let mut x = 12345u64;
        let data: Vec<u8> = (0..400)
            .map(|i| {
                x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                if i % 7 < 3 { [0u8, 0xFF][i % 2] } else { (x >> 33) as u8 }
            })
            .collect();
        for n in [0, 1, 7, 8, 9, 100, 3199, 3200, 3205] {
            let unpacked = (0..n).map(|k| (data.get(k / 8).copied().unwrap_or(0) >> (k % 8)) & 1);
            assert_eq!(packed_edges(&data, n, 3, 2), dense_edges(unpacked, 3, 2), "n {n}");
        }
        // (a block at a time, the level carried over, as the whole)
        for block in [8, 72, 1000] {
            let (mut level, mut got) = (data[0] & 1, vec![]);
            for (i, bytes) in data.chunks(block / 8).enumerate() {
                flips(bytes, 8 * bytes.len(), &mut level, |k| got.push((i * block + k) as i64));
            }
            assert_eq!(got, packed_edges(&data, 3200, 1, 0).1, "a block of {block}");
        }
        assert_eq!(fraction(200_000_000, 2), (100_000_000, 1));
        assert_eq!(limit_denominator(1e8), (100_000_000, 1));
        // as Python's Fraction(x).limit_denominator(10**9)
        assert_eq!(limit_denominator(160e6 / 3.0), (7158278826666667, 134217728));
        assert_eq!(
            (limit_denominator(0.1), limit_denominator(1.0 / 3.0 * 1e-3)),
            ((1, 10), (1, 3000))
        );
        assert_eq!(sniff(b"$timescale 1 ns $end"), Some(Kind::Vcd));
        assert_eq!(sniff(b"hello"), None);
        // what is wrong with one that is none: not there, empty, cut short, or another kind of file
        let dir = std::env::temp_dir().join(format!("wireskein-known-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let said = |name: &str, bytes: Option<&[u8]>| {
            let p = dir.join(name);
            if let Some(b) = bytes {
                std::fs::write(&p, b).unwrap();
                assert!(read_bytes(b).is_err_and(|e| read(&p).is_err_and(|f| f.contains(&e))));
            }
            read(&p).unwrap_err()
        };
        assert!(said("gone.sr", None).ends_with("gone.sr: no such file"));
        assert!(said("", None).ends_with(": a directory, not a file"));
        assert!(said("empty.csv", Some(b"")).ends_with(": an empty file"));
        assert!(said("cut.sr", Some(b"PK\x03\x04\x14\0")).contains(": a WireSkein file or a .sr cut short"));
        assert!(said("hello.txt", Some(b"hello")).contains(": not a WireSkein file, a sigrok session"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
