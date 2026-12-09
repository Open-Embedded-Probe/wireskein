//! The mask test (an oscilloscope's mask test for a recording), on the persistence panel's sweeps: a band the line is
//! allowed in, over the sweep's time, and each sweep tested against it. The band is made from the sweeps themselves
//! (each column's median of their values at its middle, as the line usually goes; widened by `x_tol` each side and
//! by `y_tol` up and down: `band_of`), or kept from a range that is known to be good and tested elsewhere
//! (`MaskCmd::Keep`); and polygons drawn by hand where the line must not go (`MaskSet::polygons`: a sample in one
//! fails its sweep, as an oscilloscope's mask; with the band or alone, `MaskSet::band`). A sweep with a sample outside
//! the band fails; the failed sweeps are counted, their samples
//! outside drawn on the persistence grid and gone through on the waveform (`MaskCmd::Next` / `Prev`).
//!
//! Worked out with the sweeps (`Session::persist_view`), kept until they or the mask's settings change.

use crate::persist::COLS;
use crate::session::Session;
use serde::{Deserialize, Serialize};

/// The most failed sweeps listed (the count goes on past it).
pub const FAILS_MAX: usize = 4096;
/// The mask's edits kept to undo.
pub const UNDO_MAX: usize = 64;

/// The mask's edits undone and done again (`MaskCmd::Undo` / `Redo`): what of it is kept with the recording
/// (`MaskFile`) before each edit that changed it; a new edit lets what was undone go. Let go when another
/// recording's mask is read.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct History {
    pub undo: Vec<MaskFile>,
    pub redo: Vec<MaskFile>,
}
/// The most polygons, and the most corners of one.
pub const POLYGONS_MAX: usize = 32;
pub const CORNERS_MAX: usize = 256;

/// A polygon the line must not go into, drawn by hand on the persistence grid: its corners in order, each across the
/// sweep (0 its left end, 0.5 the crossing, 1 its right end) and its value as shown.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Polygon(pub Vec<[f64; 2]>);

impl Polygon {
    /// The same polygon moved by `by`: across, as far as its corners stay in 0 to 1 (its shape kept).
    pub fn moved(&self, by: [f64; 2]) -> Polygon {
        let lo = self.0.iter().map(|c| c[0]).fold(f64::INFINITY, f64::min);
        let hi = self.0.iter().map(|c| c[0]).fold(f64::NEG_INFINITY, f64::max);
        let dx = by[0].clamp(-lo, 1.0 - hi);
        Polygon(self.0.iter().map(|c| [c[0] + dx, c[1] + by[1]]).collect())
    }
    /// The edge nearest a point (its first corner's index) and how far it is, with `scale` turning a corner's
    /// across and value into a distance (as the grid draws them: its width, and its height over the value's range).
    pub fn nearest_edge(&self, p: [f64; 2], scale: [f64; 2]) -> Option<(usize, f64)> {
        let n = self.0.len();
        let s = |c: [f64; 2]| [c[0] * scale[0], c[1] * scale[1]];
        let q = s(p);
        (0..n)
            .map(|i| {
                let (a, b) = (s(self.0[i]), s(self.0[(i + 1) % n]));
                let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                let len2 = dx * dx + dy * dy;
                let t = if len2 > 0.0 {
                    (((q[0] - a[0]) * dx + (q[1] - a[1]) * dy) / len2).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let (x, y) = (a[0] + t * dx - q[0], a[1] + t * dy - q[1]);
                (i, (x * x + y * y).sqrt())
            })
            .filter(|x| x.1.is_finite())
            .min_by(|a, b| a.1.total_cmp(&b.1))
    }
    /// Whether it is one to keep: 3 to `CORNERS_MAX` corners, each finite and across the sweep 0 to 1.
    pub fn fits(&self) -> bool {
        (3..=CORNERS_MAX).contains(&self.0.len())
            && self
                .0
                .iter()
                .all(|[x, y]| x.is_finite() && y.is_finite() && (0.0..=1.0).contains(x))
    }

    /// Whether the point (across the sweep, value) is inside it (even-odd: a side crossed by a ray to the right).
    pub fn contains(&self, x: f64, y: f64) -> bool {
        let p = &self.0;
        let mut inside = false;
        let mut j = p.len().wrapping_sub(1);
        for i in 0..p.len() {
            let ([xi, yi], [xj, yj]) = (p[i], p[j]);
            if (yi > y) != (yj > y) && x < xj + (y - yj) / (yi - yj) * (xi - xj) {
                inside = !inside;
            }
            j = i;
        }
        inside
    }
}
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
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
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
    /// whether the band is tested (off: the polygons alone)
    #[serde(default = "yes")]
    pub band: bool,
    /// the polygons the line must not go into
    #[serde(default)]
    pub polygons: Vec<Polygon>,
}

