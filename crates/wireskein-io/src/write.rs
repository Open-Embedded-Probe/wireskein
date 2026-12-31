//! Capture files written (the readers' pair; Python's `_fileformat.write` through `fileio.save`, `srio.write_sr`,
//! `vcdio.write_vcd`): a capture's parts with their logic lines, the lines kept as changes at a coarser step, the
//! analog channels, written as a WireSkein file, a sigrok session or a VCD, the same that Python writes as its readers
//! read it back.
//!
//! A WireSkein file (docs/wireskein-format.md): a line of one tick a sample as its changes (`events`) when that is
//! smaller than its bits, else as its samples (`bits`; a reduced one, `any_high` / `any_low`, as its intervals); a
//! line kept as changes at a coarser step as `events` (`change_latch` as its intervals); analog as raw integers or
//! float32 volts. The channel data deflated fast (level 1) unless its first MiB does not shrink by a tenth (stored);
//! entries carried from another file (attachments, notes) written as they are.

use crate::j::J;
use crate::{Analog, Capture, Events, Line, Part, jd};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipWriter};

/// A part's own facts (wireskein-format §3.3): in a part's meta, not the capture's.
pub const PART_META: [&str; 6] = [
    "start_ns",
    "start_uncertainty_ns",
    "start_unix_ns",
    "start_unix_uncertainty_ns",
    "trigger_tick",
    "time_base_slipped",
];
/// a fraction's numerator and denominator stay exact as JavaScript numbers (§3)
const MAX_TERM: i128 = (1 << 53) - 1;
/// a channel's data is deflated unless its first MiB does not shrink by a tenth
const TRY_BYTES: usize = 1 << 20;
/// The longest part written as a .sr, in ticks: over twenty minutes at 200 MHz.
const SR_TICKS_MAX: i64 = 1 << 38;
/// ticks per logic-1-N / analog-1-K-N file of a .sr
const SR_CHUNK: i64 = 4 << 20;

fn gcd(a: i128, b: i128) -> i128 {
    if b == 0 { a.abs() } else { gcd(b, a % b) }
}

/// ceil(n / d), d > 0.
fn ceil_div(n: i128, d: i128) -> i128 {
    n.div_euclid(d) + (n.rem_euclid(d) != 0) as i128
}

/// Python's round of a fraction n / d (d > 0): to the nearest integer, ties to even.
fn round_frac(n: i128, d: i128) -> i128 {
    let (q, r) = (n.div_euclid(d), n.rem_euclid(d));
    if 2 * r > d || (2 * r == d && q % 2 != 0) {
        q + 1
    } else {
        q
    }
}

fn terms(f: (i64, i64), what: &str) -> Result<J, String> {
    if (f.0 as i128).abs() > MAX_TERM || f.1 as i128 > MAX_TERM {
        return Err(format!(
            "{what} {}/{}: numerator and denominator must be at most 2^53 - 1",
            f.0, f.1
        ));
    }
    Ok(J::List(vec![J::Int(f.0), J::Int(f.1)]))
}

/// A JSON value in the order its keys come (serde_json's map is sorted).
pub fn j_of(v: &Value) -> J {
    match v {
        Value::Null => J::Null,
        Value::Bool(b) => J::Bool(*b),
        Value::Number(n) => n
            .as_i64()
            .map(J::Int)
            .unwrap_or_else(|| J::Float(n.as_f64().unwrap_or(f64::NAN))),
        Value::String(s) => J::Str(s.clone()),
        Value::Array(a) => J::List(a.iter().map(j_of).collect()),
        Value::Object(o) => J::Dict(o.iter().map(|(k, x)| (k.clone(), j_of(x))).collect()),
    }
}

fn obj(m: &Map<String, Value>) -> J {
    j_of(&Value::Object(m.clone()))
}

static HOST_RANDOM: std::sync::OnceLock<fn() -> u64> = std::sync::OnceLock::new();

/// The host's randomness lent to `new_id`, once, where the standard library has none: a browser's wasm, whose hasher's
/// keys are the same in every page (two captures taken in two tabs had one id).
pub fn lend_random(random: fn() -> u64) {
    let _ = HOST_RANDOM.set(random);
}

/// A new capture id (wireskein-format §3): 128 bits as 32 lowercase hex digits, from the standard library's
/// randomly keyed hasher (the time, a counter and the host's randomness, when lent, mixed in).
pub fn new_id() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    use std::sync::atomic::{AtomicU64, Ordering};
    static COUNT: AtomicU64 = AtomicU64::new(0);
    // (a browser's wasm has neither a clock nor a process id in std: they panic there; the counter and what the page
    // lends, `lend_random`)
    #[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
    let (now, pid) = (
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0),
        std::process::id(),
    );
    #[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
    let (now, pid) = (0u128, 0u32);
    let k = COUNT.fetch_add(1, Ordering::Relaxed);
    let half = |salt: u64| {
        let mut h = RandomState::new().build_hasher();
        h.write_u128(now);
        h.write_u64(k);
        h.write_u64(salt);
        h.write_u32(pid);
        if let Some(random) = HOST_RANDOM.get() {
            h.write_u64(random());
        }
        h.finish()
    };
    format!("{:016x}{:016x}", half(1), half(2))
}

/// Bits packed one a sample (sample k at bit k % 8 of byte k / 8).
fn pack(levels: impl Iterator<Item = u8>, n: usize) -> Vec<u8> {
    let mut out = vec![0u8; n.div_ceil(8)];
    for (k, v) in levels.enumerate().take(n) {
        out[k / 8] |= (v & 1) << (k % 8);
    }
    out
}

/// The level of a line at each of n samples at phase + k * step (the changes at or before each counted).
fn sample_levels(l: &Line, n: usize) -> Vec<u8> {
    let mut out = vec![0u8; n.div_ceil(8)];
    let mut j = 0usize;
    let mut k = 0usize;
    while k < n {
        let t = l.phase + k as i64 * l.step;
        while j < l.edges.len() && l.edges[j] <= t {
            j += 1;
        }
        let lv = l.initial ^ (j & 1) as u8;
        // a whole byte of samples before the next change: filled at once
        if k.is_multiple_of(8) && k + 8 <= n {
            let last = l.phase + (k as i64 + 7) * l.step;
            if j >= l.edges.len() || l.edges[j] > last {
                out[k / 8] = if lv == 1 { 0xFF } else { 0 };
                k += 8;
                continue;
            }
        }
        out[k / 8] |= lv << (k % 8);
        k += 1;
    }
    out
}

/// Events (quantum, level after, count) as the format keeps them: per event a varint of the gap from the one before,
/// then the level (bit 7) and the count (bits 0-6, 127: at least 127).
fn events_data(
    name: &str,
    quanta: &[i64],
    levels: &[u8],
    counts: &[u8],
    n: i64,
    step: i64,
    start: u8,
) -> Result<Vec<u8>, String> {
    let mut out = vec![];
    let (mut prev, mut level) = (-1i64, start);
    for ((&k, &lv), &c) in quanta.iter().zip(levels).zip(counts) {
        if !(prev < k && k < n) || lv > 1 || c < 1 || (step == 1 && c != 1) {
            return Err(format!(
                "{name}: event (quantum {k}, level {lv}, count {c}) out of order or impossible"
            ));
        }
        let c = c.min(127);
        if c < 127 && lv != level ^ (c & 1) {
            return Err(format!(
                "{name}: quantum {k} ends at {lv} after {c} changes from {level}"
            ));
        }
        let mut gap = (k - prev - 1) as u64;
        loop {
            out.push((gap & 0x7F) as u8 | if gap > 0x7F { 0x80 } else { 0 });
            gap >>= 7;
            if gap == 0 {
                break;
            }
        }
        out.push((lv << 7) | c);
        prev = k;
        level = lv;
    }
    Ok(out)
}

/// A line's bits kept on disk (a stream's, as wireskein-capture keeps them): sample i at bit i % 8 of byte i / 8 of
/// its files read end to end (each a whole number of bytes), `n` samples (bytes past the files read as 0, as
/// `packed_edges` reads past its slice). Written by [`write_wireskein_disk`] a piece at a time, neither its bits nor
/// its changes held in memory; `spend`: each file removed as soon as it is read through for the last time, so the
/// files and the record do not take their room side by side (rust plan notes §86).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BitsOnDisk {
    pub files: Vec<PathBuf>,
    pub n: u64,
    pub spend: bool,
}

/// The bytes of a line on disk read at a time.
const DISK_PIECE: usize = 1 << 20;

/// A line's files read end to end as one run of bytes (zeros past them), each removed once read through when spent.
struct Cat<'a> {
    files: &'a [PathBuf],
    i: usize,
    f: Option<std::fs::File>,
    spend: bool,
}

