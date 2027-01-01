//! Measurements over a range and every period of a line.
//!
//! - The measurements table ([`Measures`], `Command::Measure`): per line chosen, over the focused view, the selected
//!   range or the whole part ([`Scope`]). A digital line: its edges, frequency, period, duty, high and low widths
//!   (min / mean / max / σ of each). An analog line: min, max, mean, RMS, AC RMS, peak-to-peak, top, base and
//!   amplitude (`top_base`), and its frequency and, on each cycle (min / mean / max / σ of each), period, high and low
//!   widths, duty, rise / fall times between two levels the user sets (10 % and 90 % of its amplitude by default, or
//!   two values), overshoot and undershoot.
//! - Every period ([`Periods`], `Command::Periods`): a digital line's cycles (rising edge to rising edge: the high
//!   width, the low width, the period) as rows, the statistics of each with its jitter (σ and peak-to-peak), and a
//!   histogram of each (binned here, outliers past `OUTLIER_SD` σ marked).
//!
//! Both follow their range: the session works them out again when it changes (`Session::refresh_stats`, after each
//! command). A small range is read at once (up to `INLINE_EDGES` changes / `INLINE_SAMPLES` samples); past that the
//! scan goes on as a job (`JobKind::Measure` / `JobKind::Periods`) from where it stopped, its result taken when it
//! is for the range still asked (a newer range cancels it).

use crate::digital::EdgeSource;
use crate::document::{DLine, Document};
use crate::job::{Job, JobControl, JobId, JobKind, JobOutput, Work};
use crate::limits::{AnalogChecks, Check, Fail, Limit, MeasureSetup, PulseChecks, Quantity};
use crate::time::fmt_freq;
use crate::{Session, Tick};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// The changes read at once before a measurement goes on as a job.
pub const INLINE_EDGES: usize = 200_000;
/// The analog samples read at once before a measurement goes on as a job.
pub const INLINE_SAMPLES: usize = 400_000;
/// The changes (or samples) a measurement worked out at once reads at most (`Session::measure_once`).
pub const ONCE_MAX: usize = 20_000_000;
/// The changes (or samples) a job's step reads.
pub const STEP_EDGES: usize = 1 << 20;
/// The rows of every period kept (the statistics and histograms go on over all of them).
pub const MAX_ROWS: usize = 1_000_000;
/// A value further than this many σ from the mean is an outlier.
pub const OUTLIER_SD: f64 = 3.0;
/// The bins of a histogram by default.
pub const DEFAULT_BINS: usize = 64;
/// Changes read a call of `edges_in`.
const CHUNK: usize = 1 << 16;

/// Over what a measurement goes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Scope {
    /// the focused wave view's window
    #[default]
    View,
    /// the selected range (nothing while none is selected)
    Selection,
    /// the whole part
    Whole,
}

impl Scope {
    /// The text key of its name (`text::tr`).
    pub fn text_key(self) -> &'static str {
        match self {
            Scope::View => "stats.scope_view",
            Scope::Selection => "stats.scope_selection",
            Scope::Whole => "stats.scope_whole",
        }
    }
}

/// The ticks a scope covers in a session (None: no recording, or no selection).
pub fn scope_range(s: &Session, scope: Scope) -> Option<(Tick, Tick)> {
    // (within what is looked at: a view narrowed has its range as the whole)
    let (lo, hi) = s.doc.as_ref()?.bounds();
    let (a, b) = match scope {
        Scope::View => {
            let v = s.view().vp;
            (v.t0.floor() as Tick, v.t1().ceil() as Tick)
        }
        Scope::Selection => s.selection?,
        Scope::Whole => (lo, hi),
    };
    let (a, b) = (a.clamp(lo, hi), b.clamp(lo, hi));
    (b > a).then_some((a, b))
}

/// Count, min, mean, max and σ (of the population) of values.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Stat {
    pub n: u64,
    pub min: f64,
    pub max: f64,
    pub mean: f64,
    pub sd: f64,
}

impl Stat {
    /// max − min (the peak-to-peak jitter of a period).
    pub fn pp(&self) -> f64 {
        self.max - self.min
    }
    /// Whether x is further than `OUTLIER_SD` σ from the mean.
    pub fn outlier(&self, x: f64) -> bool {
        self.n > 2 && self.sd > 0.0 && (x - self.mean).abs() > OUTLIER_SD * self.sd
    }
}

/// Values taken one at a time (Welford's mean and variance).
#[derive(Clone, Copy, Debug, Default)]
pub struct Acc {
    n: u64,
    min: f64,
    max: f64,
    mean: f64,
    m2: f64,
}

impl Acc {
    pub fn push(&mut self, x: f64) {
        if self.n == 0 {
            self.min = x;
            self.max = x;
        } else {
            self.min = self.min.min(x);
            self.max = self.max.max(x);
        }
        self.n += 1;
        let d = x - self.mean;
        self.mean += d / self.n as f64;
        self.m2 += d * (x - self.mean);
    }
    pub fn stat(&self) -> Stat {
        Stat {
            n: self.n,
            min: self.min,
            max: self.max,
            mean: self.mean,
            sd: if self.n > 1 {
                (self.m2 / self.n as f64).max(0.0).sqrt()
            } else {
                0.0
            },
        }
    }
}

/// A histogram of values: `bins` over [lo, hi), what lies outside counted apart (`below`, `above`: outliers past
/// the range, which is the values' own cut to 6 σ about their mean).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Histogram {
    pub lo: f64,
    pub hi: f64,
    pub bins: Vec<u64>,
    pub below: u64,
    pub above: u64,
    /// the statistics of the values (outliers past `OUTLIER_SD` σ of these)
    pub stat: Stat,
}

impl Histogram {
    /// An empty histogram for values with these statistics; `ticks`: the values are whole ticks (a bin is then a
    /// whole number of them, so none is empty for want of a tick).
    pub fn for_stat(stat: Stat, bins: usize, ticks: bool) -> Histogram {
        let bins = bins.clamp(1, 4096);
        if stat.n == 0 {
            return Histogram {
                lo: 0.0,
                hi: 1.0,
                bins: vec![0; bins],
                stat,
                ..Default::default()
            };
        }
        let mut lo = stat.min.max(stat.mean - 6.0 * stat.sd);
        let mut hi = stat.max.min(stat.mean + 6.0 * stat.sd);
        let mut n = bins;
        if ticks {
            lo = lo.floor();
            let span = (hi.floor() - lo + 1.0).max(1.0);
            let w = (span / bins as f64).ceil().max(1.0);
            n = ((span / w).ceil() as usize).max(1);
            hi = lo + w * n as f64;
        } else if hi <= lo {
            let pad = lo.abs().max(1e-12) * 1e-6;
            lo -= pad;
            hi += pad;
        } else {
            // the largest value in the last bin
            hi += (hi - lo) * 1e-9;
        }
        Histogram {
            lo,
            hi,
            bins: vec![0; n],
            below: 0,
            above: 0,
            stat,
        }
    }
    pub fn push(&mut self, x: f64) {
        if x < self.lo {
            self.below += 1;
        } else if x >= self.hi {
            self.above += 1;
        } else {
            let n = self.bins.len();
            let k = (((x - self.lo) / (self.hi - self.lo)) * n as f64) as usize;
            self.bins[k.min(n - 1)] += 1;
        }
    }
    /// The width of a bin.
    pub fn width(&self) -> f64 {
        (self.hi - self.lo) / self.bins.len().max(1) as f64
    }
    /// Where bin k starts.
    pub fn bin_start(&self, k: usize) -> f64 {
        self.lo + k as f64 * self.width()
    }
    /// Whether bin k's middle is an outlier.
    pub fn bin_outlier(&self, k: usize) -> bool {
        self.stat.outlier(self.bin_start(k) + self.width() / 2.0)
    }
    /// The largest count of a bin (outliers past the range included).
    pub fn peak(&self) -> u64 {
        self.bins
            .iter()
            .copied()
            .chain([self.below, self.above])
            .max()
            .unwrap_or(0)
    }
}

// ---------------------------------------------------------------------------------------------------------------
// a digital line

/// What a digital line did over a range.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DigitalStats {
    pub edges: u64,
    pub rising: u64,
    pub falling: u64,
    /// the range's ticks, and how many of them the line was high
    pub span: Tick,
    pub high_time: Tick,
    /// rising edge to rising edge, ticks
    pub period: Stat,
    /// high and low pulses wholly in the range, ticks
    pub high: Stat,
    pub low: Stat,
    /// each whole cycle's high share, 0 to 1
    pub duty: Stat,
}

impl DigitalStats {
    /// 1 / the mean period, Hz (None: no whole period).
    pub fn frequency(&self, tick_hz: f64) -> Option<f64> {
        (self.period.n > 0 && self.period.mean > 0.0).then(|| tick_hz / self.period.mean)
    }
    /// The share of the range the line was high, 0 to 1.
    pub fn high_share(&self) -> f64 {
        if self.span <= 0 {
            0.0
        } else {
            self.high_time as f64 / self.span as f64
        }
    }
}

/// A whole cycle of a digital line: from a rising edge to the next, high then low; ticks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cycle {
    pub start: Tick,
    pub high: Tick,
    pub low: Tick,
    pub period: Tick,
}

/// Which of a cycle's widths.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Width {
    #[default]
    Period,
    High,
    Low,
}

impl Width {
    pub const ALL: [Width; 3] = [Width::Period, Width::High, Width::Low];
    pub fn text_key(self) -> &'static str {
        match self {
            Width::Period => "stats.period",
            Width::High => "stats.high",
            Width::Low => "stats.low",
        }
    }
    fn index(self) -> usize {
        match self {
            Width::Period => 0,
            Width::High => 1,
            Width::Low => 2,
        }
    }
    /// This width of a cycle.
    pub fn of(self, c: &Cycle) -> Tick {
        match self {
            Width::Period => c.period,
            Width::High => c.high,
            Width::Low => c.low,
        }
    }
}

/// A digital line's changes over [a, b) read a chunk at a time: its statistics, and as asked its cycles (up to
/// `MAX_ROWS`) or its widths into histograms.
pub struct PulseScan {
    src: Arc<dyn EdgeSource>,
    b: Tick,
    pos: Tick,
    level: u8,
    last_t: Tick,
    last_rise: Option<Tick>,
    last_fall: Option<Tick>,
    acc: [Acc; 4],
    st: DigitalStats,
    rows: Option<Vec<Cycle>>,
    /// rows past `MAX_ROWS` not kept
    pub truncated: bool,
    hist: Option<[Histogram; 3]>,
    buf: Vec<Tick>,
    done: bool,
    /// the limits checked on each pulse and cycle, and the failures found (`limits`)
    pub checks: Option<Box<crate::limits::PulseChecks>>,
}

impl PulseScan {
    /// The scan of a line over [a, b); `rows`: its cycles kept.
    pub fn new(line: &DLine, a: Tick, b: Tick, rows: bool) -> PulseScan {
        let level = crate::measure::level_before(line, a);
        PulseScan {
            src: line.src.clone(),
            b,
            pos: a,
            level,
            last_t: a,
            last_rise: None,
            last_fall: None,
            acc: Default::default(),
            st: DigitalStats {
                span: b - a,
                ..Default::default()
            },
            rows: rows.then(Vec::new),
            truncated: false,
            hist: None,
            buf: vec![],
            done: b <= a,
            checks: None,
        }
    }
    /// The same scan again, its widths put into histograms made for the statistics a first scan found.
    pub fn histograms(line: &DLine, a: Tick, b: Tick, first: &DigitalStats, bins: usize) -> PulseScan {
        let mut s = PulseScan::new(line, a, b, false);
        s.hist = Some([
            Histogram::for_stat(first.period, bins, true),
            Histogram::for_stat(first.high, bins, true),
            Histogram::for_stat(first.low, bins, true),
        ]);
        s
    }
    pub fn is_done(&self) -> bool {
        self.done
    }
    /// How far it has read, 0 to 1.
    pub fn fraction(&self) -> f64 {
        let span = self.st.span.max(1) as f64;
        if self.done {
            1.0
        } else {
            1.0 - (self.b - self.pos) as f64 / span
        }
    }
    fn width(&mut self, w: Width, x: Tick) {
        let x = x as f64;
        match &mut self.hist {
            Some(h) => h[w.index()].push(x),
            None => self.acc[w.index()].push(x),
        }
    }
    fn edge(&mut self, e: Tick) {
        if self.level == 1 {
            self.st.high_time += e - self.last_t;
        }
        self.level ^= 1;
        self.last_t = e;
        self.st.edges += 1;
        if self.level == 1 {
            self.st.rising += 1;
            if let Some(f) = self.last_fall {
                self.width(Width::Low, e - f);
                if let Some(c) = &mut self.checks {
                    c.check(Quantity::Low, f, e, (e - f) as f64);
                }
            }
            if let Some(r) = self.last_rise {
                self.width(Width::Period, e - r);
                if let Some(c) = &mut self.checks {
                    c.check(Quantity::Period, r, e, (e - r) as f64);
                }
                if let Some(f) = self.last_fall.filter(|&f| f > r) {
                    let c = Cycle {
                        start: r,
                        high: f - r,
                        low: e - f,
                        period: e - r,
                    };
                    if self.hist.is_none() {
                        let duty = c.high as f64 / c.period.max(1) as f64;
                        self.acc[3].push(duty);
                        if let Some(k) = &mut self.checks {
                            k.check(Quantity::Duty, r, e, duty);
                        }
                    }
                    if let Some(rows) = &mut self.rows {
                        if rows.len() < MAX_ROWS {
                            rows.push(c);
                        } else {
                            self.truncated = true;
                        }
                    }
                }
            }
            self.last_rise = Some(e);
        } else {
            self.st.falling += 1;
            if let Some(r) = self.last_rise {
                self.width(Width::High, e - r);
                if let Some(c) = &mut self.checks {
                    c.check(Quantity::High, r, e, (e - r) as f64);
                }
            }
            self.last_fall = Some(e);
        }
    }
    /// Reads up to about `budget` changes; the changes read.
    pub fn step(&mut self, budget: usize) -> usize {
        let mut read = 0;
        while !self.done && read < budget {
            self.buf.clear();
            let cap = CHUNK.min(budget - read).max(1);
            let whole = self.src.edges_in(self.pos, self.b, cap, &mut self.buf);
            let buf = std::mem::take(&mut self.buf);
            for &e in &buf {
                self.edge(e);
            }
            read += buf.len();
            self.pos = if whole {
                self.b
            } else {
                buf.last().map(|&e| e + 1).unwrap_or(self.b)
            };
            self.buf = buf;
            if whole || self.pos >= self.b {
                if self.level == 1 {
                    self.st.high_time += self.b - self.last_t;
                }
                self.done = true;
            }
        }
        read
    }
    /// What it found (once done).
    pub fn stats(&self) -> DigitalStats {
        let mut s = self.st;
        s.period = self.acc[0].stat();
        s.high = self.acc[1].stat();
        s.low = self.acc[2].stat();
        s.duty = self.acc[3].stat();
        s
    }
    pub fn take_rows(&mut self) -> Vec<Cycle> {
        self.rows.take().unwrap_or_default()
    }
    pub fn take_histograms(&mut self) -> Option<[Histogram; 3]> {
        self.hist.take()
    }
}

