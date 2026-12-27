//! Made-up captures for measuring.
//!
//! - `SynthEdges`: a line whose changes are made on the fly from a hash (none kept in memory): segments of the time
//!   axis each quiet or busy at a period of its own, so a view shows bursts, gaps and dense stretches. 1e9 changes
//!   take no memory but their summary.
//! - `fake_track`: items over a time span (a stand-in for decoded transactions where no decoder ran).
//! - `fake_analysis`: those items as an analysis of one claim (the list and annotations without an engine).
//! - `I2cGen` / `Recorder`: an I2C bus (with a UART beside it) as changes; `i2c_capture` makes a recording of one
//!   that the real engine reads.

use crate::Tick;
use crate::ann::{Item, Status, Track};
use crate::digital::EdgeSource;

#[inline]
pub fn mix(mut x: u64) -> u64 {
    // splitmix64
    x = x.wrapping_add(0x9E37_79B9_7F4A_7C15);
    x = (x ^ (x >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    x ^ (x >> 31)
}

/// A line of made-up changes.
pub struct SynthEdges {
    pub line: u64,
    pub n_ticks: Tick,
    /// the base period of a change (each segment runs at 1x to 4x it)
    pub period: Tick,
    /// the segments' length in ticks
    pub seg_len: Tick,
}

impl SynthEdges {
    fn seg(&self, s: i64) -> Option<Tick> {
        let h = mix(self.line.wrapping_mul(0x1_0000_0001) ^ s as u64);
        // a fifth to a half of the segments quiet, by line
        if h.is_multiple_of(2 + self.line % 4) {
            return None;
        }
        Some(self.period * (1 + ((h >> 8) % 4) as i64))
    }
    #[inline]
    fn edge(&self, s: i64, p: Tick, j: i64) -> Tick {
        let o = (mix(self.line ^ ((s as u64) << 20) ^ j as u64) % (p as u64 / 2).max(1)) as Tick;
        s * self.seg_len + j * p + o
    }
    /// The line from its description (`EdgeSource::describe`).
    pub fn from_description(v: &serde_json::Value) -> Result<SynthEdges, String> {
        let get = |k: &str| {
            v.get(k)
                .and_then(|x| x.as_i64())
                .ok_or(format!("a made-up line without {k}"))
        };
        let (period, seg_len) = (get("period")?, get("seg_len")?);
        if period <= 0 || seg_len <= 0 {
            return Err("a made-up line of no period".into());
        }
        Ok(SynthEdges {
            line: get("line")? as u64,
            n_ticks: get("n_ticks")?,
            period,
            seg_len,
        })
    }
    /// Changes a tick, on average.
    pub fn density(&self) -> f64 {
        let quiet = 1.0 / (2 + self.line % 4) as f64;
        (1.0 - quiet) / (self.period as f64 * 2.5)
    }
}

impl EdgeSource for SynthEdges {
    fn n_ticks(&self) -> Tick {
        self.n_ticks
    }
    fn initial(&self) -> u8 {
        0
    }
    fn edges_in(&self, t0: Tick, t1: Tick, cap: usize, out: &mut Vec<Tick>) -> bool {
        let t0 = t0.max(0);
        let t1 = t1.min(self.n_ticks);
        if t1 <= t0 {
            return true;
        }
        let mut pushed = 0usize;
        let mut s = t0 / self.seg_len;
        while s * self.seg_len < t1 {
            if let Some(p) = self.seg(s) {
                let base = s * self.seg_len;
                let n_in = self.seg_len / p;
                let mut j = ((t0 - base) / p - 1).max(0);
                while j < n_in {
                    let t = self.edge(s, p, j);
                    if t >= t1 {
                        return true;
                    }
                    if t >= t0 {
                        if pushed == cap {
                            return false;
                        }
                        out.push(t);
                        pushed += 1;
                    }
                    j += 1;
                }
            }
            s += 1;
        }
        true
    }
    fn approx_edges(&self) -> u64 {
        (self.n_ticks as f64 * self.density()) as u64
    }
    fn describe(&self) -> Option<serde_json::Value> {
        Some(serde_json::json!({"synth": {
            "line": self.line, "n_ticks": self.n_ticks, "period": self.period, "seg_len": self.seg_len,
        }}))
    }
    fn mem_bytes(&self) -> usize {
        0
    }
}

/// `n_lines` made-up lines with about `total` changes together, at 1 GHz ticks.
pub fn synth_lines(total: u64, n_lines: usize) -> (Tick, Vec<SynthEdges>) {
    let periods: Vec<Tick> = (0..n_lines).map(|i| 20 << (i % 5)).collect();
    let mk = |n: Tick| -> Vec<SynthEdges> {
        periods
            .iter()
            .enumerate()
            .map(|(i, &p)| SynthEdges {
                line: i as u64,
                n_ticks: n,
                period: p,
                seg_len: p * 4096,
            })
            .collect()
    };
    let probe = mk(1 << 30);
    let per_tick: f64 = probe.iter().map(|l| l.density()).sum();
    let n = ((total as f64) / per_tick).ceil() as Tick;
    (n, mk(n))
}

/// `n` items evenly over [0, n_ticks) (60 % of their slot each), texts like a bus's transactions; a few NACKs and
/// errors.
pub fn fake_track(name: &str, n: usize, n_ticks: Tick) -> Track {
    let slot = fake_slot(n, n_ticks);
    let items = (0..n)
        .map(|i| {
            let f = fake_item(i, slot);
            (f.item, f.full, f.short)
        })
        .collect();
    Track::new(name, items)
}

/// The ticks an item of `fake_track` has.
fn fake_slot(n: usize, n_ticks: Tick) -> Tick {
    (n_ticks / n.max(1) as Tick).max(2)
}

/// An item of `fake_track` and what it stands for.
struct FakeItem {
    item: Item,
    full: String,
    short: String,
    addr: u8,
    write: bool,
    /// its bytes in hex, one after another
    bytes: String,
}

/// Item `i` of `fake_track` (items in order of start, each in a slot of its own).
fn fake_item(i: usize, slot: Tick) -> FakeItem {
    let h = mix(i as u64 ^ 0xA5A5);
    let s = i as Tick * slot + (h % (slot as u64 / 4).max(1)) as Tick;
    let e = s + slot * 6 / 10;
    let addr = [0x48u8, 0x50, 0x68, 0x3c][(h >> 8) as usize % 4];
    let rw = if (h >> 12) & 1 == 0 { 'W' } else { 'R' };
    let nb = 1 + (h >> 16) as usize % 4;
    let bytes: Vec<String> = (0..nb).map(|k| format!("{:02x}", (h >> (20 + 8 * k)) as u8)).collect();
    let status = match (h >> 56) % 200 {
        0 => Status::Error,
        1..=4 => Status::Note,
        5 => Status::Warn,
        _ => Status::Ok,
    };
    let full = format!(
        "{rw} 0x{addr:02x} {}{}",
        bytes.join(" "),
        if status == Status::Note { " NACK" } else { "" }
    );
    let short = format!("{rw}{addr:02x}");
    FakeItem {
        item: Item {
            s,
            e: e.max(s + 1),
            status,
            id: i as u32,
        },
        full,
        short,
        addr,
        write: rw == 'W',
        bytes: bytes.concat(),
    }
}

/// A made-up analog channel: a slow sine with a fast ripple and noise, `n` samples.
pub fn synth_analog(n: usize) -> Vec<f32> {
    (0..n)
        .map(|i| {
            let t = i as f32;
            let noise = (mix(i as u64) % 1000) as f32 / 1000.0 - 0.5;
            1.65 + 1.2 * (t * 2e-5).sin() + 0.2 * (t * 3e-3).sin() + 0.05 * noise
        })
        .collect()
}

/// Lines' changes recorded from levels set in time order.
pub struct Recorder {
    pub level: Vec<u8>,
    pub initial: Vec<u8>,
    pub edges: Vec<Vec<Tick>>,
}

impl Recorder {
    pub fn new(initial: &[u8]) -> Self {
        Recorder {
            level: initial.to_vec(),
            initial: initial.to_vec(),
            edges: vec![vec![]; initial.len()],
        }
    }
    pub fn set(&mut self, line: usize, t: Tick, v: u8) {
        if self.level[line] != v {
            self.level[line] = v;
            let e = &mut self.edges[line];
            // two changes at one tick cancel
            if e.last() == Some(&t) {
                e.pop();
            } else {
                e.push(t);
            }
        }
    }
}

/// An I2C bus's controller and targets at `bit` ticks a bit: transactions of 1-4 bytes to a few addresses, a few
/// NACKed.
pub struct I2cGen {
    pub bit: Tick,
    pub scl: usize,
    pub sda: usize,
    seed: u64,
}

impl I2cGen {
    pub fn new(bit: Tick, scl: usize, sda: usize, seed: u64) -> Self {
        I2cGen { bit, scl, sda, seed }
    }
    fn byte(&self, r: &mut Recorder, t: &mut Tick, v: u8, ack: u8) {
        let b = self.bit;
        for k in (0..8).rev() {
            r.set(self.sda, *t + b / 4, (v >> k) & 1);
            r.set(self.scl, *t + b / 2, 1);
            r.set(self.scl, *t + b, 0);
            *t += b;
        }
        r.set(self.sda, *t + b / 4, ack);
        r.set(self.scl, *t + b / 2, 1);
        r.set(self.scl, *t + b, 0);
        *t += b;
    }
    /// One transaction from tick t; returns the tick after its STOP.
    pub fn transaction(&mut self, r: &mut Recorder, mut t: Tick, i: u64) -> Tick {
        let h = mix(self.seed ^ i);
        let b = self.bit;
        let addr = [0x48u8, 0x50, 0x68, 0x3c, 0x13][(h % 5) as usize];
        let read = (h >> 8) & 1 == 1;
        let nack = (h >> 16).is_multiple_of(50);
        let n = 1 + ((h >> 24) % 4) as usize;
        // START
        r.set(self.sda, t, 0);
        r.set(self.scl, t + b / 2, 0);
        t += b / 2;
        self.byte(r, &mut t, (addr << 1) | read as u8, nack as u8);
        if !nack {
            for k in 0..n {
                let v = (h >> (32 + 8 * (k % 4))) as u8;
                let last = k + 1 == n;
                self.byte(r, &mut t, v, (read && last) as u8);
            }
        }
        // STOP
        r.set(self.sda, t + b / 4, 0);
        r.set(self.scl, t + b / 2, 1);
        r.set(self.sda, t + 3 * b / 4, 1);
        t + b
    }
}

/// A UART's 8N1 characters at `bit` ticks a bit, from tick t; returns the tick after the last stop bit.
pub fn uart_bytes(r: &mut Recorder, line: usize, mut t: Tick, bit: f64, data: &[u8]) -> Tick {
    for &c in data {
        let at = |k: usize| t + (k as f64 * bit).round() as Tick;
        r.set(line, at(0), 0);
        for k in 0..8 {
            r.set(line, at(1 + k), (c >> k) & 1);
        }
        r.set(line, at(9), 1);
        t = at(10);
    }
    t
}

/// `n_items` made-up transactions over [0, n_ticks) as the analysis of one I2C-like claim (its rows as the engine's
/// document gives them), its annotations under line `anchor`.
pub fn fake_analysis(n_items: usize, n_ticks: Tick, anchor: Option<&str>) -> crate::analysis::Analysis {
    let mut b = FakeAnalysis::new(n_items, n_ticks, anchor);
    while b.step(usize::MAX) {}
    b.finish()
}

/// `fake_analysis` made a slice of items at a time (a job's steps: the web's core worker draws frames between
/// them).
pub struct FakeAnalysis {
    n: usize,
    slot: Tick,
    anchor: Option<String>,
    items: Vec<Item>,
    buf: String,
    off: Vec<u32>,
    rows: Vec<serde_json::Value>,
}

impl FakeAnalysis {
    pub fn new(n_items: usize, n_ticks: Tick, anchor: Option<&str>) -> Self {
        FakeAnalysis {
            n: n_items,
            slot: fake_slot(n_items, n_ticks),
            anchor: anchor.map(str::to_string),
            items: Vec::with_capacity(n_items),
            buf: String::new(),
            off: Vec::with_capacity(2 * n_items + 1),
            rows: Vec::with_capacity(n_items),
        }
    }
    /// Up to `k` items more; false once all are made.
    pub fn step(&mut self, k: usize) -> bool {
        let end = self.n.min(self.items.len().saturating_add(k));
        for i in self.items.len()..end {
            let f = fake_item(i, self.slot);
            let it = f.item;
            self.rows
                .push(serde_json::json!({"s": it.s, "e": it.e - 1, "addr": f.addr,
                "rw": if f.write {"write"} else {"read"}, "addr_ack": it.status != Status::Note, "bytes": f.bytes,
                "ok": it.status != Status::Error}));
            self.off.push(self.buf.len() as u32);
            self.buf.push_str(&f.full);
            self.off.push(self.buf.len() as u32);
            self.buf.push_str(&f.short);
            self.items.push(it);
        }
        self.items.len() < self.n
    }
    /// How far it is, 0 to 1.
    pub fn fraction(&self) -> f64 {
        if self.n == 0 {
            1.0
        } else {
            self.items.len() as f64 / self.n as f64
        }
    }
    /// The analysis of the items made (all of them once `step` gave false).
    pub fn finish(mut self) -> crate::analysis::Analysis {
        self.off.push(self.buf.len() as u32);
        self.buf.shrink_to_fit();
        let track = Track::from_parts("transactions", self.items, self.buf, self.off);
        fake_analysis_of(track, self.rows, self.anchor)
    }
}

/// The analysis of one made-up claim: its transactions' track and rows.
fn fake_analysis_of(track: Track, rows: Vec<serde_json::Value>, anchor: Option<String>) -> crate::analysis::Analysis {
    use crate::analysis::{Analysis, Claim, Layer, Origin, Rows, Verdict};
    let layer = Layer {
        name: "transactions".into(),
        rows: Rows::Json(rows),
        track,
        columns: ["addr", "rw", "addr_ack", "bytes", "ok"]
            .iter()
            .map(|s| s.to_string())
            .collect(),
        pin: None,
        restored: 0,
        repaired: 0,
        incomplete: 0,
    };
    let claim = Claim {
        protocol: "i2c (made up)".into(),
        verdict: Verdict::Likely,
        score: 0.5,
        margin: None,
        roles: vec![("scl".into(), "D0".into()), ("sda".into(), "D1".into())],
        anchor,
        items: [(layer.name.clone(), layer.len())].into_iter().collect(),
        layers: vec![layer],
        unread: None,
        bus: None,
        params: serde_json::Value::Null,
        reading: serde_json::Value::Null,
        undersampled: serde_json::Value::Null,
        clock_hz: None,
        clock_ticks: None,
        reads: None,
        unanswered: None,
        parts: vec![],
        measured: vec![],
    };
    Analysis {
        claims: vec![claim],
        origin: Origin::Synth,
        error: None,
        relations: vec![],
        findings: vec![],
        other_lines: vec![],
        tables: vec![],
        segments: None,
        segment: None,
    }
}

/// A recording of an I2C bus (SCL "scl", SDA "sda") at 100 kHz over 10 MHz ticks: `n` transactions with gaps
/// between them, a few NACKed. The real engine reads it.
pub fn i2c_capture(n: u64, seed: u64) -> wireskein_io::Capture {
    let bit = 100; // ticks a bit
    let mut r = Recorder::new(&[1, 1]);
    let mut g = I2cGen::new(bit, 0, 1, seed);
    let mut t = 2_000;
    for i in 0..n {
        t = g.transaction(&mut r, t, i) + 20 * bit;
    }
    let ticks = t + 2_000;
    let lines = ["scl", "sda"]
        .iter()
        .enumerate()
        .map(|(i, name)| wireskein_io::Line {
            name: (*name).into(),
            initial: r.initial[i],
            edges: std::mem::take(&mut r.edges[i]),
            step: 1,
            phase: 0,
            reduction: None,
            acquisition: Default::default(),
        })
        .collect();
    let part = wireskein_io::Part {
        part: 0,
        parts: None,
        ticks,
        tick0: Some(0),
        meta: Default::default(),
        lines,
        events: vec![],
        analog: vec![],
        skipped: vec![],
    };
    wireskein_io::Capture {
        kind: wireskein_io::Kind::WireSkein,
        tick_hz: (10_000_000, 1),
        id: None,
        complete: true,
        lost: vec![],
        layout: "timeline".into(),
        n_parts: 1,
        meta: Default::default(),
        parts: vec![part],
    }
}