impl<'a> Cat<'a> {
    fn new(files: &'a [PathBuf], spend: bool) -> Cat<'a> {
        Cat {
            files,
            i: 0,
            f: None,
            spend,
        }
    }

    fn err(&self, e: std::io::Error) -> String {
        match self.files.get(self.i) {
            Some(p) => format!("{}: {e}", p.display()),
            None => e.to_string(),
        }
    }

    /// `buf` filled: the files' next bytes, zeros past their end.
    fn fill(&mut self, buf: &mut [u8]) -> Result<(), String> {
        use std::io::Read;
        let mut got = 0;
        while got < buf.len() {
            if self.f.is_none() {
                let Some(p) = self.files.get(self.i) else {
                    buf[got..].fill(0);
                    return Ok(());
                };
                self.f = Some(std::fs::File::open(p).map_err(|e| self.err(e))?);
            }
            let r = self.f.as_mut().expect("open").read(&mut buf[got..]);
            match r {
                Ok(0) => {
                    // closed before it is removed (Windows does not remove an open file)
                    self.f = None;
                    if self.spend {
                        let _ = std::fs::remove_file(&self.files[self.i]);
                    }
                    self.i += 1;
                }
                Ok(r) => got += r,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                Err(e) => return Err(self.err(e)),
            }
        }
        Ok(())
    }

    /// The files not read through removed too (when spent).
    fn end(mut self) {
        self.f = None;
        if self.spend {
            for p in &self.files[self.i.min(self.files.len())..] {
                let _ = std::fs::remove_file(p);
            }
        }
    }
}

/// The level of sample 0 of `n` samples read from `cat` (0 when there are none, as `packed_edges`), `f(k)` called
/// for each change in order (sample k differs from sample k - 1); stops early when `f` returns false.
fn each_change(cat: &mut Cat, n: u64, mut f: impl FnMut(u64) -> bool) -> Result<u8, String> {
    if n == 0 {
        return Ok(0);
    }
    let mut buf = vec![0u8; DISK_PIECE];
    let (mut at, mut first) = (0u64, 0u8);
    // the last sample before the word (None: the first word, whose sample 0 is no change)
    let mut prev: Option<u64> = None;
    while at < n {
        let bytes = (n - at).div_ceil(8).min(DISK_PIECE as u64) as usize;
        cat.fill(&mut buf[..bytes])?;
        if at == 0 {
            first = buf[0] & 1;
        }
        for (i, c) in buf[..bytes].chunks(8).enumerate() {
            let w = match <[u8; 8]>::try_from(c) {
                Ok(a) => u64::from_le_bytes(a),
                Err(_) => {
                    let mut a = [0u8; 8];
                    a[..c.len()].copy_from_slice(c);
                    u64::from_le_bytes(a)
                }
            };
            let base = at + 64 * i as u64;
            let mut d = w ^ ((w << 1) | prev.unwrap_or(w & 1));
            if n - base < 64 {
                d &= (1u64 << (n - base)) - 1;
            }
            prev = Some(w >> 63);
            while d != 0 {
                if !f(base + d.trailing_zeros() as u64) {
                    return Ok(first);
                }
                d &= d - 1;
            }
        }
        at += 8 * bytes as u64;
    }
    Ok(first)
}

/// The bytes of a varint of `x` (`events_data`).
fn varint_len(mut x: u64) -> u64 {
    let mut k = 1;
    while x > 0x7F {
        x >>= 7;
        k += 1;
    }
    k
}

/// A stored channel's data: in memory, or a line's bits on disk made into the entry as it is written.
enum Data {
    Mem(Vec<u8>),
    Disk(DiskData),
}

/// A line on disk as its entry: `n` samples (the first of them from the files, the last of those held after), as
/// its events (from `start`) or as its bits, `len` bytes.
struct DiskData {
    src: BitsOnDisk,
    n: u64,
    events: Option<u8>,
    len: u64,
}

/// One stored channel: its header entry and its data.
struct Entry {
    head: J,
    data: Data,
    /// the tick just after it (None: analog, its end from the tick)
    end: i64,
    step: i64,
    logic: bool,
}

fn with_acq(mut e: J, acq: &Map<String, Value>) -> J {
    if !acq.is_empty() {
        e.set("acquisition", obj(acq));
    }
    e
}

/// A line of one tick a sample as its changes when that is smaller than its bits (lossless either way); a slower
/// one, or a reduced one, as its samples (Python's `fileio.to_logic`).
fn logic_entry(l: &Line, n_ticks: i64, prefix: &str) -> Result<Entry, String> {
    if l.step == 1 && l.reduction.is_none() {
        let n = (n_ticks - l.phase).max(0);
        let a = l.edges.partition_point(|&x| x <= l.phase);
        let b = l.edges.partition_point(|&x| x < l.phase + n);
        let ks: Vec<i64> = l.edges[a..b.max(a)].iter().map(|&x| x - l.phase).collect();
        if ((ks.len() * 3) as i64) < n / 8 {
            let start = if n > 0 { l.initial ^ (a & 1) as u8 } else { l.initial };
            let levels: Vec<u8> = (1..=ks.len()).map(|i| start ^ (i & 1) as u8).collect();
            let data = events_data(&l.name, &ks, &levels, &vec![1; ks.len()], n, 1, start)?;
            let head = jd! {"name" => l.name.as_str(), "file" => format!("{prefix}.events"), "encoding" => "events",
            "n" => n, "step" => 1, "phase" => l.phase, "start_level" => start as i64, "events" => ks.len()};
            return Ok(Entry {
                head: with_acq(head, &l.acquisition),
                data: Data::Mem(data),
                end: l.phase + n,
                step: 1,
                logic: true,
            });
        }
    }
    let n = (n_ticks - l.phase + l.step - 1).div_euclid(l.step).max(0);
    let data = sample_levels(l, n as usize);
    let enc = l
        .reduction
        .as_deref()
        .filter(|r| matches!(*r, "any_high" | "any_low"))
        .unwrap_or("bits");
    let head = jd! {"name" => l.name.as_str(), "file" => format!("{prefix}.{enc}"), "encoding" => enc, "n" => n,
    "step" => l.step, "phase" => l.phase};
    Ok(Entry {
        head: with_acq(head, &l.acquisition),
        data: Data::Mem(data),
        end: l.phase + n * l.step,
        step: l.step,
        logic: true,
    })
}

/// The events of a line on disk kept in memory as they are counted, up to this many bytes (`count_changes`): a
/// line of few changes (a DUT's) is then read once, not twice.
const EVENTS_KEPT: u64 = 1 << 20;

/// A line on disk counted as events (`count_changes`): its level at sample 0, its changes, the events' bytes, and
/// those bytes when they are no more than EVENTS_KEPT.
struct Count {
    start: u8,
    ks: u64,
    len: u64,
    kept: Option<Vec<u8>>,
}

/// One event (a change at sample `k` after one at `prev`, to `level`) as `events_data` writes it.
fn push_event(out: &mut Vec<u8>, k: u64, prev: i64, level: u8) {
    let mut gap = (k as i64 - prev - 1) as u64;
    loop {
        out.push((gap & 0x7F) as u8 | if gap > 0x7F { 0x80 } else { 0 });
        gap >>= 7;
        if gap == 0 {
            break;
        }
    }
    out.push((level << 7) | 1);
}

/// A line on disk of a part of `n_ticks` as events, if its changes are few enough (`logic_entry`: changes * 3 <
/// n / 8), counted once through its files and stopped as soon as they come to too many (None).
fn count_changes(src: &BitsOnDisk, n_ticks: i64) -> Result<Option<Count>, String> {
    let n = n_ticks.max(0) as u64;
    let limit = n / 8;
    let (mut ks, mut len, mut prev) = (0u64, 0u64, -1i64);
    let (mut kept, mut level) = (Some(vec![]), None::<u8>);
    let start = each_change(&mut Cat::new(&src.files, false), n.min(src.n), |k| {
        ks += 1;
        if ks * 3 >= limit {
            return false;
        }
        len += varint_len((k as i64 - prev - 1) as u64) + 1;
        if len > EVENTS_KEPT {
            kept = None;
        }
        if let Some(out) = kept.as_mut() {
            // the level after the change: sample k's, the opposite of the one before it
            let lv = level.map_or(1, |l| l ^ 1);
            level = Some(lv);
            push_event(out, k, prev, lv);
        }
        prev = k as i64;
        true
    })?;
    if ks * 3 >= limit {
        return Ok(None);
    }
    // the levels were reckoned from 0: from the start level, every one the other way
    if start == 1
        && let Some(out) = kept.as_mut()
    {
        let mut i = 0;
        while i < out.len() {
            while out[i] & 0x80 != 0 {
                i += 1;
            }
            out[i + 1] ^= 0x80;
            i += 2;
        }
    }
    Ok(Some(Count { start, ks, len, kept }))
}

/// `count_changes` of each of a part's lines on disk of step 1 (by their index in `lines`), on as many threads as
/// the host's CPUs (at most 4): each line's files are read through on their own.
fn count_all(lines: &[(&Line, &BitsOnDisk)], n_ticks: i64) -> Result<Vec<Option<Count>>, String> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let todo: Vec<usize> = (0..lines.len()).filter(|&i| lines[i].0.step == 1).collect();
    type Got = Option<Result<Option<Count>, String>>;
    let got: Vec<std::sync::Mutex<Got>> = (0..lines.len()).map(|_| std::sync::Mutex::new(None)).collect();
    let next = AtomicUsize::new(0);
    let work = || {
        loop {
            let j = next.fetch_add(1, Ordering::Relaxed);
            let Some(&i) = todo.get(j) else { return };
            let r = count_changes(lines[i].1, n_ticks);
            let failed = r.is_err();
            *got[i].lock().expect("count") = Some(r);
            if failed {
                next.store(todo.len(), Ordering::Relaxed);
                return;
            }
        }
    };
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .min(4)
        .min(todo.len());
    if threads <= 1 {
        work();
    } else {
        std::thread::scope(|sc| {
            for _ in 0..threads {
                sc.spawn(work);
            }
        });
    }
    got.into_iter()
        .map(|m| m.into_inner().expect("count").unwrap_or(Ok(None)))
        .collect()
}