// ---------------------------------------------------------------------------------------------------------------
// an analog line

/// The two levels an analog line's rise and fall are timed between (its frequency is counted at their middle, the
/// two levels its hysteresis): shares of its amplitude in the measured stretch, base to top (0.1 and 0.9 by default;
/// `top_base`: a line that dwells at neither, its least to most), shares of its vertical scale as shown, or values.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Levels {
    pub lo: f64,
    pub hi: f64,
    /// lo and hi are values in the line's unit (else shares, 0 to 1)
    pub absolute: bool,
    /// shares of each line's vertical scale as shown (its range set, else its data's least and most: what its lane
    /// spans), not of its range in the stretch measured
    #[serde(default)]
    pub of_view: bool,
}

impl Default for Levels {
    fn default() -> Self {
        Levels {
            lo: 0.1,
            hi: 0.9,
            absolute: false,
            of_view: false,
        }
    }
}

impl Levels {
    /// Refused: levels that are not two numbers apart, shares outside 0 to 1.
    pub fn check(&self) -> Result<(), String> {
        if !(self.lo.is_finite() && self.hi.is_finite()) || self.lo == self.hi {
            return Err("two different levels".into());
        }
        if !self.absolute && !((0.0..=1.0).contains(&self.lo) && (0.0..=1.0).contains(&self.hi)) {
            return Err("levels as shares are 0 to 1".into());
        }
        Ok(())
    }

    /// As typed in a measurements table's row (`parse`): "10..90%" shares of the range, "10..90% view" shares of
    /// the scale shown, "0.2..0.8" values.
    pub fn text(&self) -> String {
        let n = |x: f64| {
            let s = format!("{:.6}", x);
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        };
        if self.absolute {
            format!("{}..{}", n(self.lo), n(self.hi))
        } else {
            let view = if self.of_view { " view" } else { "" };
            format!("{}..{}%{view}", n(self.lo * 100.0), n(self.hi * 100.0))
        }
    }

    /// Levels as typed (`text`'s forms; "%view" too); `Some(None)` when empty (every line's), None when not so.
    pub fn parse(text: &str) -> Option<Option<Levels>> {
        let t = text.trim();
        if t.is_empty() {
            return Some(None);
        }
        let (t, of_view) = match t.strip_suffix("view") {
            Some(r) => (r.trim_end(), true),
            None => (t, false),
        };
        let (t, share) = match t.strip_suffix('%') {
            Some(r) => (r.trim_end(), true),
            None => (t, false),
        };
        if of_view && !share {
            return None;
        }
        let (a, b) = t.split_once("..")?;
        let num = |x: &str| x.trim().parse::<f64>().ok().filter(|v| v.is_finite());
        let (lo, hi) = (num(a)?, num(b)?);
        let l = if share {
            Levels {
                lo: lo / 100.0,
                hi: hi / 100.0,
                absolute: false,
                of_view,
            }
        } else {
            Levels {
                lo,
                hi,
                absolute: true,
                of_view: false,
            }
        };
        l.check().ok()?;
        Some(Some(l))
    }

    /// The levels of a line whose vertical scale shown is `scale` (`of_view`: as values there; else as they are).
    pub fn on_scale(self, scale: Option<[f64; 2]>) -> Levels {
        match scale {
            Some([a, b]) if self.of_view && !self.absolute => Levels {
                lo: a + self.lo * (b - a),
                hi: a + self.hi * (b - a),
                absolute: true,
                of_view: false,
            },
            _ => self,
        }
    }
}

/// What an analog line did over a range.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AnalogStats {
    pub n: u64,
    pub min: f64,
    pub max: f64,
    pub mean: f64,
    pub rms: f64,
    /// the RMS about the mean (the samples' σ: what is left with the mean taken off)
    #[serde(default)]
    pub ac_rms: f64,
    /// the top and the base: the most common value in the upper and the lower half of the range (`top_base`; a line
    /// that dwells at neither, the most and the least)
    #[serde(default)]
    pub top: f64,
    #[serde(default)]
    pub base: f64,
    /// the levels the rise and fall were timed between, in the line's unit
    pub lo_level: f64,
    pub hi_level: f64,
    /// lo to hi, hi to lo, mid crossing to the next going the same way; ticks
    pub rise: Stat,
    pub fall: Stat,
    pub period: Stat,
    /// each high and low pulse, from a crossing of the levels' middle to the next the other way (each a whole rise
    /// or fall through both levels); ticks
    #[serde(default)]
    pub high: Stat,
    #[serde(default)]
    pub low: Stat,
    /// each cycle's high share, rise to rise at the middle
    #[serde(default)]
    pub duty: Stat,
    /// each high's most above the top and each low's most below the base, as shares of the amplitude (0 when it
    /// stays within)
    #[serde(default)]
    pub overshoot: Stat,
    #[serde(default)]
    pub undershoot: Stat,
}

impl AnalogStats {
    pub fn pp(&self) -> f64 {
        self.max - self.min
    }
    /// The top less the base.
    pub fn amplitude(&self) -> f64 {
        self.top - self.base
    }
    pub fn frequency(&self, tick_hz: f64) -> Option<f64> {
        (self.period.n > 0 && self.period.mean > 0.0).then(|| tick_hz / self.period.mean)
    }
}

/// The bins of the histogram the top and the base are read from.
pub const TOP_BINS: usize = 256;

/// The top and the base of values counted in bins from `min` to `max` (each bin's count and the sum of its values):
/// in each half, the mean of the values in its fullest bin (the outermost of equal ones) when that holds at least
/// twice the half's mean count (the line dwells there, as a square wave or a pulse at its levels), else the most
/// (top) or the least (base): an oscilloscope's histogram method.
pub fn top_base(bins: &[(u64, f64)], min: f64, max: f64) -> (f64, f64) {
    let n = bins.len();
    if n < 2 || max <= min {
        return (max, min);
    }
    let half = n / 2;
    let mode = |r: std::ops::Range<usize>, up: bool| {
        let total: u64 = bins[r.clone()].iter().map(|b| b.0).sum();
        let len = r.len() as u64;
        let mut best: Option<usize> = None;
        for k in r {
            let (c, b) = (bins[k].0, best.map_or(0, |b| bins[b].0));
            if best.is_none() || c > b || (up && c == b) {
                best = Some(k);
            }
        }
        match best.map(|k| bins[k]) {
            Some((c, sum)) if total > 0 && c * len >= 2 * total => sum / c as f64,
            _ if up => max,
            _ => min,
        }
    };
    (mode(half..n, true), mode(0..half, false))
}

/// An analog line's samples over a range (copied: a job holds them), read in three passes: the values, a histogram
/// of them (the top and the base), then the crossings of the levels.
pub struct AnalogScan {
    values: Arc<[f32]>,
    /// the tick of values[0] and ticks a sample
    t0: f64,
    dt: f64,
    levels: Levels,
    pass: u8,
    i: usize,
    acc: Acc,
    sumsq: f64,
    lo: f64,
    hi: f64,
    mid: f64,
    lo_up: Option<f64>,
    hi_down: Option<f64>,
    mid_up: Option<f64>,
    mid_down: Option<f64>,
    last_rise_mid: Option<f64>,
    last_fall_mid: Option<f64>,
    rise: Acc,
    fall: Acc,
    period: Acc,
    high: Acc,
    low: Acc,
    duty: Acc,
    /// the histogram of the values (the second pass), and the top and the base read from it
    bins: Vec<(u64, f64)>,
    top: f64,
    base: f64,
    /// the most of the high going on and the tick it rose, the least of the low going on and the tick it fell
    peak: Option<(f64, f64)>,
    trough: Option<(f64, f64)>,
    overshoot: Acc,
    undershoot: Acc,
    /// the samples of the minimum and the maximum
    argmin: usize,
    argmax: usize,
    /// the limits checked on each rise, fall and period, and the failures found (`limits`)
    pub checks: Option<Box<AnalogChecks>>,
}