fn yes() -> bool {
    true
}

impl Default for MaskSet {
    fn default() -> Self {
        MaskSet {
            on: false,
            y_tol: None,
            x_tol: None,
            kept: None,
            band: true,
            polygons: vec![],
        }
    }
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
    /// the band tested or not (the polygons alone)
    Band(bool),
    /// a polygon drawn (3 to `CORNERS_MAX` corners, each across the sweep 0 to 1 and a value as shown)
    AddPolygon(Polygon),
    /// a polygon taken away (its index), or all of them
    RemovePolygon(usize),
    ClearPolygons,
    /// a polygon's corner moved (across the sweep 0 to 1, a value as shown)
    MoveCorner {
        polygon: usize,
        corner: usize,
        to: [f64; 2],
    },
    /// a polygon's corner taken away (one of 3 corners is not: the polygon is taken away whole)
    RemoveCorner {
        polygon: usize,
        corner: usize,
    },
    /// a polygon moved whole by `by` (across the sweep, a value as shown): across, as far as it stays in 0 to 1
    MovePolygon {
        polygon: usize,
        by: [f64; 2],
    },
    /// a copy of a polygon added, moved by `by` as `MovePolygon` moves one
    CopyPolygon {
        polygon: usize,
        by: [f64; 2],
    },
    /// a corner added to a polygon after its corner `after` (on the edge from it to the next), at `at`
    InsertCorner {
        polygon: usize,
        after: usize,
        at: [f64; 2],
    },
    /// the last edit of the mask (its polygons, its band kept, its reaches, whether the band is tested) undone, or
    /// the last undone done again (`History`)
    Undo,
    Redo,
}

/// What of the mask is kept with the recording (`view/mask.json`'s `mask`, wireskein-format §5.11): the band's
/// reaches, whether it is tested, the band kept and the polygons, with the persistence's line they were made on (its
/// values are that line's as shown); not whether the test is on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MaskFile {
    #[serde(default)]
    pub line: Option<String>,
    #[serde(default = "yes")]
    pub band: bool,
    #[serde(default)]
    pub y_tol: Option<f64>,
    #[serde(default)]
    pub x_tol: Option<f64>,
    #[serde(default)]
    pub kept: Option<Band>,
    #[serde(default)]
    pub polygons: Vec<Polygon>,
}

impl MaskFile {
    /// The mask's settings as kept, made on the line `line`.
    pub fn of(set: &MaskSet, line: Option<String>) -> Self {
        MaskFile {
            line,
            band: set.band,
            y_tol: set.y_tol,
            x_tol: set.x_tol,
            kept: set.kept.clone(),
            polygons: set.polygons.clone(),
        }
    }

    /// Whether it holds nothing but the defaults (the line aside): not written unless the file had one.
    pub fn is_empty(&self) -> bool {
        self.band && self.y_tol.is_none() && self.x_tol.is_none() && self.kept.is_none() && self.polygons.is_empty()
    }