/// A line whose bits are on disk (`src`; the line's own initial level and changes unused) as `logic_entry` makes it
/// of them: as events when `count` (`count_changes`) found them few enough, else as bits; the entry's data made as
/// it is written (`put_disk`).
fn disk_entry(l: &Line, src: &BitsOnDisk, n_ticks: i64, prefix: &str, count: Option<Count>) -> Result<Entry, String> {
    if l.phase != 0 || l.reduction.is_some() || l.step < 1 {
        return Err(format!(
            "{}: a line on disk has phase 0, step 1 or more and no reduction",
            l.name
        ));
    }
    if l.step == 1 {
        let n = n_ticks.max(0);
        if let Some(Count { start, ks, len, kept }) = count {
            let head = jd! {"name" => l.name.as_str(), "file" => format!("{prefix}.events"), "encoding" => "events",
            "n" => n, "step" => 1, "phase" => 0, "start_level" => start as i64, "events" => ks as i64};
            let data = match kept {
                // its events in hand: its files no longer needed
                Some(events) => {
                    Cat::new(&src.files, src.spend).end();
                    Data::Mem(events)
                }
                None => Data::Disk(DiskData {
                    src: src.clone(),
                    n: n as u64,
                    events: Some(start),
                    len,
                }),
            };
            return Ok(Entry {
                head: with_acq(head, &l.acquisition),
                data,
                end: n,
                step: 1,
                logic: true,
            });
        }
    }
    let n = (n_ticks + l.step - 1).div_euclid(l.step).max(0);
    let head = jd! {"name" => l.name.as_str(), "file" => format!("{prefix}.bits"), "encoding" => "bits", "n" => n,
    "step" => l.step, "phase" => 0};
    Ok(Entry {
        head: with_acq(head, &l.acquisition),
        data: Data::Disk(DiskData {
            src: src.clone(),
            n: n as u64,
            events: None,
            len: (n as u64).div_ceil(8),
        }),
        end: n * l.step,
        step: l.step,
        logic: true,
    })
}

/// An entry's data as it is made, a piece at a time, into the zip: its first MiB kept until the entry's method is
/// chosen by it (`data_opts_of`), the rest written as it comes.
struct Put<'z, W: std::io::Write + std::io::Seek> {
    z: &'z mut ZipWriter<W>,
    name: &'z str,
    len: u64,
    head: Option<Vec<u8>>,
}

impl<W: std::io::Write + std::io::Seek> Put<'_, W> {
    fn put(&mut self, b: &[u8]) -> Result<(), String> {
        match self.head.as_mut() {
            Some(h) => {
                h.extend_from_slice(b);
                if (h.len() as u64) >= self.len.min(TRY_BYTES as u64) && !h.is_empty() {
                    self.start()?;
                }
                Ok(())
            }
            None => self.z.write_all(b).map_err(zip_err),
        }
    }

    fn start(&mut self) -> Result<(), String> {
        if let Some(h) = self.head.take() {
            self.z
                .start_file(self.name, data_opts_of(&h[..h.len().min(TRY_BYTES)], self.len))
                .map_err(zip_err)?;
            self.z.write_all(&h).map_err(zip_err)?;
        }
        Ok(())
    }
}

/// A line on disk made into its entry as it is written (as `events_data` or `sample_levels` make it of the line's
/// changes), DISK_PIECE bytes at a time; its files removed as they are read through when spent.
fn put_disk<W: std::io::Write + std::io::Seek>(z: &mut ZipWriter<W>, name: &str, d: &DiskData) -> Result<(), String> {
    let mut out = Put {
        z,
        name,
        len: d.len,
        head: Some(vec![]),
    };
    let mut cat = Cat::new(&d.src.files, d.src.spend);
    // samples from the files; past them the last one's level holds (`sample_levels`)
    let m = d.n.min(d.src.n);
    match d.events {
        Some(start) => {
            let (mut buf, mut prev, mut level) = (Vec::with_capacity(DISK_PIECE + 16), -1i64, start);
            let mut failed = None;
            each_change(&mut cat, m, |k| {
                level ^= 1;
                push_event(&mut buf, k, prev, level);
                prev = k as i64;
                if buf.len() >= DISK_PIECE {
                    if let Err(e) = out.put(&buf) {
                        failed = Some(e);
                        return false;
                    }
                    buf.clear();
                }
                true
            })?;
            if let Some(e) = failed {
                return Err(e);
            }
            out.put(&buf)?;
        }
        None => {
            let mut buf = vec![0u8; DISK_PIECE];
            let whole = m / 8;
            let mut level = 0u8;
            let mut at = 0u64;
            while at < whole {
                let k = (whole - at).min(DISK_PIECE as u64) as usize;
                cat.fill(&mut buf[..k])?;
                level = buf[k - 1] >> 7;
                out.put(&buf[..k])?;
                at += k as u64;
            }
            let total = d.n.div_ceil(8);
            let mut tail = vec![];
            if !m.is_multiple_of(8) {
                // the byte holding the files' last samples, the rest of it (to n) at the last one's level
                let mut b = [0u8];
                cat.fill(&mut b)?;
                let r = (m % 8) as u32;
                level = (b[0] >> (r - 1)) & 1;
                let mut v = b[0] & ((1u8 << r) - 1);
                for i in r..(d.n - 8 * whole).min(8) as u32 {
                    v |= level << i;
                }
                tail.push(v);
            }
            let fill = if level == 1 { 0xFF } else { 0 };
            let mut left = total - whole - tail.len() as u64;
            while left > 0 || !tail.is_empty() {
                let k = left.min(DISK_PIECE as u64) as usize;
                tail.resize(tail.len() + k, fill);
                left -= k as u64;
                if left == 0 && !d.n.is_multiple_of(8) && total > whole + !m.is_multiple_of(8) as u64 {
                    // the last byte: no samples past n
                    let last = tail.len() - 1;
                    tail[last] &= (1u8 << (d.n % 8)) - 1;
                }
                out.put(&tail)?;
                tail.clear();
            }
        }
    }
    out.start()?;
    cat.end();
    Ok(())
}

/// A line kept as its changes at a coarser step: `events`, or a `change_latch` one as its intervals (Python's
/// `fileio.to_events`).
fn events_entry(t: &Events, prefix: &str) -> Result<Entry, String> {
    let end = t.phase + t.n * t.step;
    if t.reduction.as_deref() == Some("change_latch") {
        // each interval's level: the last listed at or before it (start_level before any), bit 1 where it changed
        let n = t.n.max(0) as usize;
        let mut v = vec![0u8; n];
        let (mut level, mut j) = (t.start_level, 0usize);
        for (k, x) in v.iter_mut().enumerate() {
            let mut changed = false;
            while j < t.quanta.len() && t.quanta[j] as usize == k {
                level = t.levels[j];
                changed = true;
                j += 1;
            }
            *x = level | if changed { 2 } else { 0 };
        }
        let mut before = t.start_level;
        for (k, &x) in v.iter().enumerate() {
            if (x & 1) != before && x >> 1 == 0 {
                return Err(format!(
                    "{}: interval {k} ends at {} after {before} with its change bit 0",
                    t.name,
                    x & 1
                ));
            }
            before = x & 1;
        }
        let data = pack(v.iter().flat_map(|&x| [x & 1, x >> 1]), 2 * n);
        let head = jd! {"name" => t.name.as_str(), "file" => format!("{prefix}.change_latch"),
        "encoding" => "change_latch", "n" => t.n, "step" => t.step, "phase" => t.phase,
        "start_level" => t.start_level as i64};
        return Ok(Entry {
            head: with_acq(head, &t.acquisition),
            data: Data::Mem(data),
            end,
            step: t.step,
            logic: true,
        });
    }
    let data = events_data(&t.name, &t.quanta, &t.levels, &t.counts, t.n, t.step, t.start_level)?;
    let head = jd! {"name" => t.name.as_str(), "file" => format!("{prefix}.events"), "encoding" => "events",
    "n" => t.n, "step" => t.step, "phase" => t.phase, "start_level" => t.start_level as i64,
    "events" => t.quanta.len()};
    Ok(Entry {
        head: with_acq(head, &t.acquisition),
        data: Data::Mem(data),
        end,
        step: t.step,
        logic: true,
    })
}

