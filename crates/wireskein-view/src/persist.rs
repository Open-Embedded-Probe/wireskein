//! Persistence (an oscilloscope's persistence for a recording): an analog line's periods drawn over each other. Each
//! rising crossing of the middle of its least and most in the range (the selection's, the view's while none is
//! selected, or the whole part; `AnalogLine::rising_crossings`, with its hysteresis) starts a sweep of `periods`
//! periods (the median gap between the crossings) with the crossing at its middle, as a trigger would; every
//! sweep's samples, as shown, joined, are counted in a grid of `COLS` × `ROWS` cells over the sweep's time and the
//! range's least to most. Drawn in both apps with each cell's count as its brightness (logarithmic: one stray sweep
//! still shows), so what the line does most often stands out and a rare glitch shows faintly.
//!
//! Worked out when it is asked for and kept until the line, its samples, the range or the periods change
//! (`Session::persist_view`).

use crate::session::Session;
use crate::stats::{Scope, scope_range};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};

/// The grid's columns (time) and rows (value).
pub const COLS: usize = 256;
pub const ROWS: usize = 128;
/// The most samples of the range read (a longer range: its first ones, `PersistView::truncated`), and the most
/// sweeps drawn (past it: every k-th crossing).
pub const SAMPLES_MAX: usize = 1 << 20;
pub const SWEEPS_MAX: usize = 4096;
/// The periods a sweep spans, at most.
pub const PERIODS_MAX: usize = 16;

/// The persistence panel's settings (`Command::Persist`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PersistSet {
    /// the analog line (by name; None: the first)
    pub line: Option<String>,
    pub scope: Scope,
    /// the periods a sweep spans (1 to `PERIODS_MAX`)
    pub periods: usize,
    /// whether a panel that is told of every change wants it (the web's, while it is shown)
    #[serde(default)]
    pub on: bool,
}

impl Default for PersistSet {
    fn default() -> Self {
        PersistSet {
            line: None,
            scope: Scope::Selection,
            periods: 2,
            on: false,
        }
    }
}

/// What the persistence panel is told to do.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum PersistCmd {
    Line(Option<String>),
    Scope(Scope),
    /// the periods a sweep spans (1 to `PERIODS_MAX`)
    Periods(usize),
    On(bool),
}

/// The sweeps counted.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PersistView {
    pub line: String,
    pub unit: String,
    /// the sweeps drawn, of the crossings found (every `step`-th taken)
    pub sweeps: usize,
    pub crossings: usize,
    pub step: usize,
    /// a period and a sweep, in ticks
    pub period: f64,
    pub span: f64,
    /// the least and most value (as shown) over the range: the grid's bottom and top
    pub lo: f64,
    pub hi: f64,
    /// whether the range had more than `SAMPLES_MAX` samples (the first ones read)
    pub truncated: bool,
    /// each cell's count, row by row from the top (`hi`), `COLS` a row
    #[serde(skip)]
    pub hits: Vec<u32>,
    /// the most of a cell
    pub most: u32,
}

impl PersistView {
    /// Each cell's brightness, 0 (no sample) to 255 (the most), row by row from the top: `ln(1 + count)` against
    /// the most's, a cell with any sample at least 24.
    pub fn shades(&self) -> Vec<u8> {
        let top = (1.0 + self.most as f64).ln().max(1e-9);
        self.hits
            .iter()
            .map(|&c| {
                if c == 0 {
                    0
                } else {
                    (24.0 + 231.0 * (1.0 + c as f64).ln() / top).round().min(255.0) as u8
                }
            })
            .collect()
    }

    /// A period as text (`tick_hz`: the recording's ticks a second).
    pub fn period_text(&self, tick_hz: f64) -> String {
        crate::time::fmt_time(self.period / tick_hz)
    }

    /// The line's range as text: `line: least … most`.
    pub fn range_text(&self) -> String {
        let f = crate::stats::fmt_value;
        format!("{}: {} … {}", self.line, f(self.lo, &self.unit), f(self.hi, &self.unit))
    }

    /// The times under the grid's left edge, middle (the crossing) and right edge, as text.
    pub fn ends_texts(&self, tick_hz: f64) -> [String; 3] {
        let h = self.span / 2.0 / tick_hz;
        [-h, 0.0, h].map(crate::time::fmt_time)
    }
}

/// What `persist_of` counts: each cell's count (row by row from the top) and the most, the values' least and most,
/// the sweeps drawn and every how many crossings, and a period (in samples).
#[derive(Clone, Debug, PartialEq)]
pub struct Counted {
    pub hits: Vec<u32>,
    pub most: u32,
    pub range: [f64; 2],
    pub sweeps: usize,
    pub step: usize,
    pub period: f64,
}

