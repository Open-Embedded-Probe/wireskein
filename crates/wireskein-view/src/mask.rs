//! The mask test (an oscilloscope's mask test for a recording), on the persistence panel's sweeps: a band the line is
//! allowed in, over the sweep's time, and each sweep tested against it. The band is made from the sweeps themselves
//! (each column's median of their values at its middle, as the line usually goes; widened by `x_tol` each side and
//! by `y_tol` up and down: `band_of`), or kept from a range that is known to be good and tested elsewhere
//! (`MaskCmd::Keep`). A sweep with a sample outside the band fails; the failed sweeps are counted, their samples
//! outside drawn on the persistence grid and gone through on the waveform (`MaskCmd::Next` / `Prev`).
//!
//! Worked out with the sweeps (`Session::persist_view`), kept until they or the mask's settings change.

use crate::persist::COLS;
use crate::session::Session;
use serde::{Deserialize, Serialize};

/// The most failed sweeps listed (the count goes on past it).
pub const FAILS_MAX: usize = 4096;
/// The columns the band reaches each side unless a time is set (on the grid of `COLS` columns; on another, as much
/// of the sweep: `x_cols_default`), and the most it can (an eighth of the columns: `x_cols_max`).
pub const X_COLS_DEFAULT: usize = 2;
pub const X_COLS_MAX: usize = COLS / 8;

/// The reach each side unless a time is set, on a grid of `cols` columns: a 128th of the sweep, at least a column.
pub fn x_cols_default(cols: usize) -> usize {
    (cols * X_COLS_DEFAULT / COLS).max(1)
}

/// The most reach each side on a grid of `cols` columns.
pub fn x_cols_max(cols: usize) -> usize {
    cols / 8
}

/// A band's edge on `cols` columns: each the most (`up`) or the least of the columns it covers of the edge's own (a
/// band kept on another grid; as it is when the columns are the same).
pub fn resample(edge: &[f64], cols: usize, up: bool) -> Vec<f64> {
    let n = edge.len();
    if n == cols || n == 0 {
        return edge.to_vec();
    }
    (0..cols)
        .map(|c| {
            let a = (c * n / cols).min(n - 1);
            let b = ((c + 1) * n).div_ceil(cols).clamp(a + 1, n);
            let it = edge[a..b].iter().copied();
            if up {
                it.fold(f64::NEG_INFINITY, f64::max)
            } else {
                it.fold(f64::INFINITY, f64::min)
            }
        })
        .collect()
}

/// The mask test's settings (`PersistCmd::Mask`).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct MaskSet {
    /// whether the sweeps are tested
    pub on: bool,
    /// the band's reach up and down from the line, as shown (None: a twentieth of its swing in the range)
    #[serde(default)]
    pub y_tol: Option<f64>,
    /// its reach each side in time, in seconds (None: `X_COLS_DEFAULT` columns)
    #[serde(default)]
    pub x_tol: Option<f64>,
    /// a band kept, tested against in place of the one made from the sweeps now
    #[serde(default)]
    pub kept: Option<Band>,
}

/// A band: each column's least and most allowed (as shown), over a sweep of `span` ticks of a line.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Band {
    pub line: String,
    pub span: f64,
    pub lo: Vec<f64>,
    pub hi: Vec<f64>,
}

/// What the mask test is told to do.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum MaskCmd {
    On(bool),
    /// the reach up and down, as shown (None: a twentieth of the swing)
    YTol(Option<f64>),
    /// it as typed ("50 mV", "0.1"; empty: a twentieth of the swing)
    YTolText(String),
    /// the reach each side, in seconds (None: `X_COLS_DEFAULT` columns)
    XTol(Option<f64>),
    /// it as typed ("2 us"; empty: the default)
    XTolText(String),
    /// the band made from the sweeps now kept, to test other ranges against
    Keep,
    /// the band kept let go (made from the sweeps again)
    Free,
    /// the waveform centred on the next (after the view's middle) or the previous failed sweep, its zoom kept
    Next,
    Prev,
}

/// A failed sweep: the tick of its crossing (its middle), its samples outside the band and the most one was outside.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct MaskFail {
    pub at: f64,
    pub samples: usize,
    pub worst: f64,
}