fn analog_bytes(a: &Analog) -> Result<Vec<u8>, String> {
    let mut out = vec![];
    match (a.encoding.as_str(), a.width) {
        ("analog-f32", _) => a.values.iter().for_each(|&v| out.extend((v as f32).to_le_bytes())),
        ("analog", 8) => a.values.iter().for_each(|&v| out.push(v as u8)),
        ("analog", 16) => a.values.iter().for_each(|&v| out.extend((v as u16).to_le_bytes())),
        ("analog", 32) => a.values.iter().for_each(|&v| out.extend((v as u32).to_le_bytes())),
        (e, w) => {
            return Err(format!(
                "{}: encoding {e:?} of width {w}: analog, 8, 16 or 32 bits",
                a.name
            ));
        }
    }
    Ok(out)
}

/// The tick just after an analog channel's last sample (rounded up).
fn analog_end(a: &Analog, tick: (i64, i64)) -> i64 {
    // t0 + n * tick / rate = t0n / t0d + n * tick.0 * rate.1 / (tick.1 * rate.0)
    let (t0n, t0d) = (a.t0_ticks.0 as i128, a.t0_ticks.1 as i128);
    let (pn, pd) = (
        a.values.len() as i128 * tick.0 as i128 * a.rate_hz.1 as i128,
        tick.1 as i128 * a.rate_hz.0 as i128,
    );
    ceil_div(t0n * pd + pn * t0d, t0d * pd) as i64
}

fn analog_entry(a: &Analog, tick: (i64, i64), prefix: &str) -> Result<Entry, String> {
    if a.rate_hz.0 <= 0 || a.rate_hz.1 <= 0 {
        return Err(format!("{}: rate_hz must be > 0", a.name));
    }
    let f32 = a.encoding == "analog-f32";
    let mut head = jd! {"name" => a.name.as_str(), "file" => format!("{prefix}.{}", if f32 { "f32" } else { "raw" }),
    "encoding" => a.encoding.as_str(), "n" => a.values.len(), "rate_hz" => terms(a.rate_hz, &format!("{} rate_hz", a.name))?,
    "t0_ticks" => terms(a.t0_ticks, &format!("{} t0_ticks", a.name))?};
    if !f32 {
        head.set("width", a.width);
        if let Some(v) = a.value_bits {
            head.set("value_bits", v);
        }
        if let Some(v) = a.zero {
            head.set("zero", v);
        }
        if let Some(v) = a.scale_nv {
            head.set("scale_nv", v);
        }
    }
    if a.unit != "V" {
        head.set("unit", a.unit.as_str());
    }
    Ok(Entry {
        head: with_acq(head, &a.acquisition),
        data: Data::Mem(analog_bytes(a)?),
        end: analog_end(a, tick),
        step: 1,
        logic: false,
    })
}

fn opts(method: CompressionMethod, level: Option<i64>, large: bool) -> SimpleFileOptions {
    SimpleFileOptions::default()
        .compression_method(method)
        .compression_level(level)
        .last_modified_time(DateTime::default())
        .large_file(large)
}

/// deflate, or stored for data that does not shrink (a noisy or floating line: deflating it takes long and saves
/// nothing). Level 2: zip 9's deflate is zlib-rs, whose level 1 is its quick method (a counter's lines twice the size
/// of miniz's level 1); at 2, the 12 largest files of tests/data come to 70 % of zip 2's level 1, in less time.
fn data_opts(data: &[u8]) -> SimpleFileOptions {
    data_opts_of(&data[..data.len().min(TRY_BYTES)], data.len() as u64)
}

/// The same of data of `len` bytes that begins with `head` (its first TRY_BYTES, or all of it).
fn data_opts_of(head: &[u8], len: u64) -> SimpleFileOptions {
    let large = len >= 1 << 31;
    if len < TRY_BYTES as u64 {
        return opts(CompressionMethod::Deflated, Some(2), large);
    }
    let mut e = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::new(2));
    let _ = e.write_all(&head[..TRY_BYTES]);
    let got = e.finish().map(|v| v.len()).unwrap_or(0);
    if got as f64 > 0.9 * TRY_BYTES as f64 {
        opts(CompressionMethod::Stored, None, large)
    } else {
        opts(CompressionMethod::Deflated, Some(2), large)
    }
}

/// A file written beside `path` and put in its place once it is whole: a disk that fills up, or a capture that cannot
/// be written that way, leaves the file that was there. `write` is given where to write.
pub(crate) fn whole_or_not(path: &Path, write: impl FnOnce(&Path) -> Result<(), String>) -> Result<(), String> {
    // (through a link: the file it leads to)
    let at = match path.is_symlink() {
        true => std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf()),
        false => path.to_path_buf(),
    };
    let device = std::fs::metadata(&at).is_ok_and(|m| !m.is_file());
    let name = at.file_name().map(|n| n.to_string_lossy().into_owned());
    let (Some(name), false) = (name, device) else {
        return write(path);
    };
    let part = at.with_file_name(format!(".{name}.{}.part", std::process::id()));
    // (a folder that takes no new file: over the old one, if that may be written; what is wrong is said of `path`. One
    // that may not be written stays, and who may read it stays as it is)
    let old = std::fs::metadata(&at).ok().map(|m| m.permissions());
    let kept = old.is_some() && std::fs::OpenOptions::new().append(true).open(&at).is_err();
    if kept || std::fs::File::create(&part).is_err() {
        return write(path);
    }
    if let Some(p) = old {
        let _ = std::fs::set_permissions(&part, p);
    }
    let done = write(&part).and_then(|()| std::fs::rename(&part, &at).map_err(|e| format!("{}: {e}", path.display())));
    done.map_err(|e| {
        let _ = std::fs::remove_file(&part);
        e.replace(&*part.to_string_lossy(), &path.to_string_lossy())
    })
}

/// A zip of these files (a device's report: no recording).
pub fn zip_of(path: &Path, files: &[(String, Vec<u8>)]) -> Result<(), String> {
    let f = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut z = ZipWriter::new(std::io::BufWriter::new(f));
    for (name, data) in files {
        z.start_file(name.as_str(), opts(CompressionMethod::Deflated, Some(6), false))
            .map_err(zip_err)?;
        z.write_all(data).map_err(zip_err)?;
    }
    z.finish().map_err(zip_err)?.flush().map_err(zip_err)
}

fn zip_err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// A part's channels for the file: its logic lines (but those kept as changes too), its lines kept as changes, its
/// analog channels, in that order; a line whose bits are on disk (`disk`, by part and name) made of them.
fn entries(p: &Part, k: usize, tick: (i64, i64), disk: &OnDisk) -> Result<Vec<Entry>, String> {
    let kept: Vec<&str> = p.events.iter().map(|t| t.name.as_str()).collect();
    let mut out = vec![];
    let mut i = 0;
    let logic: Vec<&Line> = p.lines.iter().filter(|l| !kept.contains(&l.name.as_str())).collect();
    // the lines on disk counted first, side by side
    let on_disk: Vec<(&Line, &BitsOnDisk)> = logic
        .iter()
        .filter_map(|l| disk.get(&(k, l.name.clone())).map(|s| (*l, s)))
        .collect();
    let mut counts = count_all(&on_disk, p.ticks)?.into_iter();
    for l in logic {
        let prefix = format!("part/{k}/ch/{i}");
        out.push(match disk.get(&(k, l.name.clone())) {
            Some(src) => disk_entry(l, src, p.ticks, &prefix, counts.next().flatten())?,
            None => logic_entry(l, p.ticks, &prefix)?,
        });
        i += 1;
    }
    for t in &p.events {
        out.push(events_entry(t, &format!("part/{k}/ch/{i}"))?);
        i += 1;
    }
    for a in &p.analog {
        out.push(analog_entry(a, tick, &format!("part/{k}/ch/{i}"))?);
        i += 1;
    }
    Ok(out)
}