impl AnalogScan {
    /// The scan of analog line `k` of a document over ticks [a, b).
    pub fn new(doc: &Document, k: usize, a: Tick, b: Tick, levels: Levels) -> Option<AnalogScan> {
        let l = doc.analog.get(k)?;
        let n = l.values.len();
        let s0 = (((a as f64 - l.t0) / l.dt).ceil().max(0.0) as usize).min(n);
        let s1 = (((b as f64 - l.t0) / l.dt).ceil().max(0.0) as usize).min(n);
        let values: Arc<[f32]> = l.values[s0..s1.max(s0)].iter().map(|&v| l.map(v)).collect();
        Some(AnalogScan {
            values,
            t0: l.t0 + s0 as f64 * l.dt,
            dt: l.dt,
            levels,
            pass: 0,
            i: 0,
            acc: Acc::default(),
            sumsq: 0.0,
            lo: 0.0,
            hi: 0.0,
            mid: 0.0,
            lo_up: None,
            hi_down: None,
            mid_up: None,
            mid_down: None,
            last_rise_mid: None,
            last_fall_mid: None,
            rise: Acc::default(),
            fall: Acc::default(),
            period: Acc::default(),
            high: Acc::default(),
            low: Acc::default(),
            duty: Acc::default(),
            bins: vec![],
            top: 0.0,
            base: 0.0,
            peak: None,
            trough: None,
            overshoot: Acc::default(),
            undershoot: Acc::default(),
            argmin: 0,
            argmax: 0,
            checks: None,
        })
    }
    /// The tick of sample i (of the range's).
    pub fn tick_of(&self, i: usize) -> f64 {
        self.t0 + i as f64 * self.dt
    }
    /// The samples of the minimum and the maximum (once read).
    pub fn extremes(&self) -> (usize, usize) {
        (self.argmin, self.argmax)
    }
    pub fn len(&self) -> usize {
        self.values.len()
    }
    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }
    pub fn is_done(&self) -> bool {
        self.pass >= 3
    }
    pub fn fraction(&self) -> f64 {
        let n = self.values.len().max(1) as f64;
        ((self.pass.min(3) as f64) + self.i as f64 / n) / 3.0
    }
    fn begin_crossings(&mut self) {
        // shares of the amplitude, base to top (as an oscilloscope's 10 % to 90 %: an overshoot or a spike not
        // moving them; a line that dwells at neither, its least to most)
        let (lo, hi) = if self.levels.absolute {
            (self.levels.lo, self.levels.hi)
        } else {
            let r = self.top - self.base;
            (self.base + self.levels.lo * r, self.base + self.levels.hi * r)
        };
        let (lo, hi) = (lo.min(hi), lo.max(hi));
        self.lo = lo;
        self.hi = hi;
        self.mid = (lo + hi) / 2.0;
    }
    /// Reads up to `budget` samples; the samples read.
    pub fn step(&mut self, budget: usize) -> usize {
        let n = self.values.len();
        let mut read = 0;
        while self.pass < 3 && read < budget {
            let end = (self.i + budget - read).min(n);
            if self.pass == 0 {
                for (k, &v) in self.values[self.i..end].iter().enumerate() {
                    if v.is_finite() {
                        let x = v as f64;
                        if self.acc.n == 0 || x < self.acc.min {
                            self.argmin = self.i + k;
                        }
                        if self.acc.n == 0 || x > self.acc.max {
                            self.argmax = self.i + k;
                        }
                        self.acc.push(x);
                        self.sumsq += x * x;
                    }
                }
            } else if self.pass == 1 {
                let (min, k) = (self.acc.min, TOP_BINS as f64 / (self.acc.max - self.acc.min));
                for &v in &self.values[self.i..end] {
                    if v.is_finite() {
                        let b = (((v as f64 - min) * k) as usize).min(TOP_BINS - 1);
                        self.bins[b].0 += 1;
                        self.bins[b].1 += v as f64;
                    }
                }
            } else {
                for i in self.i.max(1)..end {
                    self.cross(i);
                }
            }
            read += end - self.i;
            self.i = end;
            if self.i >= n {
                self.pass += 1;
                self.i = 0;
                let s = self.acc.stat();
                if self.pass == 1 {
                    if s.pp() <= 0.0 {
                        // a flat line (or none): its top and base its value, no histogram; its crossings only of
                        // levels given as values
                        (self.top, self.base) = (s.max, s.min);
                        if self.levels.absolute {
                            self.pass = 2;
                            self.begin_crossings();
                        } else {
                            self.pass = 3;
                        }
                    } else {
                        self.bins = vec![(0, 0.0); TOP_BINS];
                    }
                } else if self.pass == 2 {
                    (self.top, self.base) = top_base(&self.bins, s.min, s.max);
                    self.bins = vec![];
                    self.begin_crossings();
                }
            }
        }
        read
    }
    /// The crossings between samples i − 1 and i.
    fn cross(&mut self, i: usize) {
        let (v0, v1) = (self.values[i - 1] as f64, self.values[i] as f64);
        if !(v0.is_finite() && v1.is_finite()) || v0 == v1 {
            return;
        }
        let t0 = self.t0 + (i - 1) as f64 * self.dt;
        let at = |lvl: f64| t0 + (lvl - v0) / (v1 - v0) * self.dt;
        let amp = (self.top - self.base).max(f64::MIN_POSITIVE);
        if let Some((p, _)) = &mut self.peak {
            *p = p.max(v1);
        }
        if let Some((p, _)) = &mut self.trough {
            *p = p.min(v1);
        }
        if v1 > v0 {
            if v0 < self.lo && v1 >= self.lo {
                self.lo_up = Some(at(self.lo));
            }
            if v0 < self.mid && v1 >= self.mid {
                self.mid_up = Some(at(self.mid));
            }
            if v0 < self.hi && v1 >= self.hi {
                if let Some(t) = self.lo_up.take() {
                    let th = at(self.hi);
                    self.rise.push(th - t);
                    if let Some(c) = &mut self.checks {
                        c.check(Quantity::Rise, t, th);
                    }
                    // the low before it ended: how far below the base it went
                    if let Some((least, from)) = self.trough.take() {
                        let x = ((self.base - least) / amp).max(0.0);
                        self.undershoot.push(x);
                        if let Some(c) = &mut self.checks {
                            c.check_value(Quantity::Undershoot, from, t, x);
                        }
                    }
                    self.peak = Some((v1, th));
                    if let Some(m) = self.mid_up {
                        if let Some(f) = self.last_fall_mid.filter(|&f| f < m) {
                            self.low.push(m - f);
                            if let Some(c) = &mut self.checks {
                                c.check(Quantity::Low, f, m);
                            }
                        }
                        if let Some(p) = self.last_rise_mid {
                            self.period.push(m - p);
                            if let Some(c) = &mut self.checks {
                                c.check(Quantity::Period, p, m);
                            }
                            if let Some(f) = self.last_fall_mid.filter(|&f| f > p && f < m) {
                                let x = (f - p) / (m - p);
                                self.duty.push(x);
                                if let Some(c) = &mut self.checks {
                                    c.check_value(Quantity::Duty, p, m, x);
                                }
                            }
                        }
                        self.last_rise_mid = Some(m);
                    }
                }
                self.hi_down = None;
            }
        } else {
            if v0 > self.hi && v1 <= self.hi {
                self.hi_down = Some(at(self.hi));
            }
            if v0 > self.mid && v1 <= self.mid {
                self.mid_down = Some(at(self.mid));
            }
            if v0 > self.lo && v1 <= self.lo {
                if let Some(t) = self.hi_down.take() {
                    let tl = at(self.lo);
                    self.fall.push(tl - t);
                    if let Some(c) = &mut self.checks {
                        c.check(Quantity::Fall, t, tl);
                    }
                    // the high before it ended: how far above the top it went
                    if let Some((most, from)) = self.peak.take() {
                        let x = ((most - self.top) / amp).max(0.0);
                        self.overshoot.push(x);
                        if let Some(c) = &mut self.checks {
                            c.check_value(Quantity::Overshoot, from, t, x);
                        }
                    }
                    self.trough = Some((v1, tl));
                    if let Some(f) = self.mid_down {
                        if let Some(r) = self.last_rise_mid.filter(|&r| r < f) {
                            self.high.push(f - r);
                            if let Some(c) = &mut self.checks {
                                c.check(Quantity::High, r, f);
                            }
                        }
                        self.last_fall_mid = Some(f);
                    }
                }
                self.lo_up = None;
            }
        }
    }
    pub fn stats(&self) -> AnalogStats {
        let s = self.acc.stat();
        AnalogStats {
            n: s.n,
            min: s.min,
            max: s.max,
            mean: s.mean,
            rms: if s.n > 0 { (self.sumsq / s.n as f64).sqrt() } else { 0.0 },
            ac_rms: s.sd,
            top: self.top,
            base: self.base,
            lo_level: self.lo,
            hi_level: self.hi,
            rise: self.rise.stat(),
            fall: self.fall.stat(),
            period: self.period.stat(),
            high: self.high.stat(),
            low: self.low.stat(),
            duty: self.duty.stat(),
            overshoot: self.overshoot.stat(),
            undershoot: self.undershoot.stat(),
        }
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the measurements table

/// A line's row of the measurements table.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum LineStats {
    Digital(DigitalStats),
    Analog(AnalogStats),
    /// a bus's value (`busval`): over each stretch of a parallel bus, or each word of a layer
    Bus(BusStats),
    /// an item of one's own (`custom`)
    Custom(crate::custom::CustomStats),
}

/// A bus's values over a range: one a stretch of a parallel bus (between its changes), or one a word.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct BusStats {
    pub value: Stat,
    /// words of a layer (else stretches of a parallel bus)
    pub words: bool,
}

/// A bus measured, as a table's key holds it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum KeyBus {
    Lines(Vec<usize>),
    Words {
        claim: usize,
        layer: usize,
        field: Option<String>,
    },
}

/// The measurements of the lines chosen over a range.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MeasureTable {
    pub range: (Tick, Tick),
    /// (the line's name, its unit (analog), what it did)
    pub lines: Vec<(String, String, LineStats)>,
    /// each limit set on a line measured, checked (`limits`)
    #[serde(default)]
    pub checks: Vec<Check>,
    /// the failures of the limits in time (up to `limits::MAX_FAILS`)
    #[serde(default)]
    pub fails: Vec<Fail>,
    /// every failure counted
    #[serde(default)]
    pub fails_total: u64,
}

impl MeasureTable {
    /// The check of a line's quantity, if a limit is set on it.
    pub fn check(&self, line: &str, q: Quantity) -> Option<&Check> {
        self.checks.iter().find(|c| c.line == line && c.quantity == q)
    }
}

/// What a measurements table is worked out for: the recording, the range, the lines, the levels, the limits.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MeasureKey {
    lines: (u64, u64),
    range: (Tick, Tick),
    digital: Vec<usize>,
    analog: Vec<usize>,
    /// each analog line's levels (`analog`'s order): its own or every line's, on its vertical scale shown when
    /// they are shares of it (`Levels::on_scale`)
    levels: Vec<Levels>,
    limits: Vec<(String, Quantity, Limit)>,
    tick_hz: f64,
    /// the buses measured: their names on the screen and where their values come from
    buses: Vec<(String, KeyBus)>,
    analysis_gen: u64,
    /// the items of one's own and the providers there are to work them out
    custom: Vec<crate::custom::Custom>,
    providers: Vec<String>,
}

/// The measurements table's settings and what it found (`Session::measures`).
#[derive(Clone, Debug, Default)]
pub struct Measures {
    /// worked out at all (a frontend turns it on while its panel is shown: it follows every move of the view)
    pub on: bool,
    pub scope: Scope,
    /// the lines measured by name, digital and analog (None: every line)
    pub lines: Option<Vec<String>>,
    /// the last table worked out (for `key`; while a job works out a newer one, the one before)
    pub table: Option<MeasureTable>,
    pub(crate) key: Option<MeasureKey>,
    /// the job working the table out, if any
    pub job: Option<JobId>,
    /// the quantities shown of each line and the limits set (kept with the recording: `view/measures.json`)
    pub setup: MeasureSetup,
    /// the failure gone to last (an index of the table's `fails`)
    pub cur_fail: Option<usize>,
    /// what works the items of one's own out (`custom`: the expressions', then those put beside it)
    pub providers: crate::custom::Providers,
}

/// A change of the measurements table (`Command::Measure`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum MeasureCmd {
    /// worked out (while a panel shows it) or not
    On(bool),
    Scope(Scope),
    /// the lines measured (None: every line)
    Lines(Option<Vec<String>>),
    /// a line measured or not
    Line {
        name: String,
        on: bool,
    },
    /// the levels of every line without its own (kept in the setup)
    Levels(Levels),
    /// an analog line's own levels (None: those of every line again; kept in the setup)
    LineLevels {
        line: String,
        levels: Option<Levels>,
    },
    /// an analog line's own levels as typed in its row of the table (`Levels::parse`: "10..90%", "10..90% view",
    /// "0.2..0.8"; empty: every line's)
    LineLevelsText {
        line: String,
        text: String,
    },
    /// the quantities shown of a line (None: all of them)
    Shown {
        line: String,
        quantities: Option<Vec<Quantity>>,
    },
    /// a quantity of a line shown or not
    Show {
        line: String,
        quantity: Quantity,
        on: bool,
    },
    /// a limit of a line's quantity, in its unit (None: none)
    Limit {
        line: String,
        quantity: Quantity,
        limit: Option<Limit>,
    },
    /// the same typed ("20us", "45 %", "50 kHz", "3.3 V"; empty: no minimum / maximum)
    LimitText {
        line: String,
        quantity: Quantity,
        min: String,
        max: String,
    },
    /// what is shown and the limits of every line at once
    Setup(MeasureSetup),
    /// a bus's value measured (a row of its own, named as `Session::bus_label` calls it) or not; kept in the setup
    Bus {
        source: crate::busval::BusSource,
        on: bool,
    },
    /// the next / previous failure of a limit (from the one gone to last, else from the view's centre) shown
    NextFail,
    PrevFail,
    /// a failure (an index of the table's `fails`) shown
    ShowFail(usize),
    /// an item of one's own added, or put in place of the one of its name (kept in the setup; `custom`)
    Custom(crate::custom::Custom),
    /// an item of one's own taken away, with its limit
    RemoveCustom(String),
}

/// The measurements of some lines over a range, a line at a time (a job's work, or read at once).
pub struct MeasureWork {
    range: (Tick, Tick),
    items: Vec<(String, String, Item)>,
    k: usize,
    out: Option<MeasureTable>,
    limits: Vec<(String, Quantity, Limit)>,
    tick_hz: f64,
    /// the table's values the items of one's own read (once the lines are done), and the items worked out
    known: Option<crate::custom::Known>,
    /// the order `items` are worked out in (the lines, then each item after those it reads)
    order: Vec<usize>,
    /// every item of one's own's name
    names: Vec<String>,
}

enum Item {
    Digital(Box<PulseScan>),
    Analog(Box<AnalogScan>),
    Bus(Box<BusScan>),
    Custom(Box<CustomScan>),
}

/// An item of one's own over a range: the cycles of its line read first when it is on each, then its values.
struct CustomScan {
    range: (Tick, Tick),
    /// a digital line's cycles, read in steps
    basis: Option<Box<PulseScan>>,
    /// an analog line's cycles, found at once (`analog_cycles`)
    cycles: Option<Vec<(Tick, Tick)>>,
    prepared: Option<Box<dyn crate::custom::Prepared>>,
    limit: Option<Limit>,
    st: crate::custom::CustomStats,
    checked: u64,
    failed: u64,
    fails: Vec<(Tick, Tick, f64)>,
    done: bool,
    /// its cycles' line, and its value in each window once worked out (for the items that read it)
    each: Option<String>,
    values: Vec<f64>,
}