/// The sweeps of `values` (sample k as shown) around the rising crossings `ups` (indices into the samples), in
/// samples `k0..k1`: `periods` periods each, the crossing at the middle; a sweep not all in the range left out.
/// None: fewer than two crossings.
pub fn persist_of(
    value: &dyn Fn(usize) -> f64,
    ups: &[usize],
    (k0, k1): (usize, usize),
    periods: usize,
) -> Option<Counted> {
    if ups.len() < 2 || k1 <= k0 {
        return None;
    }
    let mut gaps: Vec<usize> = ups.windows(2).map(|w| w[1] - w[0]).collect();
    gaps.sort_unstable();
    let p = gaps[gaps.len() / 2] as f64;
    let w = p * periods.clamp(1, PERIODS_MAX) as f64;
    let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
    for k in k0..k1 {
        let v = value(k);
        if v.is_finite() {
            lo = lo.min(v);
            hi = hi.max(v);
        }
    }
    if !lo.is_finite() {
        return None;
    }
    if hi <= lo {
        (lo, hi) = (lo - 0.5, hi + 0.5);
    }
    let inside: Vec<usize> = ups
        .iter()
        .copied()
        .filter(|&c| c as f64 - w / 2.0 >= k0 as f64 && c as f64 + w / 2.0 <= k1 as f64)
        .collect();
    let step = inside.len().div_ceil(SWEEPS_MAX).max(1);
    let mut hits = vec![0u32; COLS * ROWS];
    // a value's row from the top, not yet rounded; a column's cells from one such row to another counted once
    let row = |v: f64| (((hi - v) / (hi - lo)) * (ROWS - 1) as f64).clamp(0.0, (ROWS - 1) as f64);
    let mark = |hits: &mut [u32], col: usize, a: f64, b: f64| {
        let (r0, r1) = (a.min(b).round() as usize, a.max(b).round() as usize);
        for rr in r0..=r1 {
            hits[rr * COLS + col] += 1;
        }
    };
    let mut sweeps = 0;
    for &c in inside.iter().step_by(step) {
        sweeps += 1;
        let a = (c as f64 - w / 2.0).ceil() as usize;
        let b = (c as f64 + w / 2.0).floor() as usize;
        // joined to the sample before: in its column the rows between them; across the columns between them (fewer
        // samples than columns) the line between them, each column the rows it passes
        let mut prev: Option<(usize, f64)> = None;
        for k in a..=b.min(k1 - 1) {
            let v = value(k);
            if !v.is_finite() {
                prev = None;
                continue;
            }
            let x = ((k as f64 - c as f64) / w + 0.5).clamp(0.0, 1.0);
            let col = ((x * COLS as f64) as usize).min(COLS - 1);
            let r = row(v);
            match prev {
                None => mark(&mut hits, col, r, r),
                Some((pc, pr)) if pc >= col => mark(&mut hits, col, pr, r),
                Some((pc, pr)) => {
                    let mut from = pr;
                    for cc in pc + 1..=col {
                        let to = pr + (r - pr) * (cc - pc) as f64 / (col - pc) as f64;
                        mark(&mut hits, cc, from, to);
                        from = to;
                    }
                }
            }
            prev = Some((col, r));
        }
    }
    let most = hits.iter().copied().max().unwrap_or(0);
    Some(Counted {
        hits,
        most,
        range: [lo, hi],
        sweeps,
        step,
        period: p,
    })
}

/// What the sweeps were counted from.
#[derive(Clone, Debug, PartialEq)]
struct Key {
    generation: u64,
    line: String,
    map: (u64, u64),
    range: (usize, usize),
    periods: usize,
}

/// The last sweeps counted, kept until what they were made from changes.
#[derive(Default)]
pub struct Cache(Mutex<Option<(Key, Option<Arc<PersistView>>)>>);

// ---------------------------------------------------------------------------------------------------------------
// the session's side

impl Session {
    /// The line the persistence panel reads: the one chosen while it is there, else the first analog line.
    pub fn persist_line(&self) -> Option<&crate::analog::AnalogLine> {
        let d = self.doc.as_ref()?;
        let chosen = self
            .persist
            .line
            .as_ref()
            .and_then(|n| d.analog.iter().find(|a| &a.name == n));
        chosen.or(d.analog.first())
    }