/// A WireSkein file written (Python's `fileio.save` / `_fileformat.write`): the capture's parts (a timeline's each at
/// its tick0), its id (a new one when it has none), what was lost, its meta (each part's own facts, PART_META, and
/// the keys of its meta that differ from the capture's, in the part's meta; the capture's PART_META go to the first
/// part's), and entries carried from another file (attachments, notes) as they are.
pub fn write_wireskein(path: &Path, cap: &Capture, extras: &[(String, Vec<u8>)]) -> Result<(), String> {
    write_wireskein_disk(path, cap, extras, &OnDisk::new())
}

/// The lines whose bits are on disk, by part and name ([`write_wireskein_disk`]).
pub type OnDisk = HashMap<(usize, String), BitsOnDisk>;

/// The same, the lines named in `disk` (by part and name: a stream's, wireskein-capture's `write_spending`) made of
/// their bits on disk a piece at a time as they are written - the line in `cap` gives its name, step and acquisition,
/// its initial level and changes unused - so the record is put together on disk, in memory of a size that does not
/// grow with the stream (rust plan notes §86). The file is the one `write_wireskein` writes of the line's changes.
pub fn write_wireskein_disk(
    path: &Path,
    cap: &Capture,
    extras: &[(String, Vec<u8>)],
    disk: &OnDisk,
) -> Result<(), String> {
    whole_or_not(path, |path| {
        write_wireskein_with(
            || {
                let f = std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
                Ok(std::io::BufWriter::with_capacity(DISK_PIECE, f))
            },
            cap,
            extras,
            disk,
        )
    })
}

/// Whether [`write`] writes a WireSkein file by the name (not a .sr, .vcd or .csv).
pub fn writes_wireskein(path: &Path) -> bool {
    !matches!(path.extension().and_then(|e| e.to_str()), Some("sr" | "vcd" | "csv"))
}

/// A WireSkein file written into `w` (as [`write_wireskein`]: a file in memory where there is no disk, the web).
/// A capture without an id gets a new one from the clock, which wasm32-unknown-unknown lacks: give it one there.
pub fn write_wireskein_to<W: std::io::Write + std::io::Seek>(
    w: W,
    cap: &Capture,
    extras: &[(String, Vec<u8>)],
) -> Result<(), String> {
    write_wireskein_with(|| Ok(w), cap, extras, &OnDisk::new())
}

/// The file opened by `open` once the capture is found fit to write.
fn write_wireskein_with<W: std::io::Write + std::io::Seek>(
    open: impl FnOnce() -> Result<W, String>,
    cap: &Capture,
    extras: &[(String, Vec<u8>)],
    disk: &OnDisk,
) -> Result<(), String> {
    let tick = cap.tick_hz;
    if tick.0 <= 0 || tick.1 <= 0 {
        return Err(format!("tick_hz {}/{}: must be > 0", tick.0, tick.1));
    }
    let id = match &cap.id {
        Some(i) => {
            if i.len() != 32 || !i.chars().all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c)) {
                return Err(format!("capture id {i:?}: 32 lowercase hex digits"));
            }
            i.clone()
        }
        None => new_id(),
    };
    if cap.layout != "timeline" && cap.layout != "segments" || cap.parts.is_empty() {
        return Err(format!(
            "layout {:?}: one of timeline, segments, with one part or more",
            cap.layout
        ));
    }
    let mut files: Vec<(String, Data)> = vec![];
    let mut heads = vec![];
    let mut names0: Option<Vec<String>> = None;
    for (k, p) in cap.parts.iter().enumerate() {
        let es = entries(p, k, tick, disk)?;
        let mut names: Vec<String> = es
            .iter()
            .map(|e| e.head.get("name").s().unwrap_or("").to_string())
            .collect();
        let n0 = names.len();
        names.sort();
        names.dedup();
        if names.len() != n0 {
            return Err(format!("part {k}: channel names repeat"));
        }
        if let Some(n) = &names0
            && *n != names
        {
            return Err(format!(
                "part {k}: channels {names:?}, part 0 has {n:?} (every part has the same)"
            ));
        }
        names0 = Some(names);
        let ends: Vec<i64> = es.iter().map(|e| e.end).collect();
        let mut ticks = ends.iter().copied().max().unwrap_or(0);
        // a line at a coarser step may run past the part's end (its last sample or interval cut there)
        if es.iter().any(|e| e.logic && e.end > p.ticks) {
            let off: Vec<&str> = es
                .iter()
                .filter(|e| e.logic && e.end - e.step >= p.ticks && e.head.get("n").i().unwrap_or(0) > 0)
                .map(|e| e.head.get("name").s().unwrap_or(""))
                .collect();
            if !off.is_empty() || p.ticks > ticks {
                return Err(format!("part {k}: {} ticks, but its channels end at {ticks}", p.ticks));
            }
            ticks = p.ticks;
        }
        let tick0 = match (cap.layout.as_str(), p.tick0) {
            ("timeline", None) if k > 0 => return Err(format!("part {k}: a timeline part needs its tick0")),
            ("timeline", None) => Some(0),
            (_, t) => t,
        };
        // the part's meta (any keys, §3.3): its own facts (PART_META), and what differs from the capture's meta (a
        // part read from a file holds the capture's meta with its own); for the first part, the part's own facts the
        // capture's meta holds
        let mut meta = J::dict();
        for (key, v) in &p.meta {
            if PART_META.contains(&key.as_str()) || cap.meta.get(key) != Some(v) {
                meta.set(key, j_of(v));
            }
        }
        if k == 0 {
            for key in PART_META {
                if !p.meta.contains_key(key)
                    && let Some(v) = cap.meta.get(key)
                {
                    meta.set(key, j_of(v));
                }
            }
        }
        let mut h = jd! {"ticks" => ticks};
        if let Some(t) = tick0 {
            h.set("tick0", t);
        }
        h.set("channels", J::List(es.iter().map(|e| e.head.clone()).collect()));
        h.set("meta", meta);
        heads.push(h);
        for e in es {
            files.push((e.head.get("file").s().unwrap_or("").to_string(), e.data));
        }
    }
    let mut lost = vec![];
    for x in &cap.lost {
        let ok = x["after_part"]
            .as_i64()
            .is_some_and(|a| -1 <= a && a < cap.parts.len() as i64)
            && x.get("reason").is_some();
        if !ok {
            return Err(format!(
                "a loss needs after_part (-1 .. {}) and a reason: {x}",
                cap.parts.len() as i64 - 1
            ));
        }
        let mut l = j_of(x);
        if x["after_part"].as_i64() == Some(cap.parts.len() as i64 - 1) {
            l.set("stopped", true); // no part follows: the capture stopped there (§3.4)
        } else if !l.has("stopped") {
            l.set("stopped", false);
        }
        lost.push(l);
    }
    let mut head = jd! {"id" => id, "tick_hz" => terms(tick, "tick_hz")?, "layout" => cap.layout.as_str(),
    "complete" => lost.is_empty()};
    if !lost.is_empty() {
        head.set("lost", J::List(lost));
    }
    head.set("parts", J::List(heads));
    let mut meta = J::dict();
    for (k, v) in &cap.meta {
        if !PART_META.contains(&k.as_str()) {
            meta.set(k, j_of(v));
        }
    }
    head.set("meta", meta);
    let mut z = ZipWriter::new(open()?);
    z.start_file(crate::wsk::IDENT, opts(CompressionMethod::Stored, None, false))
        .map_err(zip_err)?;
    z.write_all(br#"{"format": "wireskein/1"}"#).map_err(zip_err)?;
    z.start_file(crate::wsk::CAPTURE, opts(CompressionMethod::Deflated, Some(6), false))
        .map_err(zip_err)?;
    z.write_all(head.dumps_py().as_bytes()).map_err(zip_err)?;
    for (name, data) in &files {
        match data {
            Data::Mem(data) => {
                z.start_file(name.as_str(), data_opts(data)).map_err(zip_err)?;
                z.write_all(data).map_err(zip_err)?;
            }
            Data::Disk(d) => put_disk(&mut z, name, d)?,
        }
    }
    for (name, data) in extras {
        z.start_file(
            name.as_str(),
            opts(CompressionMethod::Deflated, Some(6), data.len() as u64 >= 1 << 31),
        )
        .map_err(zip_err)?;
        z.write_all(data).map_err(zip_err)?;
    }
    z.finish().map_err(zip_err)?.flush().map_err(zip_err)?;
    Ok(())
}

/// The one part a .sr or a VCD holds.
fn only_part<'a>(cap: &'a Capture, what: &str) -> Result<&'a Part, String> {
    match cap.parts.as_slice() {
        [p] => Ok(p),
        ps => Err(format!("a {what} holds one part, the capture has {}", ps.len())),
    }
}

/// What the capture lost, kept in WireSkein's own data in another format's file ([`crate::sr::lost_of`]): it stays a
/// failed capture there.
fn extra_lost(extra: &mut J, cap: &Capture) {
    if !cap.lost.is_empty() {
        extra.set("lost", J::List(cap.lost.iter().map(j_of).collect()));
    }
}