/// The sweeps tested.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MaskView {
    /// the band tested against, and whether it is one kept (and then whether it was kept over a sweep of another
    /// length: tested by the column all the same)
    pub band: Band,
    pub kept: bool,
    pub other_span: bool,
    /// the reaches used: up and down (as shown), each side (columns)
    pub y_tol: f64,
    pub x_cols: usize,
    /// the sweeps tested and failed, and their samples outside the band
    pub tested: usize,
    pub failed: usize,
    pub fail_samples: usize,
    /// the failed sweeps, in their order (at most `FAILS_MAX`)
    pub fails: Vec<MaskFail>,
    /// the samples outside the band in the persistence grid's cells, row by row from its top
    #[serde(skip)]
    pub fail_hits: Vec<u32>,
}

impl MaskView {
    /// Each cell's brightness with samples outside the band, 0 (none) to 255, row by row from the top: as
    /// `PersistView::shades`, at least 96 (a single sample outside stands out).
    pub fn fail_shades(&self) -> Vec<u8> {
        let most = self.fail_hits.iter().copied().max().unwrap_or(0);
        let top = (1.0 + most as f64).ln().max(1e-9);
        self.fail_hits
            .iter()
            .map(|&c| {
                if c == 0 {
                    0
                } else {
                    (96.0 + 159.0 * (1.0 + c as f64).ln() / top).round().min(255.0) as u8
                }
            })
            .collect()
    }

    /// The count as text: "failed / tested (samples outside)".
    pub fn count_text(&self) -> String {
        format!("{} / {} ({})", self.failed, self.tested, self.fail_samples)
    }
}

/// Where sample k of the sweep about crossing c, `w` samples long, falls across the grid: 0 to 1.
fn across(k: usize, c: usize, w: f64) -> f64 {
    (k as f64 - c as f64) / w + 0.5
}

fn col_of(x: f64, cols: usize) -> usize {
    ((x.clamp(0.0, 1.0) * cols as f64) as usize).min(cols - 1)
}

/// The band of the sweeps about `starts` (`w` samples each, the crossing at the middle; the samples before `len`
/// read): each column's median of the sweeps' values at its middle (between the two samples about it), then each
/// column the least and most of those `x_cols` each side (past the sweep's ends too), less and plus `y_tol`. A
/// column no sweep reaches: from the nearest one that does. `cols` columns.
pub fn band_of(
    value: &dyn Fn(usize) -> f64,
    len: usize,
    starts: &[usize],
    w: f64,
    x_cols: usize,
    y_tol: f64,
    cols: usize,
) -> (Vec<f64>, Vec<f64>) {
    // the medians of the columns and of `x` more each side (past the sweep's ends: an edge at an end reached too)
    let cols = cols.max(1);
    let x = x_cols.min(x_cols_max(cols));
    let mut mid = vec![f64::NAN; cols + 2 * x];
    let mut vals = Vec::with_capacity(starts.len());
    for (i, m) in mid.iter_mut().enumerate() {
        let col = i as f64 - x as f64;
        vals.clear();
        for &c in starts {
            let t = c as f64 + ((col + 0.5) / cols as f64 - 0.5) * w;
            let (k, f) = (t.floor(), t - t.floor());
            if k < 0.0 || k as usize + usize::from(f > 0.0) >= len {
                continue;
            }
            let a = value(k as usize);
            let v = if f > 0.0 {
                a + (value(k as usize + 1) - a) * f
            } else {
                a
            };
            if v.is_finite() {
                vals.push(v);
            }
        }
        if !vals.is_empty() {
            vals.sort_by(f64::total_cmp);
            *m = vals[vals.len() / 2];
        }
    }
    // a column without: the nearest one with
    if let Some(first) = mid.iter().position(|v| v.is_finite()) {
        let mut last = mid[first];
        for m in mid.iter_mut() {
            if m.is_finite() {
                last = *m;
            } else {
                *m = last;
            }
        }
    }
    let (mut lo, mut hi) = (vec![0.0; cols], vec![0.0; cols]);
    for col in 0..cols {
        let near = &mid[col..=col + 2 * x];
        lo[col] = near.iter().copied().fold(f64::INFINITY, f64::min) - y_tol;
        hi[col] = near.iter().copied().fold(f64::NEG_INFINITY, f64::max) + y_tol;
    }
    (lo, hi)
}