    /// Read from the entry's `mask` (None: not an object). What does not read is left out, as if not there: a reach
    /// that is not a number at or above 0, a band kept whose edges are not of one length of finite numbers, a
    /// polygon that `AddPolygon` would refuse; at most `POLYGONS_MAX`.
    pub fn from_value(v: &serde_json::Value) -> Option<Self> {
        let o = v.as_object()?;
        let reach = |k: &str| o.get(k).and_then(|x| x.as_f64()).filter(|x| x.is_finite() && *x >= 0.0);
        let kept = o
            .get("kept")
            .and_then(|b| serde_json::from_value::<Band>(b.clone()).ok())
            .filter(|b| {
                !b.lo.is_empty()
                    && b.lo.len() == b.hi.len()
                    && b.span.is_finite()
                    && b.span > 0.0
                    && b.lo.iter().chain(&b.hi).all(|x| x.is_finite())
            });
        let polygons = o
            .get("polygons")
            .and_then(|p| p.as_array())
            .map(|ps| {
                ps.iter()
                    .filter_map(|p| serde_json::from_value::<Polygon>(p.clone()).ok())
                    .filter(Polygon::fits)
                    .take(POLYGONS_MAX)
                    .collect()
            })
            .unwrap_or_default();
        Some(MaskFile {
            line: o.get("line").and_then(|l| l.as_str()).map(str::to_string),
            band: o.get("band").and_then(|b| b.as_bool()).unwrap_or(true),
            y_tol: reach("y_tol"),
            x_tol: reach("x_tol"),
            kept,
            polygons,
        })
    }