/// A capture's meta for the extra block (its id kept apart).
fn extra_meta(cap: &Capture) -> J {
    let mut m = J::dict();
    for (k, v) in &cap.meta {
        if k != "capture_id" {
            m.set(k, j_of(v));
        }
    }
    m
}

/// The lines kept as changes whose quanta hide changes (a .sr or a VCD has no form for them: wireskein-format §4.4).
fn refuse_hidden(p: &Part, what: &str) -> Result<(), String> {
    let hid: Vec<String> = p
        .events
        .iter()
        .filter(|t| t.hidden() > 0)
        .map(|t| {
            format!(
                "{} ({} quanta of {} ticks hold more than one change)",
                t.name,
                t.hidden(),
                t.step
            )
        })
        .collect();
    if hid.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "a {what} has no form for lines kept as changes whose quanta hide changes: {} (keep it as a WireSkein file)",
            hid.join(", ")
        ))
    }
}

/// A name as a .sr's metadata can hold it: a line of text, nothing before or after it, no backslash (an escape there).
fn sr_name(n: &str) -> String {
    let one = |c: char| match c {
        '\\' => '/',
        c if c.is_whitespace() || c.is_control() => ' ',
        c => c,
    };
    let n: String = n.chars().map(one).collect();
    match n.trim() {
        "" => "_".into(),
        n => n.into(),
    }
}

/// A name as a VCD can hold it: no space in it, and no `$end`.
fn vcd_name(n: &str) -> String {
    let end = n.contains("$end");
    let one = |c: char| match c {
        '$' if end => '_',
        c if c.is_whitespace() || c.is_control() => '_',
        c => c,
    };
    match n {
        "" => "_".into(),
        n => n.chars().map(one).collect(),
    }
}

/// Whether a VCD's reader takes a name as it is: an identifier, a bit's number after it or none.
fn vcd_plain(n: &str) -> bool {
    let (id, bit) = match n.strip_suffix(']').and_then(|n| n.split_once('[')) {
        Some((id, bit)) => (id, bit),
        None => (n, "0"),
    };
    let word = |s: &str| !s.is_empty() && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_');
    word(id) && bit.bytes().all(|c| c.is_ascii_digit()) && !bit.is_empty()
}

/// A sigrok session written (Python's `srio.write_sr`): the logic lines one bit each in the order given (a slow line
/// repeated to the tick rate, `wireskein/sr-extra.json` keeping its real step); an analog channel as volts when its
/// samples land on ticks (repeated to the tick rate, NaN outside them), a raw one's values and settings in the extra
/// and `wireskein/analog-K.raw`, so reading it back restores them; entries carried from another file as they are.
pub fn write_sr(path: &Path, cap: &Capture, extras: &[(String, Vec<u8>)]) -> Result<(), String> {
    whole_or_not(path, |path| write_sr_at(path, cap, extras))
}

fn write_sr_at(path: &Path, cap: &Capture, extras: &[(String, Vec<u8>)]) -> Result<(), String> {
    let p = only_part(cap, ".sr")?;
    refuse_hidden(p, ".sr")?;
    let lines = &p.lines;
    let n_ch = lines.len();
    let unitsize = match n_ch {
        0..=8 => 1,
        9..=16 => 2,
        17..=32 => 4,
        _ => return Err(format!("{n_ch} channels: a .sr holds up to 32 here")),
    };
    let tick = cap.tick_hz;
    if p.ticks > SR_TICKS_MAX {
        return Err(format!(
            "{} ticks: too long for a .sr, which holds a sample of every tick (keep it as a WireSkein file)",
            p.ticks
        ));
    }
    if round_frac(tick.0 as i128, tick.1 as i128) < 1 {
        return Err(format!(
            "a .sr's rate is whole hertz: {} Hz has no form in it",
            crate::pyfmt::g(tick.0 as f64 / tick.1 as f64, 6)
        ));
    }
    // (index, trace, ticks a sample, first tick, volts)
    let mut held: Vec<(usize, &Analog, i64, i64, Vec<f32>)> = vec![];
    for (j, a) in p.analog.iter().enumerate() {
        // per = tick / rate, t0 whole ticks
        let (pn, pd) = (
            tick.0 as i128 * a.rate_hz.1 as i128,
            tick.1 as i128 * a.rate_hz.0 as i128,
        );
        let t0 = a.t0_ticks;
        if pd == 0 || pn % pd != 0 || t0.0 % t0.1 != 0 || t0.0 < 0 {
            return Err(format!(
                "analog {} does not land on the {} Hz ticks a .sr has",
                a.name,
                crate::pyfmt::g(tick.0 as f64 / tick.1 as f64, 6)
            ));
        }
        let v = a
            .volts()
            .ok_or_else(|| format!("analog {} has no conversion to volts (zero / scale_nv)", a.name))?;
        held.push((
            n_ch + j + 1,
            a,
            (pn / pd) as i64,
            t0.0 / t0.1,
            v.iter().map(|&x| x as f32).collect(),
        ));
    }
    let names: Vec<&str> = (lines.iter().map(|l| l.name.as_str()))
        .chain(held.iter().map(|(_, a, ..)| a.name.as_str()))
        .collect();
    let written = crate::plain(&names, sr_name);
    let mut md = vec![
        "[global]".to_string(),
        "sigrok version=0.5.2".into(),
        String::new(),
        "[device 1]".into(),
        "capturefile=logic-1".into(),
        format!("total probes={n_ch}"),
        format!("samplerate={} Hz", round_frac(tick.0 as i128, tick.1 as i128)),
        format!("total analog={}", held.len()),
    ];
    let (probes, volts) = written.split_at(n_ch);
    md.extend(probes.iter().enumerate().map(|(k, n)| format!("probe{}={n}", k + 1)));
    md.extend(held.iter().zip(volts).map(|((idx, ..), n)| format!("analog{idx}={n}")));
    md.push(format!("unitsize={unitsize}"));
    md.push(String::new());
    let mut chans = J::dict();
    for l in lines {
        if l.step != 1 || l.phase != 0 || !l.acquisition.is_empty() {
            let mut c = jd! {"step" => l.step, "phase" => l.phase};
            if !l.acquisition.is_empty() {
                c.set("acquisition", obj(&l.acquisition));
            }
            chans.set(&l.name, c);
        }
    }
    let mut entries: Vec<&str> = extras.iter().map(|(n, _)| n.as_str()).collect();
    entries.sort();
    for n in &entries {
        if ["version", "metadata", crate::sr::EXTRA].contains(n)
            || ["logic-1", "analog-1-", "wireskein/"].iter().any(|x| n.starts_with(x))
        {
            return Err(format!("the entry {n:?} would clash with the .sr's own"));
        }
    }
    let mut analog = J::dict();
    for (idx, a, ..) in &held {
        let mut info = jd! {"encoding" => a.encoding.as_str(), "n" => a.values.len(),
        "rate_hz" => vec![a.rate_hz.0, a.rate_hz.1], "t0_ticks" => vec![a.t0_ticks.0, a.t0_ticks.1],
        "acquisition" => obj(&a.acquisition)};
        if a.encoding == "analog" {
            info.set("width", a.width);
            info.set("value_bits", a.value_bits);
            info.set("zero", a.zero);
            info.set("scale_nv", a.scale_nv);
            info.set("file", format!("wireskein/analog-{idx}.raw"));
            if a.unit != "V" {
                info.set("unit", a.unit.as_str());
            }
        } else {
            info.set("unit", a.unit.as_str());
        }
        analog.set(&a.name, info);
    }
    let mut extra = jd! {"format" => "wireskein-sr-extra/1", "id" => cap.id.clone(), "tick_hz" => vec![tick.0, tick.1],
    "channels" => chans, "analog" => analog, "meta" => extra_meta(cap),
    "extras" => J::List(entries.iter().map(|&n| J::from(n)).collect())};
    extra_lost(&mut extra, cap);
    if written.iter().zip(&names).any(|(w, n)| w != n) {
        extra.set("names", J::List(names.iter().map(|&n| J::from(n)).collect()));
    }
    let f = std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut z = ZipWriter::new(std::io::BufWriter::new(f));
    let put = |z: &mut ZipWriter<_>, name: &str, data: &[u8]| -> Result<(), String> {
        z.start_file(
            name,
            opts(CompressionMethod::Deflated, Some(6), data.len() as u64 >= 1 << 31),
        )
        .map_err(zip_err)?;
        z.write_all(data).map_err(zip_err)
    };
    put(&mut z, "version", b"2")?;
    put(&mut z, "metadata", md.join("\n").as_bytes())?;
    put(&mut z, crate::sr::EXTRA, extra.dumps_py().as_bytes())?;
    for (name, data) in extras {
        put(&mut z, name, data)?;
    }
    for (idx, a, ..) in &held {
        if a.encoding == "analog" {
            put(&mut z, &format!("wireskein/analog-{idx}.raw"), &analog_bytes(a)?)?;
        }
    }
    let n = p.ticks;
    let mut s0 = 0i64;
    let mut part = 1;
    while s0 < n {
        let s1 = (s0 + SR_CHUNK).min(n);
        if n_ch > 0 {
            let mut out = vec![0u32; (s1 - s0) as usize];
            for (k, l) in lines.iter().enumerate() {
                // each stretch at 1 between the line's changes set at once
                let mut j = l.edges.partition_point(|&x| x <= s0);
                let mut lv = l.initial ^ (j & 1) as u8;
                let mut t = s0;
                while t < s1 {
                    let next = l.edges.get(j).copied().unwrap_or(s1).clamp(t, s1);
                    if lv == 1 {
                        out[(t - s0) as usize..(next - s0) as usize]
                            .iter_mut()
                            .for_each(|x| *x |= 1 << k);
                    }
                    if next >= s1 {
                        break;
                    }
                    t = next;
                    j += 1;
                    lv ^= 1;
                }
            }
            let mut bytes = Vec::with_capacity(out.len() * unitsize);
            for x in &out {
                bytes.extend_from_slice(&x.to_le_bytes()[..unitsize]);
            }
            put(&mut z, &format!("logic-1-{part}"), &bytes)?;
        }
        for (idx, _, per, t0, v) in &held {
            let mut seg = Vec::with_capacity(4 * (s1 - s0) as usize);
            for t in s0..s1 {
                let k = (t - t0).div_euclid(*per);
                let x = if k >= 0 && (k as usize) < v.len() {
                    v[k as usize]
                } else {
                    f32::NAN
                };
                seg.extend(x.to_le_bytes());
            }
            put(&mut z, &format!("analog-1-{idx}-{part}"), &seg)?;
        }
        s0 = s1;
        part += 1;
    }
    z.finish().map_err(zip_err)?.flush().map_err(zip_err)?;
    Ok(())
}