impl CustomScan {
    fn new(
        doc: &Document,
        item: &crate::custom::Custom,
        providers: &crate::custom::Providers,
        range: (Tick, Tick),
        limit: Option<Limit>,
    ) -> CustomScan {
        let mut sc = CustomScan {
            range,
            basis: None,
            cycles: None,
            prepared: None,
            limit,
            st: crate::custom::CustomStats {
                each: item.each.is_some(),
                ..Default::default()
            },
            checked: 0,
            failed: 0,
            fails: vec![],
            done: false,
            each: item.each.clone(),
            values: vec![],
        };
        let made = (|| {
            let p = providers
                .find(&item.provider)
                .ok_or_else(|| format!("no provider {} here", item.provider))?;
            if let Some(n) = &item.each {
                if let Some(i) = doc.line_index(n) {
                    sc.basis = Some(Box::new(PulseScan::new(&doc.lines[i], range.0, range.1, true)));
                } else if let Some(a) = doc.analog.iter().find(|a| a.name == *n) {
                    sc.cycles = Some(analog_cycles(a, range));
                } else {
                    return Err(format!("{n}: each cycle of a digital or an analog line"));
                }
            }
            p.prepare(item, doc, range)
        })();
        match made {
            Ok(p) => sc.prepared = Some(p),
            Err(e) => {
                sc.st.error = Some(e);
                sc.basis = None;
                sc.done = true;
            }
        }
        sc
    }
    fn is_done(&self) -> bool {
        self.done
    }
    fn fraction(&self) -> f64 {
        match &self.basis {
            _ if self.done => 1.0,
            Some(b) => b.fraction() * 0.5,
            None => 0.0,
        }
    }
    fn step(&mut self, budget: usize, tick_hz: f64, known: &crate::custom::Known) -> usize {
        if self.done {
            return 0;
        }
        if let Some(b) = &mut self.basis
            && !b.is_done()
        {
            return b.step(budget);
        }
        let windows: Vec<(Tick, Tick)> = match (&mut self.basis, self.cycles.take()) {
            (Some(b), _) => b.take_rows().iter().map(|c| (c.start, c.start + c.period)).collect(),
            (None, Some(c)) => c,
            (None, None) => vec![self.range],
        };
        let got = self.prepared.as_mut().map(|p| p.values(&windows, tick_hz, known));
        self.done = true;
        self.basis = None;
        self.prepared = None;
        match got {
            Some(Ok(vs)) => {
                let mut acc = Acc::default();
                self.st.windows = windows.len() as u64;
                for (&(a, b), &x) in windows.iter().zip(&vs) {
                    if x.is_finite() {
                        acc.push(x);
                    } else {
                        self.st.nan += 1;
                    }
                    if let Some(l) = self.limit {
                        self.checked += 1;
                        if !(x.is_finite() && l.holds(x)) {
                            self.failed += 1;
                            if self.fails.len() < crate::limits::MAX_FAILS {
                                self.fails.push((a, b, x));
                            }
                        }
                    }
                }
                self.st.value = acc.stat();
                self.values = vs;
            }
            Some(Err(e)) => self.st.error = Some(e),
            None => {}
        }
        windows.len().max(1)
    }
    /// What it found, as the items that read it see it.
    fn known(&self, name: &str) -> crate::custom::KnownItem {
        crate::custom::KnownItem {
            name: name.into(),
            each: self.each.clone(),
            values: self.values.clone(),
            value: (self.st.value.n > 0).then_some(self.st.value.mean),
            error: self.st.error.clone(),
        }
    }
}

/// The cycles of an analog line over ticks [a, b), an item of one's own's windows on it: from a rising crossing of
/// the middle of its least and most there to the next (`AnalogLine::crossings`, with its hysteresis of a tenth of
/// the swing, as the persistence's and Autoset's period), each at the first sample past the middle. None (no swing,
/// fewer than two crossings): no cycle.
pub fn analog_cycles(a: &crate::analog::AnalogLine, (t0, t1): (Tick, Tick)) -> Vec<(Tick, Tick)> {
    let n = a.values.len();
    if a.dt <= 0.0 {
        return vec![];
    }
    let s0 = (((t0 as f64 - a.t0) / a.dt).ceil().max(0.0) as usize).min(n);
    let s1 = (((t1 as f64 - a.t0) / a.dt).ceil().max(0.0) as usize).min(n);
    let ups: Vec<Tick> = a
        .crossings(s0, s1, false, None)
        .unwrap_or_default()
        .into_iter()
        .map(|k| (a.t0 + k as f64 * a.dt).ceil() as Tick)
        .collect();
    ups.windows(2).map(|w| (w[0], w[1])).collect()
}

/// A line's quantity over the range as the table found it (a quantity of each cycle: its mean), for an item of
/// one's own's `LINE.QUANTITY`.
pub(crate) fn quantity_value(st: &LineStats, q: Quantity, hz: f64) -> Option<f64> {
    let mean = |s: &Stat, k: f64| (s.n > 0).then(|| s.mean / k);
    match st {
        LineStats::Digital(d) => match q {
            Quantity::Edges => Some(d.edges as f64),
            Quantity::Frequency => d.frequency(hz),
            Quantity::HighShare => (d.span > 0).then(|| d.high_share()),
            Quantity::Period => mean(&d.period, hz),
            Quantity::High => mean(&d.high, hz),
            Quantity::Low => mean(&d.low, hz),
            Quantity::Duty => mean(&d.duty, 1.0),
            _ => None,
        },
        LineStats::Analog(a) => {
            let has = a.n > 0;
            match q {
                Quantity::Min => has.then_some(a.min),
                Quantity::Max => has.then_some(a.max),
                Quantity::Mean => has.then_some(a.mean),
                Quantity::Rms => has.then_some(a.rms),
                Quantity::Pp => has.then_some(a.pp()),
                Quantity::AcRms => has.then_some(a.ac_rms),
                Quantity::Top => has.then_some(a.top),
                Quantity::Base => has.then_some(a.base),
                Quantity::Amplitude => has.then_some(a.amplitude()),
                Quantity::Frequency => a.frequency(hz),
                Quantity::Period => mean(&a.period, hz),
                Quantity::High => mean(&a.high, hz),
                Quantity::Low => mean(&a.low, hz),
                Quantity::Duty => mean(&a.duty, 1.0),
                Quantity::Rise => mean(&a.rise, hz),
                Quantity::Fall => mean(&a.fall, hz),
                Quantity::Overshoot => mean(&a.overshoot, 1.0),
                Quantity::Undershoot => mean(&a.undershoot, 1.0),
                _ => None,
            }
        }
        LineStats::Bus(b) => (q == Quantity::Value).then(|| mean(&b.value, 1.0)).flatten(),
        LineStats::Custom(c) => (q == Quantity::Custom && c.value.n > 0).then_some(c.value.mean),
    }
}

/// A bus's values over a range, each checked against its limit.
struct BusScan {
    scan: Option<crate::busval::StretchScan>,
    a: Tick,
    acc: Acc,
    words: bool,
    limit: Option<Limit>,
    checked: u64,
    failed: u64,
    fails: Vec<(Tick, Tick, u64)>,
}

impl BusScan {
    fn new(doc: &Document, bus: &KeyBus, a: Tick, b: Tick, limit: Option<Limit>) -> BusScan {
        let mut s = BusScan {
            scan: None,
            a,
            acc: Acc::default(),
            words: matches!(bus, KeyBus::Words { .. }),
            limit,
            checked: 0,
            failed: 0,
            fails: vec![],
        };
        match bus {
            KeyBus::Lines(ls) => s.scan = Some(crate::busval::StretchScan::new(doc, ls, a, b)),
            KeyBus::Words { claim, layer, field } => {
                let words = doc
                    .analysis
                    .as_ref()
                    .and_then(|an| crate::busval::words_of(an, *claim, *layer, field.as_deref()).ok())
                    .unwrap_or_default();
                for w in words.iter().filter(|w| w.s >= a && w.s < b) {
                    s.take(w.s, w.e, w.v);
                }
            }
        }
        s
    }
    fn take(&mut self, t0: Tick, t1: Tick, v: u64) {
        self.acc.push(v as f64);
        if let Some(l) = self.limit {
            self.checked += 1;
            if !l.holds(v as f64) {
                self.failed += 1;
                if self.fails.len() < crate::limits::MAX_FAILS {
                    self.fails.push((t0, t1, v));
                }
            }
        }
    }
    fn step(&mut self, budget: usize) -> usize {
        let Some(mut sc) = self.scan.take() else { return 0 };
        let mut got = vec![];
        let n = sc.step(budget, &mut |t0, t1, v| got.push((t0, t1, v)));
        for (t0, t1, v) in got {
            self.take(t0, t1, v);
        }
        if !sc.done() {
            self.scan = Some(sc);
        }
        n
    }
    fn is_done(&self) -> bool {
        self.scan.is_none()
    }
    fn fraction(&self) -> f64 {
        self.scan.as_ref().map(|s| s.fraction(self.a)).unwrap_or(1.0)
    }
    fn stats(&self) -> BusStats {
        BusStats {
            value: self.acc.stat(),
            words: self.words,
        }
    }
}

impl MeasureWork {
    fn new(doc: &Document, key: &MeasureKey, providers: &crate::custom::Providers) -> MeasureWork {
        let (a, b) = key.range;
        let hz = key.tick_hz;
        let lim = |name: &str, q: Quantity, k: f64| {
            key.limits
                .iter()
                .find(|(n, x, _)| n == name && *x == q)
                .map(|(_, _, l)| l.scaled(k))
        };
        let mut items = vec![];
        for &i in &key.digital {
            let l = &doc.lines[i];
            let mut scan = PulseScan::new(l, a, b, false);
            let checks = PulseChecks {
                period: lim(&l.name, Quantity::Period, hz),
                high: lim(&l.name, Quantity::High, hz),
                low: lim(&l.name, Quantity::Low, hz),
                duty: lim(&l.name, Quantity::Duty, 1.0),
                ..Default::default()
            };
            if checks.any() {
                scan.checks = Some(Box::new(checks));
            }
            items.push((l.name.clone(), String::new(), Item::Digital(Box::new(scan))));
        }
        for (j, &i) in key.analog.iter().enumerate() {
            let levels = key.levels[j];
            if let Some(mut sc) = AnalogScan::new(doc, i, a, b, levels) {
                let l = &doc.analog[i];
                let checks = AnalogChecks {
                    limits: AnalogChecks::EACH.map(|q| {
                        let k = if q.unit() == crate::limits::Unit::Seconds {
                            hz
                        } else {
                            1.0
                        };
                        lim(&l.name, q, k)
                    }),
                    ..Default::default()
                };
                if checks.any() {
                    sc.checks = Some(Box::new(checks));
                }
                items.push((l.name.clone(), l.unit.clone(), Item::Analog(Box::new(sc))));
            }
        }
        for (name, bus) in &key.buses {
            let limit = lim(name, Quantity::Value, 1.0);
            items.push((
                name.clone(),
                String::new(),
                Item::Bus(Box::new(BusScan::new(doc, bus, a, b, limit))),
            ));
        }
        // the items of one's own last: they may read the lines' values, and each other's in the order they ask
        let lines = items.len();
        let custom_order = providers.order(&key.custom);
        let mut units: Vec<Option<String>> = vec![None; key.custom.len()];
        for &i in &custom_order {
            let c = &key.custom[i];
            let u = if c.unit.is_empty() {
                let of = |n: &str| {
                    key.custom
                        .iter()
                        .position(|x| x.name == n)
                        .and_then(|j| units[j].clone())
                        .unwrap_or_default()
                };
                providers
                    .find(&c.provider)
                    .map(|p| p.unit(c, doc, &of))
                    .unwrap_or_default()
            } else {
                c.unit.clone()
            };
            units[i] = Some(u);
        }
        for (c, unit) in key.custom.iter().zip(units) {
            let limit = lim(&c.name, Quantity::Custom, 1.0);
            items.push((
                c.name.clone(),
                unit.unwrap_or_default(),
                Item::Custom(Box::new(CustomScan::new(doc, c, providers, key.range, limit))),
            ));
        }
        MeasureWork {
            range: key.range,
            items,
            k: 0,
            out: None,
            limits: key.limits.clone(),
            tick_hz: hz,
            known: None,
            order: (0..lines).chain(custom_order.into_iter().map(|i| lines + i)).collect(),
            names: key.custom.iter().map(|c| c.name.clone()).collect(),
        }
    }