    /// The persistence panel's sweeps (None: no analog line, or fewer than two rising crossings in the range);
    /// counted again only when what they are made from changes.
    pub fn persist_view(&self) -> Option<Arc<PersistView>> {
        let d = self.doc.as_ref()?;
        let a = self.persist_line()?;
        let (t0, t1) = scope_range(self, self.persist.scope).or_else(|| match self.persist.scope {
            Scope::Selection => scope_range(self, Scope::View),
            _ => None,
        })?;
        if a.values.is_empty() || a.dt <= 0.0 {
            return None;
        }
        let n = a.values.len();
        let k = |t: i64| (((t as f64 - a.t0) / a.dt).ceil().max(0.0) as usize).min(n);
        let (k0, mut k1) = (k(t0), k(t1));
        let truncated = k1 > k0 + SAMPLES_MAX;
        k1 = k1.min(k0 + SAMPLES_MAX);
        let key = Key {
            generation: d.generation,
            line: a.name.clone(),
            map: (a.map64.0.to_bits(), a.map64.1.to_bits()),
            range: (k0, k1),
            periods: self.persist.periods,
        };
        let mut g = self.persist_cache.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((k, v)) = g.as_ref()
            && *k == key
        {
            return v.clone();
        }
        let shown = |i: usize| a.values[i] as f64 * a.map64.0 + a.map64.1;
        let v = a.rising_crossings(k0, k1).and_then(|ups| {
            let Counted {
                hits,
                most,
                range: [lo, hi],
                sweeps,
                step,
                period: p,
            } = persist_of(&shown, &ups, (k0, k1), self.persist.periods)?;
            Some(Arc::new(PersistView {
                line: a.name.clone(),
                unit: a.unit.clone(),
                sweeps,
                crossings: ups.len(),
                step,
                period: p * a.dt,
                span: p * a.dt * self.persist.periods as f64,
                lo,
                hi,
                truncated,
                hits,
                most,
            }))
        });
        *g = Some((key, v.clone()));
        v
    }

    pub(crate) fn apply_persist(&mut self, c: PersistCmd) -> Result<(), String> {
        match c {
            PersistCmd::Line(l) => {
                if let Some(n) = &l {
                    let d = self.doc.as_ref().ok_or("no recording open")?;
                    if !d.analog.iter().any(|a| &a.name == n) {
                        return Err(format!("no analog line {n}"));
                    }
                }
                self.persist.line = l;
            }
            PersistCmd::Scope(s) => self.persist.scope = s,
            PersistCmd::Periods(n) => {
                if !(1..=PERIODS_MAX).contains(&n) {
                    return Err(format!("{}: {n}", crate::text::tr("persist.periods", self.lang)));
                }
                self.persist.periods = n;
            }
            PersistCmd::On(on) => self.persist.on = on,
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_square_wave_s_sweeps_fall_on_each_other() {
        // a square wave of 100 samples a period (0 then 1), rising at 50, 150, ...: two periods a sweep
        let value = |k: usize| if k % 100 >= 50 { 1.0 } else { 0.0 };
        let ups: Vec<usize> = (0..20).map(|i| 50 + 100 * i).collect();
        let Counted {
            hits,
            most,
            range,
            sweeps,
            step,
            period: p,
        } = persist_of(&value, &ups, (0, 2000), 2).unwrap();
        assert_eq!((range, p, step), ([0.0, 1.0], 100.0, 1));
        // the crossings a sweep's half (100 samples) inside the range: 150 .. 1850
        assert_eq!(sweeps, 18);
        // every sweep on the same cells: the top row and the bottom row, each column of either touched by all
        let top: Vec<u32> = hits[..COLS].to_vec();
        let bottom: Vec<u32> = hits[(ROWS - 1) * COLS..].to_vec();
        assert!(top.iter().chain(&bottom).all(|&c| c == 0 || c % 18 == 0));
        assert!(top.iter().any(|&c| c > 0) && bottom.iter().any(|&c| c > 0));
        // the middle rows only where it rises or falls (the edges: at the middle, half a period and a period each
        // side, the first one before the sweep's first sample), each in a column or two (a step between two samples
        // drawn across the columns between them), every sweep on it
        let mid = &hits[(ROWS / 2) * COLS..(ROWS / 2 + 1) * COLS];
        let on = mid.iter().filter(|&&c| c > 0).count();
        assert!(
            (4..=8).contains(&on) && mid.iter().all(|&c| c == 0 || c == 18),
            "{mid:?}"
        );
        // a level between two edges: every column on it, no gap
        let top = &hits[..COLS];
        let first = top.iter().position(|&c| c > 0).unwrap();
        assert!(top[first..first + 20].iter().all(|&c| c > 0), "{top:?}");
        assert!(most >= 18);
        // fewer than two crossings: none
        assert!(persist_of(&value, &[50], (0, 2000), 2).is_none());
    }
}