/// The largest VCD unit (1/10/100 x s..fs) the tick period is a whole multiple of: (its name, femtoseconds).
fn timescale(tick: (i64, i64)) -> (String, i128) {
    // period = tick.1 / tick.0 s = tick.1 * 1e15 / tick.0 fs
    let (pn, pd) = (tick.1 as i128 * 1_000_000_000_000_000, tick.0 as i128);
    for (name, fs) in [
        ("s", 1_000_000_000_000_000i128),
        ("ms", 1_000_000_000_000),
        ("us", 1_000_000_000),
        ("ns", 1_000_000),
        ("ps", 1_000),
        ("fs", 1),
    ] {
        for m in [100i128, 10, 1] {
            if pn % (pd * fs * m) == 0 {
                return (format!("{m} {name}"), fs * m);
            }
        }
    }
    ("1 fs".into(), 1) // not exact: times are rounded to fs
}

/// VCD identifiers: printable ASCII 33..126, then two characters, ...
fn vcd_id(mut n: usize) -> String {
    let mut s = vec![];
    loop {
        s.push((33 + n % 94) as u8 as char);
        if n / 94 == 0 {
            break;
        }
        n = n / 94 - 1;
    }
    s.iter().rev().collect()
}

/// A VCD written (Python's `vcdio.write_vcd`): the changes, each line at its own rate; what VCD cannot say (the exact
/// tick, each line's step and phase, the meta, an analog channel's rate and start) in a `$comment wireskein {...}`
/// block that other tools pass over. Attachments and notes have no place in it.
pub fn write_vcd(path: &Path, cap: &Capture) -> Result<(), String> {
    whole_or_not(path, |path| write_vcd_at(path, cap))
}