    /// Each limit of the lines measured checked, and the failures in time.
    fn checked(&self) -> (Vec<Check>, Vec<Fail>, u64) {
        let hz = self.tick_hz.max(f64::MIN_POSITIVE);
        let (ra, rb) = self.range;
        let mut checks = vec![];
        let mut fails = vec![];
        let mut total = 0;
        for (name, _, it) in &self.items {
            for &(_, q, limit) in self.limits.iter().filter(|(n, _, _)| n == name) {
                // a value of the whole range (None: none to measure, which fails)
                let mut whole = |x: Option<f64>, at: Tick| {
                    let ok = x.is_some_and(|x| limit.holds(x));
                    checks.push(Check {
                        line: name.clone(),
                        quantity: q,
                        limit,
                        checked: 1,
                        failed: (!ok) as u64,
                    });
                    if !ok {
                        fails.push(Fail {
                            line: name.clone(),
                            quantity: q,
                            t0: ra,
                            t1: rb,
                            at,
                            value: x.unwrap_or(f64::NAN),
                        });
                    }
                    (!ok) as u64
                };
                match it {
                    Item::Digital(s) => {
                        let d = s.stats();
                        match q {
                            Quantity::Edges => total += whole(Some(d.edges as f64), ra),
                            Quantity::Frequency => total += whole(d.frequency(hz), ra),
                            Quantity::HighShare => total += whole((d.span > 0).then(|| d.high_share()), ra),
                            Quantity::Period | Quantity::High | Quantity::Low | Quantity::Duty => {
                                let Some(c) = &s.checks else { continue };
                                let (checked, failed) = c.counts(q);
                                total += failed;
                                checks.push(Check {
                                    line: name.clone(),
                                    quantity: q,
                                    limit,
                                    checked,
                                    failed,
                                });
                                let k = if q == Quantity::Duty { 1.0 } else { hz };
                                fails.extend(c.fails.iter().filter(|f| f.0 == q).map(|&(_, t0, t1, x)| Fail {
                                    line: name.clone(),
                                    quantity: q,
                                    t0,
                                    t1,
                                    at: t0,
                                    value: x / k,
                                }));
                            }
                            _ => {}
                        }
                    }
                    Item::Bus(s) => {
                        if q != Quantity::Value || s.limit.is_none() {
                            continue;
                        }
                        total += s.failed;
                        checks.push(Check {
                            line: name.clone(),
                            quantity: q,
                            limit,
                            checked: s.checked,
                            failed: s.failed,
                        });
                        fails.extend(s.fails.iter().map(|&(t0, t1, v)| Fail {
                            line: name.clone(),
                            quantity: q,
                            t0,
                            t1,
                            at: t0,
                            value: v as f64,
                        }));
                    }
                    Item::Custom(s) => {
                        if q != Quantity::Custom {
                            continue;
                        }
                        if !s.st.each {
                            let x = (s.st.value.n > 0).then_some(s.st.value.mean);
                            total += whole(x, ra);
                            continue;
                        }
                        total += s.failed;
                        checks.push(Check {
                            line: name.clone(),
                            quantity: q,
                            limit,
                            checked: s.checked,
                            failed: s.failed,
                        });
                        fails.extend(s.fails.iter().map(|&(t0, t1, x)| Fail {
                            line: name.clone(),
                            quantity: q,
                            t0,
                            t1,
                            at: t0,
                            value: x,
                        }));
                    }
                    Item::Analog(s) => {
                        let a = s.stats();
                        let has = a.n > 0;
                        let (imin, imax) = s.extremes();
                        let at_of = |i: usize| (s.tick_of(i).round() as Tick).clamp(ra, rb);
                        match q {
                            Quantity::Min => total += whole(has.then_some(a.min), at_of(imin)),
                            Quantity::Max => total += whole(has.then_some(a.max), at_of(imax)),
                            Quantity::Mean => total += whole(has.then_some(a.mean), ra),
                            Quantity::Rms => total += whole(has.then_some(a.rms), ra),
                            Quantity::Pp => total += whole(has.then_some(a.pp()), ra),
                            Quantity::AcRms => total += whole(has.then_some(a.ac_rms), ra),
                            Quantity::Top => total += whole(has.then_some(a.top), ra),
                            Quantity::Base => total += whole(has.then_some(a.base), ra),
                            Quantity::Amplitude => total += whole(has.then_some(a.amplitude()), ra),
                            Quantity::Frequency => total += whole(a.frequency(hz), ra),
                            q if AnalogChecks::EACH.contains(&q) => {
                                let Some(c) = &s.checks else { continue };
                                let (checked, failed) = c.counts(q);
                                total += failed;
                                checks.push(Check {
                                    line: name.clone(),
                                    quantity: q,
                                    limit,
                                    checked,
                                    failed,
                                });
                                let k = if q.unit() == crate::limits::Unit::Seconds {
                                    hz
                                } else {
                                    1.0
                                };
                                fails.extend(c.fails.iter().filter(|f| f.0 == q).map(|&(_, t0, t1, x)| Fail {
                                    line: name.clone(),
                                    quantity: q,
                                    t0: t0.round() as Tick,
                                    t1: t1.round() as Tick,
                                    at: t0.round() as Tick,
                                    value: x / k,
                                }));
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
        fails.sort_by_key(|f| (f.at, f.t1));
        fails.truncate(crate::limits::MAX_FAILS);
        (checks, fails, total)
    }
    /// Up to about `budget` changes / samples read; false once done.
    fn advance(&mut self, budget: usize) -> bool {
        let mut left = budget;
        while self.k < self.items.len() && left > 0 {
            let i = self.order[self.k];
            if matches!(self.items[i].2, Item::Custom(_)) && self.known.is_none() {
                // the lines done: their values, for the items that read them
                let hz = self.tick_hz;
                let mut known = vec![];
                for (n, _, it) in &self.items[..i] {
                    let st = match it {
                        Item::Digital(s) => LineStats::Digital(s.stats()),
                        Item::Analog(s) => LineStats::Analog(s.stats()),
                        Item::Bus(s) => LineStats::Bus(s.stats()),
                        Item::Custom(_) => continue,
                    };
                    for q in Quantity::ALL {
                        if let Some(x) = quantity_value(&st, q, hz) {
                            known.push((n.clone(), q, x));
                        }
                    }
                }
                self.known = Some(crate::custom::Known {
                    lines: known,
                    items: vec![],
                    names: self.names.clone(),
                });
            }
            let hz = self.tick_hz;
            let (name, _, item) = &mut self.items[i];
            let (read, done) = match item {
                Item::Digital(s) => (s.step(left), s.is_done()),
                Item::Analog(s) => (s.step(left), s.is_done()),
                Item::Bus(s) => (s.step(left), s.is_done()),
                Item::Custom(s) => {
                    let known = self.known.get_or_insert_with(Default::default);
                    let r = (s.step(left, hz, known), s.is_done());
                    if r.1 {
                        known.items.push(s.known(name));
                    }
                    r
                }
            };
            left = left.saturating_sub(read.max(1));
            if done {
                self.k += 1;
            }
        }
        if self.k < self.items.len() {
            return true;
        }
        if self.out.is_none() {
            let (checks, fails, fails_total) = self.checked();
            self.out = Some(MeasureTable {
                range: self.range,
                checks,
                fails,
                fails_total,
                lines: self
                    .items
                    .iter()
                    .map(|(n, u, it)| {
                        let st = match it {
                            Item::Digital(s) => LineStats::Digital(s.stats()),
                            Item::Analog(s) => LineStats::Analog(s.stats()),
                            Item::Bus(s) => LineStats::Bus(s.stats()),
                            Item::Custom(s) => LineStats::Custom(s.st.clone()),
                        };
                        (n.clone(), u.clone(), st)
                    })
                    .collect(),
            });
        }
        false
    }
    fn fraction(&self) -> f64 {
        let n = self.items.len().max(1) as f64;
        let cur = match self.order.get(self.k).and_then(|&i| self.items.get(i)).map(|x| &x.2) {
            Some(Item::Digital(s)) => s.fraction(),
            Some(Item::Analog(s)) => s.fraction(),
            Some(Item::Bus(s)) => s.fraction(),
            Some(Item::Custom(s)) => s.fraction(),
            None => 0.0,
        };
        (self.k as f64 + cur) / n
    }
}

/// The job going on with a measurement read at once in part.
struct MeasureJob(MeasureWork);

impl Work for MeasureJob {
    fn step(&mut self, ctl: &JobControl) -> bool {
        let more = self.0.advance(STEP_EDGES);
        ctl.set_progress(self.0.fraction());
        more
    }
    fn finish(self: Box<Self>) -> JobOutput {
        JobOutput::Measures(self.0.out.unwrap_or_default())
    }
}

// ---------------------------------------------------------------------------------------------------------------
// every period

/// Every period of a line over a range: its statistics, its cycles (up to `MAX_ROWS`), a histogram of each width.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PeriodTable {
    pub line: String,
    pub range: (Tick, Tick),
    pub stats: DigitalStats,
    pub rows: Vec<Cycle>,
    /// more cycles than `rows` holds (the statistics and histograms count them all)
    pub truncated: bool,
    /// of the period, the high and the low width (`Width::ALL`'s order)
    pub hist: Vec<Histogram>,
}

impl PeriodTable {
    pub fn histogram(&self, w: Width) -> Option<&Histogram> {
        self.hist.get(w.index())
    }
    /// The statistics of a width.
    pub fn stat(&self, w: Width) -> Stat {
        match w {
            Width::Period => self.stats.period,
            Width::High => self.stats.high,
            Width::Low => self.stats.low,
        }
    }
    /// Whether any of a cycle's widths is an outlier.
    pub fn outlier(&self, c: &Cycle) -> bool {
        Width::ALL.iter().any(|&w| self.stat(w).outlier(w.of(c) as f64))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct PeriodKey {
    lines: (u64, u64),
    range: (Tick, Tick),
    line: usize,
    bins: usize,
}

/// Every period's settings and what was found (`Session::periods`).
#[derive(Clone, Debug)]
pub struct Periods {
    /// the line by name (None: none, nothing worked out)
    pub line: Option<String>,
    pub scope: Scope,
    pub bins: usize,
    /// the histogram shown
    pub width: Width,
    pub table: Option<PeriodTable>,
    /// the row shown last (`PeriodCmd::Show`)
    pub shown: Option<usize>,
    pub(crate) key: Option<PeriodKey>,
    pub job: Option<JobId>,
}

impl Default for Periods {
    fn default() -> Self {
        Periods {
            line: None,
            scope: Scope::Whole,
            bins: DEFAULT_BINS,
            width: Width::Period,
            table: None,
            shown: None,
            key: None,
            job: None,
        }
    }
}

/// A change of every period's table (`Command::Periods`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum PeriodCmd {
    /// the line (None: none)
    Line(Option<String>),
    Scope(Scope),
    Bins(usize),
    /// the histogram shown
    Width(Width),
    /// a row shown on the waveform: the view about its cycle, the cursors on its rising edges
    Show(usize),
    /// the next / previous row with an outlier, from the one shown
    NextOutlier,
    PrevOutlier,
}

/// Every period of a line: the cycles and statistics, then the histograms (a second pass over the same changes).
pub struct PeriodWork {
    line: crate::document::DLine,
    key: PeriodKey,
    first: PulseScan,
    second: Option<PulseScan>,
    out: Option<PeriodTable>,
}

impl PeriodWork {
    fn new(doc: &Document, key: &PeriodKey) -> PeriodWork {
        let l = &doc.lines[key.line];
        let line = crate::document::DLine {
            name: l.name.clone(),
            src: l.src.clone(),
            lod: l.lod.clone(),
        };
        PeriodWork {
            first: PulseScan::new(&line, key.range.0, key.range.1, true),
            line,
            key: key.clone(),
            second: None,
            out: None,
        }
    }
    fn advance(&mut self, budget: usize) -> bool {
        let mut left = budget;
        if !self.first.is_done() {
            left = left.saturating_sub(self.first.step(left));
            if !self.first.is_done() {
                return true;
            }
        }
        let (a, b) = self.key.range;
        let st = self.first.stats();
        let second = self
            .second
            .get_or_insert_with(|| PulseScan::histograms(&self.line, a, b, &st, self.key.bins));
        if !second.is_done() {
            second.step(left.max(1));
            if !second.is_done() {
                return true;
            }
        }
        if self.out.is_none() {
            let hist = second.take_histograms().map(|h| h.to_vec()).unwrap_or_default();
            self.out = Some(PeriodTable {
                line: self.line.name.clone(),
                range: self.key.range,
                stats: st,
                truncated: self.first.truncated,
                rows: self.first.take_rows(),
                hist,
            });
        }
        false
    }
    fn fraction(&self) -> f64 {
        match &self.second {
            None => self.first.fraction() / 2.0,
            Some(s) => 0.5 + s.fraction() / 2.0,
        }
    }
}

struct PeriodJob(PeriodWork);

impl Work for PeriodJob {
    fn step(&mut self, ctl: &JobControl) -> bool {
        let more = self.0.advance(STEP_EDGES);
        ctl.set_progress(self.0.fraction());
        more
    }
    fn finish(self: Box<Self>) -> JobOutput {
        JobOutput::Periods(self.0.out.unwrap_or_default())
    }
}

// ---------------------------------------------------------------------------------------------------------------
// the session's side

impl Session {
    fn measure_key(&self) -> Option<MeasureKey> {
        let m = &self.measures;
        if !m.on {
            return None;
        }
        let d = self.doc.as_ref()?;
        let range = scope_range(self, m.scope)?;
        let pick = |name: &str| m.lines.as_ref().is_none_or(|ls| ls.iter().any(|n| n == name));
        // the items of one's own are always measured (the lines chosen are the recording's)
        let limits = m
            .setup
            .lines
            .iter()
            .filter(|(n, _)| pick(n) || m.setup.custom(n).is_some())
            .flat_map(|(n, l)| l.limits.iter().map(|(q, x)| (n.clone(), *q, *x)))
            .collect();
        let analog: Vec<usize> = (0..d.analog.len()).filter(|&i| pick(&d.analog[i].name)).collect();
        Some(MeasureKey {
            lines: d.lines_id(),
            range,
            digital: (0..d.lines.len()).filter(|&i| pick(&d.lines[i].name)).collect(),
            levels: self.analog_levels(&analog),
            analog,
            limits,
            tick_hz: d.tick_hz,
            buses: self.key_buses(&|_| true),
            analysis_gen: self.analysis_gen,
            custom: m.setup.custom.clone(),
            providers: m.providers.kinds(),
        })
    }

    /// The levels each of the analog lines `analog` is measured with: its own, else every line's; shares of the
    /// vertical scale shown (`of_view`) made values on it (its range set, else its data's least and most).
    fn analog_levels(&self, analog: &[usize]) -> Vec<Levels> {
        let Some(d) = self.doc.as_ref() else { return vec![] };
        analog
            .iter()
            .map(|&i| {
                let a = &d.analog[i];
                let l = self.measures.setup.levels_of(&a.name);
                let scale = (l.of_view && !l.absolute).then(|| {
                    self.layout.style(&a.name).and_then(|c| c.range).unwrap_or_else(|| {
                        let (lo, hi) = a.scale();
                        [lo as f64, hi as f64]
                    })
                });
                l.on_scale(scale)
            })
            .collect()
    }

    /// The levels a line is measured with (its own, else every line's: `MeasureSetup::levels_of`).
    pub fn levels_of(&self, line: &str) -> Levels {
        self.measures.setup.levels_of(line)
    }

    /// The buses measured (the setup's) as a table's key holds them, those `pick` keeps by name; one that cannot
    /// be read now (no such bus, no analysis yet) left out.
    fn key_buses(&self, pick: &dyn Fn(&str) -> bool) -> Vec<(String, KeyBus)> {
        let Some(d) = self.doc.as_ref() else { return vec![] };
        self.measures
            .setup
            .buses
            .iter()
            .filter_map(|src| {
                let name = self.bus_label(src);
                if !pick(&name) {
                    return None;
                }
                let k = match src {
                    crate::busval::BusSource::Parallel(n) => {
                        KeyBus::Lines(crate::busval::parallel_lines(d, &self.layout, n).ok()?)
                    }
                    crate::busval::BusSource::Words { claim, layer, field } => {
                        let a = d.analysis.as_ref()?;
                        crate::busval::value_field(a, *claim, *layer, field.as_deref()).ok()?;
                        KeyBus::Words {
                            claim: *claim,
                            layer: *layer,
                            field: field.clone(),
                        }
                    }
                };
                Some((name, k))
            })
            .collect()
    }

    /// The names of the buses measured (the setup's), as the table names their rows.
    pub fn measured_buses(&self) -> Vec<String> {
        self.measures.setup.buses.iter().map(|b| self.bus_label(b)).collect()
    }

    fn period_key(&self) -> Option<PeriodKey> {
        let p = &self.periods;
        let d = self.doc.as_ref()?;
        let line = d.line_index(p.line.as_deref()?)?;
        Some(PeriodKey {
            lines: d.lines_id(),
            range: scope_range(self, p.scope)?,
            line,
            bins: p.bins,
        })
    }

    /// The measurements and every period worked out again when what they are for changed (the range moved, a line
    /// chosen, another recording): at once when small, else as a job (the one for an older range cancelled).
    pub(crate) fn refresh_stats(&mut self) {
        let key = self.measure_key();
        if key != self.measures.key {
            if let Some(id) = self.measures.job.take() {
                self.cancel_quietly(id);
            }
            self.measures.key = key.clone();
            match (&key, self.doc.as_ref()) {
                (Some(k), Some(d)) => {
                    let mut w = MeasureWork::new(d, k, &self.measures.providers);
                    let budget = INLINE_EDGES.max(INLINE_SAMPLES);
                    if w.advance(budget) {
                        let job = Job::new(JobKind::Measure, "", d.generation, Box::new(MeasureJob(w)));
                        self.measures.job = Some(self.queue_job(job));
                    } else {
                        self.set_measure_table(w.out);
                    }
                }
                _ => self.set_measure_table(None),
            }
        }
        let key = self.period_key();
        if key != self.periods.key {
            if let Some(id) = self.periods.job.take() {
                self.cancel_quietly(id);
            }
            self.periods.key = key.clone();
            self.periods.shown = None;
            match (&key, self.doc.as_ref()) {
                (Some(k), Some(d)) => {
                    let mut w = PeriodWork::new(d, k);
                    if w.advance(INLINE_EDGES) {
                        let label = d.lines[k.line].name.clone();
                        let job = Job::new(JobKind::Periods, &label, d.generation, Box::new(PeriodJob(w)));
                        self.periods.job = Some(self.queue_job(job));
                    } else {
                        self.periods.table = w.out;
                    }
                }
                _ => self.periods.table = None,
            }
        }
        // the delay between two lines likewise (`delay`)
        self.refresh_delays();
    }

    /// The measurements of a range worked out now, apart from the table's (the automation API's): the lines named
    /// (None: every line), the levels and limits set. Refused past `ONCE_MAX` changes and samples (a range that
    /// long is measured with the table on, as a job).
    pub fn measure_once(&self, range: (Tick, Tick), lines: Option<Vec<String>>) -> Result<MeasureTable, String> {
        let d = self.doc.as_ref().ok_or("no recording open")?;
        let buses = self.measured_buses();
        if let Some(ls) = &lines
            && let Some(n) = ls.iter().find(|n| {
                d.line_index(n).is_none()
                    && !d.analog.iter().any(|a| &a.name == *n)
                    && !buses.contains(n)
                    && self.measures.setup.custom(n).is_none()
            })
        {
            return Err(format!("no line {n}"));
        }
        let pick = |name: &str| lines.as_ref().is_none_or(|ls| ls.iter().any(|n| n == name));
        let analog: Vec<usize> = (0..d.analog.len()).filter(|&i| pick(&d.analog[i].name)).collect();
        let key = MeasureKey {
            lines: d.lines_id(),
            range,
            digital: (0..d.lines.len()).filter(|&i| pick(&d.lines[i].name)).collect(),
            levels: self.analog_levels(&analog),
            analog,
            limits: self
                .measures
                .setup
                .lines
                .iter()
                .filter(|(n, _)| pick(n))
                .flat_map(|(n, l)| l.limits.iter().map(|(q, x)| (n.clone(), *q, *x)))
                .collect(),
            tick_hz: d.tick_hz,
            buses: self.key_buses(&pick),
            analysis_gen: self.analysis_gen,
            custom: self
                .measures
                .setup
                .custom
                .iter()
                .filter(|c| pick(&c.name))
                .cloned()
                .collect(),
            providers: self.measures.providers.kinds(),
        };
        let mut w = MeasureWork::new(d, &key, &self.measures.providers);
        if w.advance(ONCE_MAX) {
            return Err(format!(
                "more than {ONCE_MAX} changes to measure: narrow the range, or turn the measurements on"
            ));
        }
        w.out.ok_or_else(|| "nothing measured".into())
    }

    /// A measurements job's table, when it is the one still asked for.
    pub(crate) fn take_measures(&mut self, id: JobId, t: MeasureTable) {
        if self.measures.job == Some(id) {
            self.measures.job = None;
            self.set_measure_table(Some(t));
        }
    }

    /// A new measurements table: the failure gone to last found again in it (the same line, quantity and tick).
    fn set_measure_table(&mut self, t: Option<MeasureTable>) {
        let m = &mut self.measures;
        let was = m
            .cur_fail
            .and_then(|k| m.table.as_ref()?.fails.get(k))
            .map(|f| (f.line.clone(), f.quantity, f.at));
        m.cur_fail = was.and_then(|(l, q, at)| {
            t.as_ref()?
                .fails
                .iter()
                .position(|f| f.line == l && f.quantity == q && f.at == at)
        });
        m.table = t;
    }

    /// The measurements' setup changed: kept with the recording (written with its markers, `view/measures.json`).
    fn measure_setup_changed(&mut self) {
        self.measures.setup.tidy();
        let entry = self.setup_kept();
        // which quantities the table shows is a way of looking, as the layout: written with the rest, not asked about
        let but_shown = |v: Option<&serde_json::Value>| {
            let mut s: MeasureSetup = v
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            s.lines.values_mut().for_each(|l| l.show = None);
            s.tidy();
            s
        };
        if let Some(d) = self.doc.as_mut()
            && (d.view_measures.is_some() || !self.measures.setup.is_empty())
        {
            d.settings_dirty |= but_shown(d.view_measures.as_ref()) != but_shown(entry.as_ref());
            d.view_measures = entry;
        }
    }

    /// The setup of the recording opened: the one kept in its file, else the one before when the lines are the
    /// same (another capture of the same thing), else none.
    pub(crate) fn measure_setup_on_open(&mut self, kept: Option<&serde_json::Value>, same_lines: bool, again: bool) {
        if again {
            return;
        }
        match kept.and_then(|v| serde_json::from_value::<MeasureSetup>(v.clone()).ok()) {
            Some(s) => {
                self.measures.setup = s;
                self.setup_is_new();
            }
            None if same_lines => {}
            None => self.measures.setup = MeasureSetup::default(),
        }
        self.measures.cur_fail = None;
    }

    /// The quantities of a line (digital, analog) or a bus measured, by its name.
    fn line_quantities(&self, name: &str) -> Result<&'static [Quantity], String> {
        let d = self.doc.as_ref().ok_or("no recording open")?;
        if d.lines.iter().any(|l| l.name == name) {
            Ok(&Quantity::DIGITAL)
        } else if d.analog.iter().any(|l| l.name == name) {
            Ok(&Quantity::ANALOG)
        } else if self.measured_buses().iter().any(|b| b == name) {
            Ok(&Quantity::BUS)
        } else if self.measures.setup.custom(name).is_some() {
            Ok(&Quantity::CUSTOM)
        } else {
            Err(format!("no line {name}"))
        }
    }

    fn show_fail(&mut self, k: usize) -> Result<(), String> {
        let f = self
            .measures
            .table
            .as_ref()
            .and_then(|t| t.fails.get(k))
            .cloned()
            .ok_or(format!("no failure {k}"))?;
        self.measures.cur_fail = Some(k);
        let whole = scope_range(self, Scope::Whole).is_some_and(|(a, b)| f.t0 <= a && f.t1 >= b);
        if whole || f.t1 <= f.t0 {
            self.cursors = [Some(f.at), None];
        } else {
            self.cursors = [Some(f.t0), Some(f.t1)];
        }
        let v = self.view().vp;
        let span = (f.t1 - f.t0) as f64;
        if !whole && span > v.span() * 0.8 {
            let pad = (span * 0.5).max(2.0);
            self.show_ticks(f.t0 as f64 - pad, f.t1 as f64 + pad);
        } else {
            self.center_on(f.at as f64);
        }
        Ok(())
    }

    /// A periods job's table, when it is the one still asked for.
    pub(crate) fn take_periods(&mut self, id: JobId, t: PeriodTable) {
        if self.periods.job == Some(id) {
            self.periods.job = None;
            self.periods.table = Some(t);
        }
    }

    pub(crate) fn apply_measure(&mut self, c: MeasureCmd) -> Result<(), String> {
        let m = &mut self.measures;
        match c {
            MeasureCmd::On(on) => m.on = on,
            MeasureCmd::Scope(s) => m.scope = s,
            MeasureCmd::Lines(ls) => m.lines = ls,
            MeasureCmd::Line { name, on } => {
                let d = self.doc.as_ref().ok_or("no recording open")?;
                let all: Vec<String> = d
                    .lines
                    .iter()
                    .map(|l| l.name.clone())
                    .chain(d.analog.iter().map(|l| l.name.clone()))
                    .collect();
                if !all.contains(&name) {
                    return Err(format!("no line {name}"));
                }
                let mut ls = m.lines.clone().unwrap_or_else(|| all.clone());
                ls.retain(|n| *n != name);
                if on {
                    ls.push(name);
                }
                // in the recording's order
                ls.sort_by_key(|n| all.iter().position(|a| a == n));
                m.lines = if ls.len() == all.len() { None } else { Some(ls) };
            }
            MeasureCmd::Levels(l) => {
                l.check()?;
                m.setup.levels = (l != Levels::default()).then_some(l);
                self.measure_setup_changed();
            }
            MeasureCmd::LineLevelsText { line, text } => {
                let levels = Levels::parse(&text)
                    .ok_or_else(|| format!("{}: {}", crate::text::tr("msg.levels", self.lang), text.trim()))?;
                return self.apply_measure(MeasureCmd::LineLevels { line, levels });
            }
            MeasureCmd::LineLevels { line, levels } => {
                let d = self.doc.as_ref().ok_or("no recording open")?;
                if !d.analog.iter().any(|a| a.name == line) {
                    return Err(format!("no analog line {line}"));
                }
                if let Some(l) = &levels {
                    l.check()?;
                }
                self.measures.setup.line_mut(&line).levels = levels;
                self.measure_setup_changed();
            }
            MeasureCmd::Shown { line, quantities } => {
                let all = self.line_quantities(&line)?;
                let qs = quantities.map(|qs| all.iter().copied().filter(|q| qs.contains(q)).collect::<Vec<_>>());
                self.measures.setup.line_mut(&line).show = qs;
                self.measure_setup_changed();
            }
            MeasureCmd::Show { line, quantity, on } => {
                let all = self.line_quantities(&line)?;
                if !all.contains(&quantity) {
                    return Err(format!("{line} has no {}", quantity.key()));
                }
                let l = self.measures.setup.line_mut(&line);
                let mut qs: Vec<Quantity> = l.show.clone().unwrap_or_else(|| all.to_vec());
                qs.retain(|q| *q != quantity);
                if on {
                    qs.push(quantity);
                }
                qs.sort_by_key(|q| all.iter().position(|a| a == q));
                l.show = if qs.len() == all.len() { None } else { Some(qs) };
                self.measure_setup_changed();
            }
            MeasureCmd::Limit { line, quantity, limit } => {
                if !self.line_quantities(&line)?.contains(&quantity) {
                    return Err(format!("{line} has no {}", quantity.key()));
                }
                let limit = limit.filter(|l| !l.is_empty());
                if let Some(l) = &limit {
                    l.check()?;
                }
                let ls = &mut self.measures.setup.line_mut(&line).limits;
                match limit {
                    Some(l) => ls.insert(quantity, l),
                    None => ls.remove(&quantity),
                };
                self.measure_setup_changed();
            }
            MeasureCmd::LimitText {
                line,
                quantity,
                min,
                max,
            } => {
                let limit = Limit {
                    min: crate::limits::parse_value(quantity, &min)?,
                    max: crate::limits::parse_value(quantity, &max)?,
                };
                return self.apply_measure(MeasureCmd::Limit {
                    line,
                    quantity,
                    limit: Some(limit),
                });
            }
            MeasureCmd::Setup(s) => {
                for l in s.lines.values() {
                    for x in l.limits.values() {
                        x.check()?;
                    }
                    if let Some(x) = &l.levels {
                        x.check()?;
                    }
                }
                if let Some(x) = &s.levels {
                    x.check()?;
                }
                self.measures.setup = s;
                self.find_measured();
                self.measure_setup_changed();
            }
            MeasureCmd::Bus { source, on } => {
                if on {
                    // read now, so a bus that cannot be is refused
                    self.resolve_bus(&source)?;
                }
                let b = &mut self.measures.setup.buses;
                b.retain(|x| *x != source);
                if on {
                    b.push(source);
                }
                self.measure_setup_changed();
            }
            MeasureCmd::NextFail | MeasureCmd::PrevFail => {
                let fwd = c == MeasureCmd::NextFail;
                let t = self.measures.table.as_ref().ok_or("nothing measured")?;
                let n = t.fails.len();
                if n == 0 {
                    return Err(crate::text::tr("limits.no_fails", self.lang).into());
                }
                let k = match self.measures.cur_fail {
                    Some(c) if fwd => (c + 1) % n,
                    Some(c) => (c + n - 1) % n,
                    None => {
                        let v = self.view().vp;
                        let centre = v.t_of(v.width / 2.0).round() as Tick;
                        let after = if fwd {
                            t.fails.partition_point(|f| f.at <= centre)
                        } else {
                            t.fails.partition_point(|f| f.at < centre)
                        };
                        if fwd { after % n } else { (after + n - 1) % n }
                    }
                };
                self.show_fail(k)?;
            }
            MeasureCmd::ShowFail(k) => self.show_fail(k)?,
            MeasureCmd::Custom(c) => {
                self.check_custom(&c)?;
                let cs = &mut self.measures.setup.custom;
                match cs.iter().position(|x| x.name == c.name) {
                    Some(i) => cs[i] = c,
                    None if cs.len() >= crate::custom::MAX_ITEMS => {
                        return Err(format!("at most {} items of one's own", crate::custom::MAX_ITEMS));
                    }
                    None => cs.push(c),
                }
                self.measure_setup_changed();
            }
            MeasureCmd::RemoveCustom(name) => {
                let cs = &mut self.measures.setup.custom;
                let i = cs
                    .iter()
                    .position(|x| x.name == name)
                    .ok_or_else(|| format!("no item {name}"))?;
                cs.remove(i);
                self.measures.setup.lines.remove(&name);
                self.measure_setup_changed();
            }
        }
        Ok(())
    }

    /// An item of one's own checked before it is kept: its name not a line's or a bus's; an expression that
    /// reads, naming the lines of the recording open as the kinds they are; its cycles' line a digital one.
    fn check_custom(&self, c: &crate::custom::Custom) -> Result<(), String> {
        c.check()?;
        let e = if c.provider == crate::custom::EXPR {
            Some(crate::custom::parse(&c.expr).map_err(|e| format!("{}: {e}", c.name))?)
        } else {
            None
        };
        let Some(d) = self.doc.as_ref() else { return Ok(()) };
        let is_line = |n: &str| d.line_index(n).is_some() || d.analog.iter().any(|a| a.name == n);
        if is_line(&c.name) || self.measured_buses().contains(&c.name) {
            return Err(format!("{}: the name of a line", c.name));
        }
        if let Some(n) = &c.each
            && !is_line(n)
        {
            return Err(format!("{}: {n} is not a line", c.name));
        }
        if e.is_none()
            && let Some(p) = self.measures.providers.find(&c.provider)
        {
            p.check(c, d).map_err(|x| format!("{}: {x}", c.name))?;
        }
        if let Some(e) = &e {
            crate::custom::check_lines(e, d).map_err(|x| format!("{}: {x}", c.name))?;
            for n in e.lines() {
                if !is_line(&n) && !self.measured_buses().contains(&n) {
                    return Err(format!("{}: no line {n}", c.name));
                }
            }
            for n in e.items() {
                if n == c.name || self.measures.setup.custom(&n).is_some() {
                    continue;
                }
                return Err(if is_line(&n) {
                    format!(
                        "{}: {n}: a line is read through a function (mean(A0), edges(D0)) or as LINE.QUANTITY",
                        c.name
                    )
                } else {
                    format!("{}: no item {n}", c.name)
                });
            }
        }
        if let Some(path) = self.measures.providers.loop_of(c, &self.measures.setup.custom) {
            return Err(format!("{}: reads itself: {}", c.name, path.join(" → ")));
        }
        Ok(())
    }

    pub(crate) fn apply_periods(&mut self, c: PeriodCmd) -> Result<(), String> {
        match c {
            PeriodCmd::Line(l) => {
                if let Some(n) = &l {
                    self.doc
                        .as_ref()
                        .ok_or("no recording open")?
                        .line_index(n)
                        .ok_or(format!("no line {n}"))?;
                }
                self.periods.line = l;
            }
            PeriodCmd::Scope(s) => self.periods.scope = s,
            PeriodCmd::Bins(n) => self.periods.bins = n.clamp(4, 1024),
            PeriodCmd::Width(w) => self.periods.width = w,
            PeriodCmd::Show(i) => {
                let c = *self
                    .periods
                    .table
                    .as_ref()
                    .and_then(|t| t.rows.get(i))
                    .ok_or(format!("no row {i}"))?;
                self.show_cycle(i, c);
            }
            PeriodCmd::NextOutlier | PeriodCmd::PrevOutlier => {
                let fwd = c == PeriodCmd::NextOutlier;
                let t = self.periods.table.as_ref().ok_or("no periods")?;
                let n = t.rows.len();
                let from = self.periods.shown;
                let order: Box<dyn Iterator<Item = usize>> = match (fwd, from) {
                    (true, Some(k)) => Box::new(k + 1..n),
                    (true, None) => Box::new(0..n),
                    (false, Some(k)) => Box::new((0..k).rev()),
                    (false, None) => Box::new((0..n).rev()),
                };
                let mut found = None;
                for i in order {
                    if t.outlier(&t.rows[i]) {
                        found = Some(i);
                        break;
                    }
                }
                let i = found.ok_or("no more outliers")?;
                let c = t.rows[i];
                self.show_cycle(i, c);
            }
        }
        Ok(())
    }

    fn show_cycle(&mut self, i: usize, c: Cycle) {
        self.periods.shown = Some(i);
        let (a, b) = (c.start, c.start + c.period);
        self.cursors = [Some(a), Some(b)];
        let pad = (c.period as f64 * 0.5).max(2.0);
        self.show_ticks(a as f64 - pad, b as f64 + pad);
    }

    /// The measurements table as text for a panel (times on the session's time base).
    pub fn measure_view(&self) -> MeasureView {
        let lang = self.lang;
        let tr = |k: &str| -> String { crate::text::tr(k, lang).to_string() };
        let ax = self.axis();
        let hz = ax.tick_hz;
        let m = &self.measures;
        let mut v = MeasureView {
            scope: m.scope,
            busy: m.job.is_some(),
            range: None,
            briefs: vec![],
            lines: vec![],
            fails: 0,
            fails_total: 0,
            cur_fail: m.cur_fail,
            fail: None,
            limits: m.setup.has_limits(),
        };
        let Some(t) = &m.table else { return v };
        v.fails = t.fails.len();
        v.fails_total = t.fails_total;
        v.range = Some((
            ax.label(t.range.0 as f64),
            ax.label(t.range.1 as f64),
            ax.duration((t.range.1 - t.range.0) as f64),
        ));
        let dur = |x: f64| ax.duration(x);
        let setup = &m.setup;
        let check_of = |name: &str, q: Quantity, unit: &str| -> RowCheck {
            let limit = setup.limit(name, q);
            let c = t.check(name, q);
            RowCheck {
                quantity: Some(q),
                limit: limit
                    .map(|l| crate::limits::limit_text(&l, &|x| fmt_quantity(q, x, unit)))
                    .unwrap_or_default(),
                fail: c.map(|c| !c.pass()),
                failed: c.map(|c| c.failed).unwrap_or(0),
                checked: c.map(|c| c.checked).unwrap_or(0),
            }
        };
        let row = |name: &str, q: Quantity, s: &Stat, f: &dyn Fn(f64) -> String| StatRow {
            what: tr(q.text_key()),
            n: s.n,
            min: if s.n > 0 { f(s.min) } else { "–".into() },
            mean: if s.n > 0 { f(s.mean) } else { "–".into() },
            max: if s.n > 0 { f(s.max) } else { "–".into() },
            sd: if s.n > 1 { f(s.sd) } else { "–".into() },
            check: check_of(name, q, ""),
        };
        for (name, unit, st) in &t.lines {
            let analog = matches!(st, LineStats::Analog(_));
            let bus = matches!(st, LineStats::Bus(_));
            let all: &[Quantity] = match st {
                LineStats::Digital(_) => &Quantity::DIGITAL,
                LineStats::Analog(_) => &Quantity::ANALOG,
                LineStats::Bus(_) => &Quantity::BUS,
                LineStats::Custom(_) => &Quantity::CUSTOM,
            };
            let shows = |q: Quantity| setup.shows(name, q);
            let mut l = MeasureLineView {
                name: name.clone(),
                analog,
                bus,
                values: vec![],
                stats: vec![],
                value_checks: vec![],
                levels: None,
                custom: setup.custom(name).map(|c| CustomRow {
                    expr: c.expr.clone(),
                    unit: c.unit.clone(),
                    unit_shown: unit.clone(),
                    each: c.each.clone(),
                    provider: c.provider.clone(),
                    error: match st {
                        LineStats::Custom(x) => x.error.clone(),
                        _ => None,
                    },
                }),
                quantities: all
                    .iter()
                    .map(|&q| {
                        let lim = setup.limit(name, q).unwrap_or_default();
                        let f = |x: Option<f64>| x.map(|x| fmt_quantity(q, x, unit)).unwrap_or_default();
                        QuantityView {
                            quantity: q,
                            what: tr(q.text_key()),
                            shown: shows(q),
                            min: f(lim.min),
                            max: f(lim.max),
                        }
                    })
                    .collect(),
            };
            let value = |q: Option<Quantity>, text: String, l: &mut MeasureLineView| {
                if q.is_none_or(&shows) {
                    l.values.push((q.map(|q| tr(q.text_key())).unwrap_or_default(), text));
                    l.value_checks.push(match q {
                        Some(q) => check_of(name, q, unit),
                        None => RowCheck::default(),
                    });
                }
            };
            match st {
                LineStats::Custom(c) => {
                    let f = |x: f64| fmt_quantity(Quantity::Custom, x, unit);
                    if let Some(e) = &c.error {
                        value(None, e.clone(), &mut l);
                        if let Some(x) = l.values.last_mut() {
                            x.0 = tr("custom.error");
                        }
                    } else if c.each {
                        value(None, c.windows.to_string(), &mut l);
                        if let Some(x) = l.values.last_mut() {
                            x.0 = tr("custom.cycles");
                        }
                        l.stats.push(row(name, Quantity::Custom, &c.value, &f));
                    } else {
                        let x = if c.value.n > 0 { c.value.mean } else { f64::NAN };
                        value(Some(Quantity::Custom), f(x), &mut l);
                    }
                }
                LineStats::Digital(d) => {
                    value(
                        Some(Quantity::Edges),
                        format!("{} (↑{} ↓{})", d.edges, d.rising, d.falling),
                        &mut l,
                    );
                    value(
                        Some(Quantity::Frequency),
                        d.frequency(hz).map(fmt_freq).unwrap_or("–".into()),
                        &mut l,
                    );
                    value(
                        Some(Quantity::HighShare),
                        format!("{:.2} %", d.high_share() * 100.0),
                        &mut l,
                    );
                    for (q, s) in [
                        (Quantity::Period, &d.period),
                        (Quantity::High, &d.high),
                        (Quantity::Low, &d.low),
                    ] {
                        if shows(q) {
                            l.stats.push(row(name, q, s, &dur));
                        }
                    }
                    if shows(Quantity::Duty) {
                        l.stats
                            .push(row(name, Quantity::Duty, &d.duty, &|x| format!("{:.2} %", x * 100.0)));
                    }
                }
                LineStats::Bus(b) => {
                    value(None, b.value.n.to_string(), &mut l);
                    if let Some(x) = l.values.last_mut() {
                        x.0 = tr(if b.words { "stats.words" } else { "stats.stretches" });
                    }
                    if shows(Quantity::Value) {
                        l.stats.push(row(name, Quantity::Value, &b.value, &|x| {
                            fmt_quantity(Quantity::Value, x, "")
                        }));
                    }
                }
                LineStats::Analog(a) => {
                    let val = |x: f64| fmt_value(x, unit);
                    if a.n == 0 {
                        value(None, "0".into(), &mut l);
                        if let Some(x) = l.values.last_mut() {
                            x.0 = tr("stats.samples");
                        }
                    } else {
                        value(None, a.n.to_string(), &mut l);
                        if let Some(x) = l.values.last_mut() {
                            x.0 = tr("stats.samples");
                        }
                        value(Some(Quantity::Min), val(a.min), &mut l);
                        value(Some(Quantity::Max), val(a.max), &mut l);
                        value(Some(Quantity::Mean), val(a.mean), &mut l);
                        value(Some(Quantity::Rms), val(a.rms), &mut l);
                        value(Some(Quantity::AcRms), val(a.ac_rms), &mut l);
                        value(Some(Quantity::Pp), val(a.pp()), &mut l);
                        value(Some(Quantity::Top), val(a.top), &mut l);
                        value(Some(Quantity::Base), val(a.base), &mut l);
                        value(Some(Quantity::Amplitude), val(a.amplitude()), &mut l);
                        value(None, format!("{} – {}", val(a.lo_level), val(a.hi_level)), &mut l);
                        let own = setup.line(name).is_some_and(|x| x.levels.is_some());
                        if let Some(x) = l.values.last_mut() {
                            x.0 = tr(if own { "stats.levels_own" } else { "stats.levels" });
                        }
                        l.levels = Some(LevelsRow {
                            row: l.values.len() - 1,
                            text: setup.levels_of(name).text(),
                            own,
                        });
                        value(
                            Some(Quantity::Frequency),
                            a.frequency(hz).map(fmt_freq).unwrap_or("–".into()),
                            &mut l,
                        );
                        let share = |x: f64| format!("{:.2} %", x * 100.0);
                        for (q, s) in [
                            (Quantity::Period, &a.period),
                            (Quantity::High, &a.high),
                            (Quantity::Low, &a.low),
                            (Quantity::Duty, &a.duty),
                            (Quantity::Rise, &a.rise),
                            (Quantity::Fall, &a.fall),
                            (Quantity::Overshoot, &a.overshoot),
                            (Quantity::Undershoot, &a.undershoot),
                        ] {
                            if shows(q) {
                                let f: &dyn Fn(f64) -> String = if q.unit() == crate::limits::Unit::Share {
                                    &share
                                } else {
                                    &dur
                                };
                                l.stats.push(row(name, q, s, f));
                            }
                        }
                    }
                }
            }
            v.lines.push(l);
        }
        v.briefs = crate::brief::briefs(&v.lines, lang);
        v.fail = m.cur_fail.and_then(|k| t.fails.get(k)).map(|f| {
            let unit = t
                .lines
                .iter()
                .find(|l| l.0 == f.line)
                .map(|l| l.1.as_str())
                .unwrap_or("");
            format!(
                "{} {}: {} @ {}",
                f.line,
                tr(f.quantity.text_key()),
                fmt_quantity(f.quantity, f.value, unit),
                ax.label(f.at as f64)
            )
        });
        v
    }

    /// Every period's rows `first..first + count` as text for a table.
    pub fn period_rows(&self, first: usize, count: usize) -> Vec<PeriodRowView> {
        let Some(t) = &self.periods.table else { return vec![] };
        let ax = self.axis();
        t.rows
            .iter()
            .enumerate()
            .skip(first)
            .take(count)
            .map(|(i, c)| PeriodRowView {
                row: i,
                start: ax.label(c.start as f64),
                high: ax.duration(c.high as f64),
                low: ax.duration(c.low as f64),
                period: ax.duration(c.period as f64),
                freq: fmt_freq(ax.tick_hz / c.period.max(1) as f64),
                duty: format!("{:.2} %", c.high as f64 / c.period.max(1) as f64 * 100.0),
                outlier: [
                    t.stats.period.outlier(c.period as f64),
                    t.stats.high.outlier(c.high as f64),
                    t.stats.low.outlier(c.low as f64),
                ],
                shown: self.periods.shown == Some(i),
            })
            .collect()
    }

    /// Every period's statistics and the histogram shown, as text and bars.
    pub fn period_view(&self) -> Option<PeriodView> {
        let t = self.periods.table.as_ref()?;
        let ax = self.axis();
        let lang = self.lang;
        let tr = |k: &str| -> String { crate::text::tr(k, lang).to_string() };
        let dur = |x: f64| ax.duration(x);
        let stats = Width::ALL
            .iter()
            .map(|&w| {
                let s = t.stat(w);
                PeriodStatView {
                    width: w,
                    what: tr(w.text_key()),
                    n: s.n,
                    min: if s.n > 0 { dur(s.min) } else { "–".into() },
                    mean: if s.n > 0 { dur(s.mean) } else { "–".into() },
                    max: if s.n > 0 { dur(s.max) } else { "–".into() },
                    sd: if s.n > 1 { dur(s.sd) } else { "–".into() },
                    pp: if s.n > 0 { dur(s.pp()) } else { "–".into() },
                }
            })
            .collect();
        let h = t.histogram(self.periods.width)?;
        let bars = (0..h.bins.len())
            .map(|k| HistBar {
                count: h.bins[k],
                outlier: h.bin_outlier(k),
                from: dur(h.bin_start(k)),
                to: dur(h.bin_start(k + 1)),
            })
            .collect();
        Some(PeriodView {
            line: t.line.clone(),
            rows: t.rows.len(),
            truncated: t.truncated,
            frequency: t.stats.frequency(ax.tick_hz).map(fmt_freq).unwrap_or("–".into()),
            stats,
            width: self.periods.width,
            bars,
            below: h.below,
            above: h.above,
            peak: h.peak(),
            lo: dur(h.lo),
            hi: dur(h.hi),
            outliers: t.rows.iter().filter(|c| t.outlier(c)).count(),
        })
    }
}

/// A value with its unit, in the size that fits.
pub fn fmt_value(x: f64, unit: &str) -> String {
    let a = x.abs();
    let (v, p) = if a == 0.0 || a >= 1.0 {
        (x, "")
    } else if a >= 1e-3 {
        (x * 1e3, "m")
    } else if a >= 1e-6 {
        (x * 1e6, "µ")
    } else {
        (x * 1e9, "n")
    };
    format!("{v:.4} {p}{unit}")
}

/// A value of a quantity as text, in its unit (a limit as typed back: `limits::parse_value` reads it).
pub fn fmt_quantity(q: Quantity, x: f64, unit: &str) -> String {
    use crate::limits::Unit;
    if !x.is_finite() {
        return "–".into();
    }
    if q == Quantity::Custom {
        return fmt_custom(x, unit);
    }
    match q.unit() {
        Unit::Count => format!("{x}"),
        Unit::Hertz => fmt_freq(x),
        Unit::Share => format!("{:.2} %", x * 100.0),
        Unit::Seconds => crate::time::fmt_time(x),
        Unit::Value => fmt_value(x, unit),
        Unit::Number => fmt_number(x),
    }
}

/// An item of one's own's value as text in its unit: a time or a frequency as those are, else with an SI prefix
/// ("12.5000 mW", "3.2000 k").
pub fn fmt_custom(x: f64, unit: &str) -> String {
    if !x.is_finite() {
        return "–".into();
    }
    match unit {
        "s" => crate::time::fmt_time(x),
        "Hz" => fmt_freq(x),
        _ => {
            let a = x.abs();
            let t = if a >= 1e9 {
                format!("{:.4} G{unit}", x / 1e9)
            } else if a >= 1e6 {
                format!("{:.4} M{unit}", x / 1e6)
            } else if a >= 1e3 {
                format!("{:.4} k{unit}", x / 1e3)
            } else {
                fmt_value(x, unit)
            };
            t.trim_end().to_string()
        }
    }
}

/// A bus's value as text: a whole number in decimal and hex ("80 (0x50)"), else as it is ("80.25").
pub fn fmt_number(x: f64) -> String {
    if x.fract() == 0.0 && (0.0..1.8e19).contains(&x) {
        format!("{} (0x{:x})", x as u64, x as u64)
    } else {
        format!("{x:.2}")
    }
}

/// The measurements table for a panel (`Session::measure_view`).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct MeasureView {
    pub scope: Scope,
    /// a job works out the table for the range asked (the one shown is the one before)
    pub busy: bool,
    /// the range measured: its start, its end, its length
    pub range: Option<(String, String, String)>,
    /// the lines at a glance, a row each
    pub briefs: Vec<crate::brief::Brief>,
    pub lines: Vec<MeasureLineView>,
    /// the failures of the limits kept, and all counted
    pub fails: usize,
    pub fails_total: u64,
    /// the failure gone to last, and it described
    pub cur_fail: Option<usize>,
    pub fail: Option<String>,
    /// any limit is set
    pub limits: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct MeasureLineView {
    pub name: String,
    pub analog: bool,
    /// a bus's value (`MeasureCmd::Bus`)
    pub bus: bool,
    /// single values: (what, value)
    pub values: Vec<(String, String)>,
    /// values with min / mean / max / σ
    pub stats: Vec<StatRow>,
    /// each of `values`' quantity and limit
    pub value_checks: Vec<RowCheck>,
    /// every quantity of the line: shown or not, its limit as text (to edit)
    pub quantities: Vec<QuantityView>,
    /// an analog line's levels: the row of `values` that shows them, as typed (`Levels::text`), its own or not
    pub levels: Option<LevelsRow>,
    /// an item of one's own: its definition (to edit) and why it was not worked out
    pub custom: Option<CustomRow>,
}

/// An item of one's own as its row of the table shows it (`MeasureCmd::Custom` to change it).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct CustomRow {
    pub expr: String,
    /// its unit as given (empty: the expression's), and as shown
    pub unit: String,
    pub unit_shown: String,
    pub each: Option<String>,
    pub provider: String,
    pub error: Option<String>,
}

/// The row of an analog line's levels in the table, edited there (`MeasureCmd::LineLevelsText`).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct LevelsRow {
    pub row: usize,
    pub text: String,
    pub own: bool,
}

/// A row's quantity and its limit checked.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct RowCheck {
    pub quantity: Option<Quantity>,
    /// the limit as text (empty: none)
    pub limit: String,
    /// None: no limit; Some(true): failed
    pub fail: Option<bool>,
    pub failed: u64,
    pub checked: u64,
}

/// A quantity of a line as its settings show it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct QuantityView {
    pub quantity: Quantity,
    pub what: String,
    pub shown: bool,
    /// its limit's minimum and maximum as text (empty: none)
    pub min: String,
    pub max: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct StatRow {
    pub what: String,
    pub n: u64,
    pub min: String,
    pub mean: String,
    pub max: String,
    pub sd: String,
    /// its quantity and limit
    pub check: RowCheck,
}

/// A row of every period as text (`Session::period_rows`).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct PeriodRowView {
    pub row: usize,
    pub start: String,
    pub high: String,
    pub low: String,
    pub period: String,
    pub freq: String,
    pub duty: String,
    /// the period, the high, the low width an outlier
    pub outlier: [bool; 3],
    /// the row shown last
    pub shown: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct PeriodStatView {
    pub width: Width,
    pub what: String,
    pub n: u64,
    pub min: String,
    pub mean: String,
    pub max: String,
    /// the jitter: σ and peak-to-peak
    pub sd: String,
    pub pp: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct HistBar {
    pub count: u64,
    pub outlier: bool,
    pub from: String,
    pub to: String,
}

/// Every period's statistics and the histogram shown (`Session::period_view`).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct PeriodView {
    pub line: String,
    pub rows: usize,
    pub truncated: bool,
    pub frequency: String,
    pub stats: Vec<PeriodStatView>,
    pub width: Width,
    pub bars: Vec<HistBar>,
    /// outliers past the histogram's range, below and above it
    pub below: u64,
    pub above: u64,
    /// the largest count (bars and outliers)
    pub peak: u64,
    pub lo: String,
    pub hi: String,
    /// the rows with an outlier
    pub outliers: usize,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn acc_and_histogram() {
        let mut a = Acc::default();
        for x in [2.0, 4.0, 4.0, 4.0, 5.0, 5.0, 7.0, 9.0] {
            a.push(x);
        }
        let s = a.stat();
        assert_eq!((s.n, s.min, s.max, s.mean), (8, 2.0, 9.0, 5.0));
        assert!((s.sd - 2.0).abs() < 1e-12);
        let mut h = Histogram::for_stat(s, 4, true);
        for x in [2.0, 4.0, 4.0, 4.0, 5.0, 5.0, 7.0, 9.0] {
            h.push(x);
        }
        assert_eq!(h.bins.iter().sum::<u64>() + h.below + h.above, 8);
        assert_eq!(h.width(), 2.0);
        assert_eq!(h.lo, 2.0);
    }
}