    /// Put into the mask's settings (whether it is tested left as it is).
    pub fn apply(&self, set: &mut MaskSet) {
        set.band = self.band;
        set.y_tol = self.y_tol;
        set.x_tol = self.x_tol;
        set.kept = self.kept.clone();
        set.polygons = self.polygons.clone();
    }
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
/// (`band`: else none) or inside one of `polygons` fails it (how far outside: from the band; 0 in a polygon only).
/// The grid `cols` × `rows`, as the band's columns.
#[allow(clippy::too_many_arguments)]
pub fn test(
    value: &dyn Fn(usize) -> f64,
    starts: &[usize],
    w: f64,
    k1: usize,
    (lo, hi): (&[f64], &[f64]),
    band: bool,
    polygons: &[Polygon],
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
            let x = across(k, c, w);
            let col = col_of(x, cols);
            let off = if band && v < lo[col] {
                lo[col] - v
            } else if band && v > hi[col] {
                v - hi[col]
            } else if polygons.iter().any(|p| p.contains(x, v)) {
                0.0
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
    /// The mask's settings as kept with the recording, on the persistence's line now.
    pub fn mask_file(&self) -> MaskFile {
        MaskFile::of(&self.persist.mask, self.persist_line().map(|a| a.name.clone()))
    }

    /// A command to the mask test; what of it is kept with the recording (`view/mask.json`), when that changed,
    /// put in the recording to write with its markers (unsaved as they are).
    pub(crate) fn apply_mask(&mut self, c: MaskCmd) -> Result<(), String> {
        let before = self.mask_file();
        match c {
            MaskCmd::Undo | MaskCmd::Redo => {
                let undo = matches!(c, MaskCmd::Undo);
                let h = &mut self.mask_history;
                let (from, to) = if undo {
                    (&mut h.undo, &mut h.redo)
                } else {
                    (&mut h.redo, &mut h.undo)
                };
                let f = from.pop().ok_or_else(|| {
                    crate::text::tr(if undo { "mask.no_undo" } else { "mask.no_redo" }, self.lang).to_string()
                })?;
                to.push(before.clone());
                f.apply(&mut self.persist.mask);
                if undo {
                    self.edits.mask_undone();
                } else {
                    self.edits.mask_redone();
                }
            }
            c => {
                self.apply_mask_setting(c)?;
                if self.mask_file() != before {
                    let h = &mut self.mask_history;
                    h.undo.push(before.clone());
                    if h.undo.len() > UNDO_MAX {
                        h.undo.remove(0);
                    }
                    h.redo.clear();
                    self.edits.made(crate::undo::Edit::Mask, None);
                }
            }
        }
        let now = self.mask_file();
        if now != before
            && let Some(d) = self.doc.as_mut()
            && (d.view_mask.is_some() || !now.is_empty())
        {
            d.view_mask = serde_json::to_value(&now).ok();
            d.markers.dirty = true;
        }
        Ok(())
    }

    /// The mask kept in the recording opened (`Document::view_mask`) put into the settings (unless it is the file
    /// open, `again`: its settings as the user left them); the settings then kept in it when there is anything to
    /// keep, as the measurements' are.
    pub(crate) fn mask_on_open(&mut self, doc: &mut crate::document::Document, again: bool) {
        if !again {
            // another recording's: its edits are not undone here
            self.mask_history = History::default();
            self.edits.clear();
        }
        if !again && let Some(f) = doc.view_mask.as_ref().and_then(MaskFile::from_value) {
            f.apply(&mut self.persist.mask);
            if let Some(l) = f.line.filter(|l| doc.analog.iter().any(|a| &a.name == l)) {
                self.persist.line = Some(l);
            }
        }
        let line = self
            .persist
            .line
            .as_ref()
            .filter(|l| doc.analog.iter().any(|a| &a.name == *l))
            .or(doc.analog.first().map(|a| &a.name))
            .cloned();
        let now = MaskFile::of(&self.persist.mask, line);
        if doc.view_mask.is_some() || !now.is_empty() {
            doc.view_mask = serde_json::to_value(&now).ok();
        }
    }

    fn apply_mask_setting(&mut self, c: MaskCmd) -> Result<(), String> {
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
            MaskCmd::Band(on) => m.band = on,
            MaskCmd::AddPolygon(p) => {
                if !p.fits() {
                    return Err(tr("mask.bad_polygon").to_string());
                }
                if m.polygons.len() >= POLYGONS_MAX {
                    return Err(format!("{} ({POLYGONS_MAX})", tr("mask.too_many_polygons")));
                }
                m.polygons.push(p);
            }
            MaskCmd::RemovePolygon(i) => {
                if i >= m.polygons.len() {
                    return Err(format!("{}: {i}", tr("mask.no_polygon")));
                }
                m.polygons.remove(i);
            }
            MaskCmd::ClearPolygons => m.polygons.clear(),
            MaskCmd::MoveCorner { polygon, corner, to } => {
                let p = m
                    .polygons
                    .get_mut(polygon)
                    .ok_or_else(|| format!("{}: {polygon}", tr("mask.no_polygon")))?;
                let [x, y] = to;
                if !(x.is_finite() && y.is_finite()) {
                    return Err(tr("mask.bad_polygon").to_string());
                }
                *p.0.get_mut(corner)
                    .ok_or_else(|| format!("{}: {corner}", tr("mask.no_corner")))? = [x.clamp(0.0, 1.0), y];
            }
            MaskCmd::MovePolygon { polygon, by } | MaskCmd::CopyPolygon { polygon, by } => {
                let copy = matches!(c, MaskCmd::CopyPolygon { .. });
                let p = m
                    .polygons
                    .get(polygon)
                    .ok_or_else(|| format!("{}: {polygon}", tr("mask.no_polygon")))?;
                if !(by[0].is_finite() && by[1].is_finite()) {
                    return Err(tr("mask.bad_polygon").to_string());
                }
                let q = p.moved(by);
                if copy {
                    if m.polygons.len() >= POLYGONS_MAX {
                        return Err(format!("{} ({POLYGONS_MAX})", tr("mask.too_many_polygons")));
                    }
                    m.polygons.push(q);
                } else {
                    m.polygons[polygon] = q;
                }
            }
            MaskCmd::InsertCorner { polygon, after, at } => {
                let p = m
                    .polygons
                    .get_mut(polygon)
                    .ok_or_else(|| format!("{}: {polygon}", tr("mask.no_polygon")))?;
                if after >= p.0.len() {
                    return Err(format!("{}: {after}", tr("mask.no_corner")));
                }
                if p.0.len() >= CORNERS_MAX || !(at[0].is_finite() && at[1].is_finite()) {
                    return Err(tr("mask.bad_polygon").to_string());
                }
                p.0.insert(after + 1, [at[0].clamp(0.0, 1.0), at[1]]);
            }
            MaskCmd::RemoveCorner { polygon, corner } => {
                let p = m
                    .polygons
                    .get_mut(polygon)
                    .ok_or_else(|| format!("{}: {polygon}", tr("mask.no_polygon")))?;
                if corner >= p.0.len() {
                    return Err(format!("{}: {corner}", tr("mask.no_corner")));
                }
                if p.0.len() > 3 {
                    p.0.remove(corner);
                } else {
                    m.polygons.remove(polygon);
                }
            }
            MaskCmd::Undo | MaskCmd::Redo => unreachable!("in apply_mask"),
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
        let t = test(
            &value,
            &starts,
            200.0,
            2000,
            (&lo, &hi),
            true,
            &[],
            [0.0, 1.0],
            (COLS, ROWS),
        );
        assert_eq!((t.tested, t.failed, t.fail_samples), (18, 2, 2));
        assert_eq!(t.fails.iter().map(|f| f.0).collect::<Vec<_>>(), vec![650, 750]);
        assert!((t.fails[0].2 - 0.45).abs() < 1e-12);
        // its cell: the middle row
        let row = ((1.0 - 0.5) * (ROWS - 1) as f64).round() as usize;
        assert_eq!(t.fail_hits[row * COLS..(row + 1) * COLS].iter().sum::<u32>(), 2);
        assert_eq!(t.fail_hits.iter().sum::<u32>(), 2);
        // a band reaching 0.6 up and down: the glitch in it
        let (lo6, hi6) = band_of(&value, 2000, &starts, 200.0, 2, 0.6, COLS);
        let t = test(
            &value,
            &starts,
            200.0,
            2000,
            (&lo6, &hi6),
            true,
            &[],
            [0.0, 1.0],
            (COLS, ROWS),
        );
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

    #[test]
    fn a_polygon_s_inside() {
        // a square and a triangle; on an edge's line outside, a corner's height
        let sq = Polygon(vec![[0.2, 0.0], [0.4, 0.0], [0.4, 1.0], [0.2, 1.0]]);
        assert!(sq.contains(0.3, 0.5) && !sq.contains(0.1, 0.5) && !sq.contains(0.5, 0.5) && !sq.contains(0.3, 1.5));
        let tri = Polygon(vec![[0.0, 0.0], [1.0, 0.0], [0.5, 1.0]]);
        assert!(tri.contains(0.5, 0.5) && !tri.contains(0.1, 0.9) && !tri.contains(0.9, 0.9));
        // a sweep through the square: tested with the polygon alone (no band), each of its samples in it fails it
        let value = |_k: usize| 0.5;
        let flat = vec![0.0; COLS];
        let t = test(
            &value,
            &[100],
            100.0,
            1000,
            (&flat, &flat),
            false,
            std::slice::from_ref(&sq),
            [0.0, 1.0],
            (COLS, ROWS),
        );
        // the samples 50 to 150 across 0 to 1: those from 70 to 90 (0.2 to 0.4) in it, an end on its side or not
        assert_eq!((t.tested, t.failed), (1, 1));
        assert!((20..=21).contains(&t.fail_samples), "{}", t.fail_samples);
        assert_eq!(t.fails[0].2, 0.0);
        // a line beside it: none
        let t = test(
            &|_| 1.5,
            &[100],
            100.0,
            1000,
            (&flat, &flat),
            false,
            &[sq],
            [0.0, 1.0],
            (COLS, ROWS),
        );
        assert_eq!(t.failed, 0);
    }
}