fn write_vcd_at(path: &Path, cap: &Capture) -> Result<(), String> {
    let p = only_part(cap, "VCD")?;
    refuse_hidden(p, "VCD")?;
    let tick = cap.tick_hz;
    let (scale, unit_fs) = timescale(tick);
    // timescale units a tick = tick.1 * 1e15 / (tick.0 * unit_fs), a fraction
    let (un, ud) = (tick.1 as i128 * 1_000_000_000_000_000, tick.0 as i128 * unit_fs);
    let g = gcd(un, ud).max(1);
    let (un, ud) = (un / g, ud / g);
    let mut k = 0usize;
    let mut next_id = || {
        k += 1;
        vcd_id(k - 1)
    };
    let logic: Vec<(String, &Line)> = p.lines.iter().map(|l| (next_id(), l)).collect();
    let analog: Vec<(String, &Analog, Vec<f64>, bool)> = p
        .analog
        .iter()
        .map(|a| {
            let v = a.volts();
            let volts = v.is_some();
            (next_id(), a, v.unwrap_or_else(|| a.values.clone()), volts)
        })
        .collect();
    let per_tick = un as f64 / ud as f64;
    let mut chans = J::dict();
    for (_, l) in &logic {
        let mut c = jd! {"step" => l.step, "phase" => l.phase};
        if !l.acquisition.is_empty() {
            c.set("acquisition", obj(&l.acquisition));
        }
        chans.set(&l.name, c);
    }
    let mut an = J::dict();
    for (_, a, vals, volts) in &analog {
        // (a VCD begins at 0: the samples before it have no place there, and the first one kept is where it starts)
        let (pn, pd) = (
            tick.0 as i128 * a.rate_hz.1 as i128,
            tick.1 as i128 * a.rate_hz.0 as i128,
        );
        let (t0n, t0d) = (a.t0_ticks.0 as i128, a.t0_ticks.1 as i128);
        let before = |i: usize| {
            ((t0n * pd + i as i128 * pn * t0d) as f64 / (t0d * pd) as f64 * per_tick).round_ties_even() < 0.0
        };
        let k = (0..vals.len()).find(|&i| t0n >= 0 || !before(i)).unwrap_or(0);
        let (n, d) = (t0n * pd + k as i128 * pn * t0d, t0d * pd);
        let g = gcd(n.abs(), d).max(1);
        let t0 = match k {
            0 => a.t0_ticks,
            _ => ((n / g) as i64, (d / g) as i64),
        };
        an.set(
            &a.name,
            jd! {"rate_hz" => vec![a.rate_hz.0, a.rate_hz.1], "t0_ticks" => vec![t0.0, t0.1],
            "unit" => if *volts { a.unit.as_str() } else { "raw" }, "acquisition" => obj(&a.acquisition)},
        );
    }
    let mut extra = jd! {"format" => "wireskein-vcd-extra/1", "id" => cap.id.clone(), "tick_hz" => vec![tick.0, tick.1],
    "ticks" => p.ticks, "channels" => chans, "analog" => an, "meta" => extra_meta(cap)};
    extra_lost(&mut extra, cap);
    let names: Vec<&str> = (logic.iter().map(|(_, l)| l.name.as_str()))
        .chain(analog.iter().map(|(_, a, ..)| a.name.as_str()))
        .collect();
    let written = crate::plain(&names, vcd_name);
    if !names.iter().all(|n| vcd_plain(n)) {
        extra.set("names", J::List(names.iter().map(|&n| J::from(n)).collect()));
    }
    // every change as (time in timescale units, text), the lines' first, then the analog channels'
    let mut ch: Vec<(i128, String)> = vec![];
    for (vid, l) in &logic {
        for (i, &e) in l.edges.iter().enumerate() {
            let lv = l.initial ^ ((i + 1) & 1) as u8;
            ch.push((round_frac(e as i128 * un, ud), format!("{lv}{vid}")));
        }
    }
    for (vid, a, vals, _) in &analog {
        let step = (tick.0 as f64 / tick.1 as f64) / (a.rate_hz.0 as f64 / a.rate_hz.1 as f64);
        let t0 = a.t0_ticks.0 as f64 / a.t0_ticks.1 as f64;
        for (i, &x) in vals.iter().enumerate() {
            let t = ((t0 + i as f64 * step) * per_tick).round_ties_even() as i128;
            if t >= 0 {
                ch.push((t, format!("r{} {vid}", crate::pyfmt::g(x, 9))));
            }
        }
    }
    ch.sort_by_key(|x| x.0); // stable
    let f = std::fs::File::create(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut w = std::io::BufWriter::new(f);
    let mut out = String::new();
    out.push_str("$version wireskein $end\n");
    // (no `$end` inside it: a name or a note may have one)
    let own = extra.dumps_py().replace('$', "\\u0024");
    out.push_str(&format!("$comment wireskein {own} $end\n"));
    out.push_str(&format!("$timescale {scale} $end\n$scope module capture $end\n"));
    let (wires, reals) = written.split_at(logic.len());
    for ((vid, _), n) in logic.iter().zip(wires) {
        out.push_str(&format!("$var wire 1 {vid} {n} $end\n"));
    }
    for ((vid, ..), n) in analog.iter().zip(reals) {
        out.push_str(&format!("$var real 64 {vid} {n} $end\n"));
    }
    out.push_str("$upscope $end\n$enddefinitions $end\n#0\n$dumpvars\n");
    for (vid, l) in &logic {
        out.push_str(&format!("{}{vid}\n", l.initial));
    }
    out.push_str("$end\n");
    w.write_all(out.as_bytes()).map_err(zip_err)?;
    let mut last = 0i128;
    for (t, x) in &ch {
        if *t != last {
            writeln!(w, "#{t}").map_err(zip_err)?;
            last = *t;
        }
        writeln!(w, "{x}").map_err(zip_err)?;
    }
    let end = round_frac(p.ticks as i128 * un, ud);
    if end > last {
        writeln!(w, "#{end}").map_err(zip_err)?;
    }
    w.flush().map_err(zip_err)?;
    Ok(())
}

/// A capture written by the name: `.sr` a sigrok session, `.vcd` a VCD, `.csv` its lines as CSV (`csv`), anything
/// else a WireSkein file (Python's `decode._save`).
pub fn write(path: &Path, cap: &Capture, extras: &[(String, Vec<u8>)]) -> Result<(), String> {
    match path.extension().and_then(|e| e.to_str()) {
        Some("sr") => write_sr(path, cap, extras),
        Some("vcd") => write_vcd(path, cap),
        Some("csv") => crate::csv::write_csv(path, cap),
        _ => write_wireskein(path, cap, extras),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Bits of n samples packed (sample i at bit i % 8 of byte i / 8) from a level for each sample.
    fn packed(n: usize, level: impl Fn(usize) -> u8) -> Vec<u8> {
        pack((0..n).map(level), n)
    }

    fn line(name: &str, bits: &[u8], n: usize, step: i64) -> Line {
        let (initial, edges) = crate::packed_edges(bits, n, step, 0);
        Line {
            name: name.into(),
            initial,
            edges,
            step,
            phase: 0,
            reduction: None,
            acquisition: [("pin".to_string(), serde_json::json!(3))].into_iter().collect(),
        }
    }

    /// `bits` in files of `cut` bytes each (the last what is left), under `dir`.
    fn files(dir: &Path, name: &str, bits: &[u8], cut: usize) -> Vec<PathBuf> {
        bits.chunks(cut.max(1))
            .enumerate()
            .map(|(i, c)| {
                let p = dir.join(format!("{name}.{i}.bits"));
                std::fs::write(&p, c).unwrap();
                p
            })
            .collect()
    }

    /// Levels of n samples from 1, toggled at each of `at` (ascending).
    fn toggles(at: &[usize], n: usize) -> Vec<u8> {
        let mut v = vec![0u8; n];
        let (mut lv, mut j) = (1u8, 0usize);
        for (i, x) in v.iter_mut().enumerate() {
            while j < at.len() && at[j] <= i {
                lv ^= 1;
                j += 1;
            }
            *x = lv;
        }
        v
    }

    /// A line's bits on disk written a piece at a time make the file that its changes in memory make, byte for
    /// byte, whatever its pieces: lines kept as events (short and long gaps; past a MiB of events, read twice; fewer,
    /// kept as they are counted, from 1 and from 0; just under the bound) and as bits (noise stored, a fast clock
    /// deflated, just over the bound), a part longer than a line (the line's last level held after it, 1 and 0), a
    /// line of step 2, samples that are not whole bytes, a file shorter than its samples, a line of no samples;
    /// spent, its files are gone.
    #[test]
    fn a_line_on_disk_makes_the_file_its_changes_make() {
        let dir = std::env::temp_dir().join(format!("wsk-disk-write-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut x = 0x9E37_79B9_7F4A_7C15u64;
        let mut rnd = move || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        let n = 20_000_003usize;
        // events: a change every 30 to 40 samples (past a MiB of events); one every few thousand (varints of 2 and
        // 3 bytes)
        let mut at = vec![];
        let mut k = 0usize;
        while k < n {
            k += 30 + (rnd() % 11) as usize;
            at.push(k);
        }
        let dense = toggles(&at, n);
        let mut sparse_at = vec![];
        let mut k = 5usize;
        while k < n {
            k += 100 + (rnd() % 40_000) as usize;
            sparse_at.push(k);
        }
        let sparse = toggles(&sparse_at, n);
        // just under and just over the bound (changes * 3 < n / 8) for 9600 samples: 399 and 400 changes
        let bound = |c: usize| toggles(&(1..=c).map(|i| i * 23).collect::<Vec<_>>(), 9600);
        let (under, over) = (bound(399), bound(400));
        let noise: Vec<u8> = (0..n).map(|_| (rnd() >> 40) as u8 & 1).collect();
        let lines: Vec<(&str, Vec<u8>, usize, i64)> = vec![
            ("dense", packed(n, |i| dense[i]), n, 1),
            ("sparse", packed(n, |i| sparse[i]), n, 1),
            ("sparse_low", packed(n, |i| sparse[i] ^ 1), n, 1),
            ("clock", packed(n - 5, |i| ((i / 5) & 1) as u8), n - 5, 1),
            ("noise", packed(n, |i| noise[i]), n, 1),
            // shorter than the part: its last level, high and low, held after it
            ("short_high", packed(4_001, |i| (i >= 3_000) as u8), 4_001, 1),
            (
                "short_low",
                packed(4_096, |i| (i % 1000 < 500 && i < 4_000) as u8),
                4_096,
                1,
            ),
            ("half", packed(n / 2 + 1, |i| ((i / 7) & 1) as u8), n / 2 + 1, 2),
            ("under", packed(9_600, |i| under[i]), 9_600, 1),
            ("over", packed(9_600, |i| over[i]), 9_600, 1),
            ("none", vec![], 0, 1),
        ];
        for cut in [1usize << 20, 4096 + 3, 1] {
            // one byte a file only for the short lines
            let picked: Vec<_> = lines.iter().filter(|(_, b, _, _)| cut > 1 || b.len() < 5_000).collect();
            let ticks = picked.iter().map(|(_, _, n, s)| *n as i64 * s).max().unwrap();
            let mut disk = OnDisk::new();
            let mut ls = vec![];
            for (name, bits, nb, step) in &picked {
                // the file of "short_high" one byte short of its samples: read as zeros
                let kept = if *name == "short_high" {
                    &bits[..bits.len() - 1]
                } else {
                    &bits[..]
                };
                let fs = files(&dir, &format!("{name}-{cut}"), kept, cut);
                ls.push(line(name, kept, *nb, *step));
                disk.insert(
                    (0, name.to_string()),
                    BitsOnDisk {
                        files: fs,
                        n: *nb as u64,
                        spend: true,
                    },
                );
            }
            let cap = Capture {
                kind: crate::Kind::WireSkein,
                tick_hz: (200_000_000, 1),
                id: Some("0123456789abcdef0123456789abcdef".into()),
                complete: true,
                lost: vec![],
                layout: "timeline".into(),
                n_parts: 1,
                meta: Map::new(),
                parts: vec![Part {
                    part: 0,
                    parts: None,
                    ticks,
                    tick0: Some(0),
                    meta: Map::new(),
                    lines: ls,
                    events: vec![],
                    analog: vec![],
                    skipped: vec![],
                }],
            };
            let (a, b) = (
                dir.join(format!("mem-{cut}.wireskein")),
                dir.join(format!("disk-{cut}.wireskein")),
            );
            write_wireskein(&a, &cap, &[]).unwrap();
            write_wireskein_disk(&b, &cap, &[], &disk).unwrap();
            let (x, y) = (std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap());
            assert!(x == y, "pieces of {cut} bytes: {} and {} bytes", x.len(), y.len());
            for src in disk.values() {
                assert!(src.files.iter().all(|p| !p.exists()), "spent");
            }
            // what the file holds: events and bits (the bound's two lines in a part of their 9600 samples)
            let head: Value = serde_json::from_slice(&crate::wsk::entry(&x, crate::wsk::CAPTURE).unwrap()).unwrap();
            let enc: Vec<(String, String)> = head["parts"][0]["channels"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| {
                    (
                        c["name"].as_str().unwrap().into(),
                        c["encoding"].as_str().unwrap().into(),
                    )
                })
                .collect();
            let of = |n: &str| enc.iter().find(|(k, _)| k == n).unwrap().1.clone();
            if cut == 1 {
                assert_eq!(["under", "over"].map(of), ["events", "bits"].map(String::from));
            } else {
                assert_eq!(
                    ["dense", "sparse", "clock", "noise", "half"].map(of),
                    ["events", "events", "bits", "bits", "bits"].map(String::from)
                );
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