/// What `test` finds: the sweeps tested and failed, the samples outside, the failed sweeps (the index of each one's
/// crossing, its samples outside, the most one was outside; at most `FAILS_MAX`) and those samples in the grid's
/// cells (from `grid`'s top to its bottom).
#[derive(Clone, Debug, PartialEq)]
pub struct Tested {
    pub tested: usize,
    pub failed: usize,
    pub fail_samples: usize,
    pub fails: Vec<(usize, usize, f64)>,
    pub fail_hits: Vec<u32>,
}

/// Each sweep about `starts` (`w` samples, the samples before `k1`) tested: a sample outside the band of its column
/// fails it. The grid `cols` × `rows`, as the band's columns.
pub fn test(
    value: &dyn Fn(usize) -> f64,
    starts: &[usize],
    w: f64,
    k1: usize,
    (lo, hi): (&[f64], &[f64]),
    grid: [f64; 2],
    (cols, rows): (usize, usize),
) -> Tested {
    let cols = cols.min(lo.len()).min(hi.len()).max(1);
    let rows = rows.max(2);
    let mut out = Tested {
        tested: 0,
        failed: 0,
        fail_samples: 0,
        fails: vec![],
        fail_hits: vec![0; cols * rows],
    };
    let last = (rows - 1) as f64;
    let span = grid[1] - grid[0];
    for &c in starts {
        out.tested += 1;
        let a = (c as f64 - w / 2.0).ceil().max(0.0) as usize;
        let b = (c as f64 + w / 2.0).floor() as usize;
        let (mut n, mut worst) = (0, 0.0f64);
        for k in a..=b.min(k1.saturating_sub(1)) {
            let v = value(k);
            if !v.is_finite() {
                continue;
            }
            let col = col_of(across(k, c, w), cols);
            let off = if v < lo[col] {
                lo[col] - v
            } else if v > hi[col] {
                v - hi[col]
            } else {
                continue;
            };
            n += 1;
            worst = worst.max(off);
            if span > 0.0 {
                let r = ((grid[1] - v) / span * last).round();
                if (0.0..=last).contains(&r) {
                    out.fail_hits[r as usize * cols + col] += 1;
                }
            }
        }
        if n > 0 {
            out.failed += 1;
            out.fail_samples += n;
            if out.fails.len() < FAILS_MAX {
                out.fails.push((c, n, worst));
            }
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------------------------
// the session's side

impl Session {
    pub(crate) fn apply_mask(&mut self, c: MaskCmd) -> Result<(), String> {
        let m = &mut self.persist.mask;
        let tr = |k| crate::text::tr(k, self.lang);
        match c {
            MaskCmd::On(on) => m.on = on,
            MaskCmd::YTol(y) => {
                if y.is_some_and(|y| !(y.is_finite() && y >= 0.0)) {
                    return Err(format!("{}: {y:?}", tr("mask.y_tol")));
                }
                m.y_tol = y;
            }
            MaskCmd::YTolText(t) => {
                let t = t.trim();
                m.y_tol = if t.is_empty() {
                    None
                } else {
                    Some(
                        crate::limits::parse_si(t)
                            .filter(|y| y.is_finite() && *y >= 0.0)
                            .ok_or_else(|| format!("{}: {t}", tr("mask.y_tol")))?,
                    )
                };
            }
            MaskCmd::XTol(x) => {
                if x.is_some_and(|x| !(x.is_finite() && x >= 0.0)) {
                    return Err(format!("{}: {x:?}", tr("mask.x_tol")));
                }
                m.x_tol = x;
            }
            MaskCmd::XTolText(t) => {
                let t = t.trim();
                m.x_tol = if t.is_empty() {
                    None
                } else {
                    Some(
                        crate::time::parse_secs(t, false)
                            .filter(|x| x.is_finite() && *x >= 0.0)
                            .ok_or_else(|| format!("{}: {t}", tr("mask.x_tol")))?,
                    )
                };
            }
            MaskCmd::Keep => {
                let band = self
                    .persist_view()
                    .and_then(|v| v.mask.as_ref().map(|m| m.band.clone()))
                    .ok_or_else(|| tr("mask.none").to_string())?;
                self.persist.mask.kept = Some(band);
            }
            MaskCmd::Free => m.kept = None,
            MaskCmd::Next | MaskCmd::Prev => {
                let v = self.persist_view().ok_or_else(|| tr("persist.none").to_string())?;
                let mv = v.mask.as_ref().ok_or_else(|| tr("mask.none").to_string())?;
                let mid = self.view().vp.t0 + self.view().vp.span() / 2.0;
                let f = if c == MaskCmd::Next {
                    mv.fails.iter().find(|f| f.at > mid + 0.5)
                } else {
                    mv.fails.iter().rev().find(|f| f.at < mid - 0.5)
                };
                let at = f.ok_or_else(|| tr("mask.no_more").to_string())?.at;
                // the zoom kept: over the view, the sweeps tested move with it, so the next one is found from there
                self.center_on(at);
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::persist::ROWS;

    #[test]
    fn a_square_wave_s_band_and_a_glitch_outside_it() {
        // a square wave of 100 samples a period (0 then 1), rising at 50, 150, ...; one glitch to 0.5 at 725 (in the
        // low half before the rise at 750): two periods a sweep
        let value = |k: usize| {
            if k == 725 {
                0.5
            } else if k % 100 >= 50 {
                1.0
            } else {
                0.0
            }
        };
        let starts: Vec<usize> = (1..19).map(|i| 50 + 100 * i).collect();
        let (lo, hi) = band_of(&value, 2000, &starts, 200.0, 2, 0.05, COLS);
        // the levels' columns (a sweep: high, low, the rise at the middle, high, low): a band of 0.1 about each; the
        // edges' columns: from the low to the high
        let near = |(a, b): (f64, f64), (c, d): (f64, f64)| (a - c).abs() < 1e-12 && (b - d).abs() < 1e-12;
        let q = COLS / 8;
        assert!(near((lo[q], hi[q]), (0.95, 1.05)));
        assert!(near((lo[3 * q], hi[3 * q]), (-0.05, 0.05)));
        assert!(near((lo[COLS / 2], hi[COLS / 2]), (-0.05, 1.05)));
        // the glitch: in the sweeps about 650 and 750 only, one sample each
        let t = test(&value, &starts, 200.0, 2000, (&lo, &hi), [0.0, 1.0], (COLS, ROWS));
        assert_eq!((t.tested, t.failed, t.fail_samples), (18, 2, 2));
        assert_eq!(t.fails.iter().map(|f| f.0).collect::<Vec<_>>(), vec![650, 750]);
        assert!((t.fails[0].2 - 0.45).abs() < 1e-12);
        // its cell: the middle row
        let row = ((1.0 - 0.5) * (ROWS - 1) as f64).round() as usize;
        assert_eq!(t.fail_hits[row * COLS..(row + 1) * COLS].iter().sum::<u32>(), 2);
        assert_eq!(t.fail_hits.iter().sum::<u32>(), 2);
        // a band reaching 0.6 up and down: the glitch in it
        let (lo6, hi6) = band_of(&value, 2000, &starts, 200.0, 2, 0.6, COLS);
        let t = test(&value, &starts, 200.0, 2000, (&lo6, &hi6), [0.0, 1.0], (COLS, ROWS));
        assert_eq!((t.tested, t.failed), (18, 0));
    }

    #[test]
    fn a_band_kept_on_another_grid() {
        // to fewer columns: each the least / most of those it covers; to more: each the one it falls in
        let e = [0.0, 1.0, 2.0, 3.0];
        assert_eq!(resample(&e, 2, false), vec![0.0, 2.0]);
        assert_eq!(resample(&e, 2, true), vec![1.0, 3.0]);
        assert_eq!(resample(&e, 8, true), vec![0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0]);
        assert_eq!(resample(&e, 3, true), vec![1.0, 2.0, 3.0]);
        assert_eq!(resample(&e, 4, true), e.to_vec());
        // the reach each side: a 128th of the sweep, at least a column; at most an eighth of the columns
        assert_eq!(
            (x_cols_default(COLS), x_cols_default(1024), x_cols_default(64)),
            (2, 8, 1)
        );
        assert_eq!(x_cols_max(1024), 128);
    }
}
