//! Persistence (an oscilloscope's persistence for a recording): an analog line's periods drawn over each other. Each
//! crossing of the trigger's level in the range (the selection's, the view's while none is selected, or the whole
//! part), rising or falling (`Slope`), the level the middle of its least and most there unless one is set
//! (`AnalogLine::crossings`, with its hysteresis), and not within the holdoff after the last one that did
//! (`PersistSet::holdoff`: a glitch or a runt between two edges not taken as one), starts a sweep of `periods` periods (the median gap between the
//! crossings) with the crossing at its middle, as a trigger would; every sweep's samples, as shown, joined, are
//! counted in a grid of cells (`COLS` × `ROWS` unless the panel asks for one as large as it draws it:
//! `PersistSet::grid`, `grid_for`) over the sweep's time and, upward, the range's least to most or the
//! line's scale as its lane shows it (`YScale`; what is outside it left out, as a screen would). Drawn in both apps
//! with each cell's count as its brightness (logarithmic: one stray sweep still shows), so what the line does most
//! often stands out and a rare glitch shows faintly.
//!
//! Worked out when it is asked for and kept until the line, its samples, the range or the settings change
//! (`Session::persist_view`).

use crate::session::Session;
use crate::stats::{Scope, scope_range};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex};

/// The grid's columns (time) and rows (value) unless the panel asks for others (`PersistSet::grid`), and the least
/// and most it can ask for.
pub const COLS: usize = 256;
pub const ROWS: usize = 128;
pub const COLS_MIN: usize = 64;
pub const ROWS_MIN: usize = 32;
pub const COLS_MAX: usize = 2048;
pub const ROWS_MAX: usize = 1024;
/// A grid asked for by a size is a whole number of this many cells each way (a panel resized a little keeps it).
pub const GRID_STEP: usize = 32;

/// The grid for a panel drawing it `width` × `height` pixels: a cell a pixel or so (so it is drawn without
/// stretching each cell into steps), rounded up to `GRID_STEP`, within the least and the most.
pub fn grid_for(width: f64, height: f64) -> (usize, usize) {
    let fit = |x: f64, min: usize, max: usize| {
        let x = if x.is_finite() { x.max(0.0).ceil() as usize } else { 0 };
        (x.div_ceil(GRID_STEP) * GRID_STEP).clamp(min, max)
    };
    (fit(width, COLS_MIN, COLS_MAX), fit(height, ROWS_MIN, ROWS_MAX))
}
/// The most samples of the range read (a longer range: its first ones, `PersistView::truncated`), and the most
/// sweeps drawn (past it: every k-th crossing).
pub const SAMPLES_MAX: usize = 1 << 20;
pub const SWEEPS_MAX: usize = 4096;
/// The periods a sweep spans, at most.
pub const PERIODS_MAX: usize = 16;

/// The edge of the trigger: the line crossing its level upward or downward.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Slope {
    #[default]
    Rising,
    Falling,
}

impl Slope {
    pub const ALL: [Slope; 2] = [Slope::Rising, Slope::Falling];
    /// The text key of its name (`text::tr`).
    pub fn text_key(self) -> &'static str {
        match self {
            Slope::Rising => "persist.rising",
            Slope::Falling => "persist.falling",
        }
    }
}

/// What the grid's bottom and top are.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum YScale {
    /// the least and most of the line in the range (all of it shown)
    #[default]
    Range,
    /// the line's scale as its lane shows it (`ChannelStyle::range`, else its least and most): the panel as the
    /// waveform, what is outside it left out
    Lane,
}

impl YScale {
    pub const ALL: [YScale; 2] = [YScale::Range, YScale::Lane];
    /// The text key of its name (`text::tr`).
    pub fn text_key(self) -> &'static str {
        match self {
            YScale::Range => "persist.y_range",
            YScale::Lane => "persist.y_lane",
        }
    }
}

/// The persistence panel's settings (`Command::Persist`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PersistSet {
    /// the analog line (by name; None: the first)
    pub line: Option<String>,
    pub scope: Scope,
    /// the periods a sweep spans (1 to `PERIODS_MAX`)
    pub periods: usize,
    /// the trigger's edge, and its level as shown (None: the middle of the line's least and most in the range)
    #[serde(default)]
    pub slope: Slope,
    #[serde(default)]
    pub level: Option<f64>,
    /// the holdoff, in seconds: a crossing within it after the last one that started a sweep starts none (None: every
    /// crossing starts one)
    #[serde(default)]
    pub holdoff: Option<f64>,
    /// the grid's bottom and top
    #[serde(default)]
    pub y: YScale,
    /// the grid's columns and rows (None: `COLS` × `ROWS`)
    #[serde(default)]
    pub grid: Option<(usize, usize)>,
    /// the mask test of the sweeps
    #[serde(default)]
    pub mask: crate::mask::MaskSet,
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
            slope: Slope::Rising,
            level: None,
            holdoff: None,
            y: YScale::Range,
            grid: None,
            mask: Default::default(),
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
    Slope(Slope),
    /// the trigger's level as shown (None: the middle)
    Level(Option<f64>),
    /// the level as typed: a number, with an SI prefix and the unit or not ("1.65", "300 mV"; empty: the middle)
    LevelText(String),
    /// the holdoff, in seconds (None: none)
    Holdoff(Option<f64>),
    /// it as typed ("800 us", "0.8 ms"; empty: none)
    HoldoffText(String),
    Y(YScale),
    /// the grid's columns and rows (each within its least and most; None: `COLS` × `ROWS`)
    Grid(Option<(usize, usize)>),
    /// the grid for a panel drawing it so many pixels wide and high (`grid_for`)
    GridFor {
        width: f64,
        height: f64,
    },
    /// the mask test (`mask`)
    Mask(crate::mask::MaskCmd),
    On(bool),
}

/// The sweeps counted.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PersistView {
    pub line: String,
    pub unit: String,
    /// the sweeps drawn, of the crossings found (every `step`-th taken), and the crossings within the holdoff (none
    /// started)
    pub sweeps: usize,
    pub crossings: usize,
    pub step: usize,
    pub held: usize,
    /// the holdoff, in ticks (0: none)
    pub holdoff: f64,
    /// a period and a sweep, in ticks
    pub period: f64,
    pub span: f64,
    /// the grid's bottom and top (as shown): the least and most value over the range, or the lane's scale
    pub lo: f64,
    pub hi: f64,
    /// the trigger: its edge and its level (as shown; the middle when none is set)
    pub slope: Slope,
    pub level: f64,
    /// the least and most value (as shown) over the range
    pub data: [f64; 2],
    /// whether the range had more than `SAMPLES_MAX` samples (the first ones read)
    pub truncated: bool,
    /// the sweeps tested against the mask (None: the test off)
    pub mask: Option<crate::mask::MaskView>,
    /// the grid's columns and rows
    pub cols: usize,
    pub rows: usize,
    /// each cell's count, row by row from the top (`hi`), `cols` a row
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

    /// The line's range as text: `line: least … most` (over the range, whatever the grid's scale).
    pub fn range_text(&self) -> String {
        let f = crate::stats::fmt_value;
        format!(
            "{}: {} … {}",
            self.line,
            f(self.data[0], &self.unit),
            f(self.data[1], &self.unit)
        )
    }

    /// The trigger's level as text, with its unit.
    pub fn level_text(&self) -> String {
        crate::stats::fmt_value(self.level, &self.unit)
    }

    /// Where a value is down the grid: 0 at its top (`hi`), 1 at its bottom (`lo`); outside 0 to 1 when the value is
    /// outside them.
    pub fn y_of(&self, v: f64) -> f64 {
        if self.hi > self.lo {
            (self.hi - v) / (self.hi - self.lo)
        } else {
            0.5
        }
    }

    /// The times under the grid's left edge, middle (the crossing) and right edge, as text.
    pub fn ends_texts(&self, tick_hz: f64) -> [String; 3] {
        let h = self.span / 2.0 / tick_hz;
        [-h, 0.0, h].map(crate::time::fmt_time)
    }
}

/// What `persist_of` counts: each cell's count (row by row from the top) and the most, the grid's bottom and top and
/// the values' least and most, the sweeps drawn and every how many crossings, and a period (in samples).
#[derive(Clone, Debug, PartialEq)]
pub struct Counted {
    pub hits: Vec<u32>,
    pub most: u32,
    pub range: [f64; 2],
    pub data: [f64; 2],
    /// the crossings of the sweeps drawn, and a sweep's samples
    pub starts: Vec<usize>,
    pub width: f64,
    pub sweeps: usize,
    pub step: usize,
    pub period: f64,
    /// the crossings within the holdoff
    pub held: usize,
}

/// The crossings `ups` (in order) that a trigger with a holdoff of `holdoff` samples takes: each one at least
/// `holdoff` after the last one taken (0 or less: all of them).
pub fn held_off(ups: &[usize], holdoff: f64) -> Vec<usize> {
    if holdoff <= 0.0 {
        return ups.to_vec();
    }
    let mut out: Vec<usize> = Vec::with_capacity(ups.len());
    for &c in ups {
        if out.last().is_none_or(|&l| (c - l) as f64 >= holdoff) {
            out.push(c);
        }
    }
    out
}

/// The sweeps of `values` (sample k as shown) around the crossings `ups` (indices into the samples), in samples
/// `k0..k1`: `periods` periods each, the crossing at the middle; a sweep not all in the range left out. The grid from
/// `scale`'s bottom to its top (None: the values' least and most in the range; what is outside it left out). A
/// crossing within `holdoff` samples after the last one taken starts none (`held_off`); the period is the median gap
/// between all of them all the same (a holdoff of a period and a half: every other period, each sweep as long).
/// None: fewer than two crossings. The grid `cols` × `rows`.
#[allow(clippy::too_many_arguments)]
pub fn persist_of(
    value: &dyn Fn(usize) -> f64,
    ups: &[usize],
    (k0, k1): (usize, usize),
    periods: usize,
    scale: Option<[f64; 2]>,
    holdoff: f64,
    (cols, rows): (usize, usize),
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
    let data = [lo, hi];
    if let Some([a, b]) = scale.filter(|[a, b]| a.is_finite() && b.is_finite() && b > a) {
        (lo, hi) = (a, b);
    }
    let taken = held_off(ups, holdoff);
    let held = ups.len() - taken.len();
    let inside: Vec<usize> = taken
        .iter()
        .copied()
        .filter(|&c| c as f64 - w / 2.0 >= k0 as f64 && c as f64 + w / 2.0 <= k1 as f64)
        .collect();
    let step = inside.len().div_ceil(SWEEPS_MAX).max(1);
    let (cols, rows) = (cols.max(1), rows.max(2));
    let mut hits = vec![0u32; cols * rows];
    // a value's row from the top, not yet rounded (above the top or below the bottom outside 0 to ROWS - 1); a
    // column's cells from one such row to another counted once, those outside the grid left out
    let last = (rows - 1) as f64;
    let row = |v: f64| ((hi - v) / (hi - lo)) * last;
    let mark = |hits: &mut [u32], col: usize, a: f64, b: f64| {
        let (a, b) = (a.min(b).round(), a.max(b).round());
        if b < 0.0 || a > last {
            return;
        }
        let (r0, r1) = (a.max(0.0) as usize, b.min(last) as usize);
        for rr in r0..=r1 {
            hits[rr * cols + col] += 1;
        }
    };
    let starts: Vec<usize> = inside.iter().copied().step_by(step).collect();
    let sweeps = starts.len();
    for &c in &starts {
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
            let col = ((x * cols as f64) as usize).min(cols - 1);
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
        data,
        starts,
        width: w,
        sweeps,
        step,
        period: p,
        held,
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
    slope: Slope,
    level: Option<u64>,
    holdoff: Option<u64>,
    scale: Option<(u64, u64)>,
    grid: (usize, usize),
    /// the mask's reaches, the band kept, whether the band is tested and the polygons, when it is on
    #[allow(clippy::type_complexity)]
    mask: Option<(
        Option<u64>,
        Option<u64>,
        Option<crate::mask::Band>,
        bool,
        Vec<crate::mask::Polygon>,
    )>,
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
        let set = &self.persist;
        let grid = set.grid.unwrap_or((COLS, ROWS));
        let scale = match set.y {
            YScale::Range => None,
            YScale::Lane => self.analog_scale(&a.name).ok(),
        };
        let key = Key {
            generation: d.generation,
            line: a.name.clone(),
            map: (a.map64.0.to_bits(), a.map64.1.to_bits()),
            range: (k0, k1),
            periods: set.periods,
            slope: set.slope,
            level: set.level.map(f64::to_bits),
            holdoff: set.holdoff.map(f64::to_bits),
            scale: scale.map(|[a, b]| (a.to_bits(), b.to_bits())),
            grid,
            mask: set.mask.on.then(|| {
                let m = &set.mask;
                (
                    m.y_tol.map(f64::to_bits),
                    m.x_tol.map(f64::to_bits),
                    m.kept.clone(),
                    m.band,
                    m.polygons.clone(),
                )
            }),
        };
        let mut g = self.persist_cache.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((k, v)) = g.as_ref()
            && *k == key
        {
            return v.clone();
        }
        let (g0, o0) = a.map64;
        let shown = |i: usize| a.values[i] as f64 * g0 + o0;
        // the level set, as the samples have it (the gain is above 0)
        let raw = set.level.map(|l| (l - o0) / g0);
        let falling = set.slope == Slope::Falling;
        // the holdoff in samples
        let holdoff = set.holdoff.map_or(0.0, |h| h * d.tick_hz / a.dt);
        let v = a.crossings(k0, k1, falling, raw).and_then(|ups| {
            let Counted {
                hits,
                most,
                range: [lo, hi],
                data,
                starts,
                width,
                sweeps,
                step,
                period: p,
                held,
            } = persist_of(&shown, &ups, (k0, k1), set.periods, scale, holdoff, grid)?;
            let mask = set.mask.on.then(|| {
                use crate::mask::{Band, MaskFail, MaskView, band_of, resample, test, x_cols_default, x_cols_max};
                let m = &set.mask;
                let span = p * a.dt * set.periods as f64;
                let y_tol = m.y_tol.unwrap_or((data[1] - data[0]) / 20.0);
                let cols = grid.0;
                let x_cols = m.x_tol.map_or(x_cols_default(cols), |x| {
                    ((x * d.tick_hz / span * cols as f64).round() as usize).min(x_cols_max(cols))
                });
                let band = match &m.kept {
                    // kept on a grid of other columns: on these (each the least and most of those it covers)
                    Some(b) => Band {
                        lo: resample(&b.lo, cols, false),
                        hi: resample(&b.hi, cols, true),
                        ..b.clone()
                    },
                    None => {
                        let (blo, bhi) = band_of(&shown, a.values.len(), &starts, width, x_cols, y_tol, cols);
                        Band {
                            line: a.name.clone(),
                            span,
                            lo: blo,
                            hi: bhi,
                        }
                    }
                };
                let t = test(
                    &shown,
                    &starts,
                    width,
                    k1,
                    (&band.lo, &band.hi),
                    m.band,
                    &m.polygons,
                    [lo, hi],
                    grid,
                );
                MaskView {
                    kept: m.kept.is_some(),
                    other_span: m.kept.is_some() && (band.span - span).abs() > span * 0.01,
                    band,
                    y_tol,
                    x_cols,
                    tested: t.tested,
                    failed: t.failed,
                    fail_samples: t.fail_samples,
                    fails: t
                        .fails
                        .iter()
                        .map(|&(c, samples, worst)| MaskFail {
                            at: a.t0 + c as f64 * a.dt,
                            samples,
                            worst,
                        })
                        .collect(),
                    fail_hits: t.fail_hits,
                }
            });
            Some(Arc::new(PersistView {
                line: a.name.clone(),
                unit: a.unit.clone(),
                sweeps,
                crossings: ups.len(),
                step,
                held,
                holdoff: holdoff * a.dt,
                period: p * a.dt,
                span: p * a.dt * set.periods as f64,
                lo,
                hi,
                slope: set.slope,
                level: set.level.unwrap_or((data[0] + data[1]) / 2.0),
                data,
                mask,
                truncated,
                cols: grid.0,
                rows: grid.1,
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
            PersistCmd::Slope(s) => self.persist.slope = s,
            PersistCmd::Level(l) => {
                if l.is_some_and(|l| !l.is_finite()) {
                    return Err(format!("{}: {l:?}", crate::text::tr("persist.level", self.lang)));
                }
                self.persist.level = l;
            }
            PersistCmd::LevelText(t) => {
                let t = t.trim();
                let l = if t.is_empty() {
                    None
                } else {
                    Some(
                        crate::limits::parse_si(t)
                            .filter(|l| l.is_finite())
                            .ok_or_else(|| format!("{}: {t}", crate::text::tr("persist.level", self.lang)))?,
                    )
                };
                self.persist.level = l;
            }
            PersistCmd::Holdoff(h) => {
                if h.is_some_and(|h| !h.is_finite() || h < 0.0) {
                    return Err(format!("{}: {h:?}", crate::text::tr("persist.holdoff", self.lang)));
                }
                self.persist.holdoff = h.filter(|&h| h > 0.0);
            }
            PersistCmd::HoldoffText(t) => {
                let t = t.trim();
                let h = if t.is_empty() {
                    None
                } else {
                    Some(
                        crate::time::parse_secs(t, false)
                            .filter(|h| h.is_finite() && *h >= 0.0)
                            .ok_or_else(|| format!("{}: {t}", crate::text::tr("persist.holdoff", self.lang)))?,
                    )
                };
                self.persist.holdoff = h.filter(|&h| h > 0.0);
            }
            PersistCmd::Y(y) => self.persist.y = y,
            PersistCmd::Grid(g) => {
                self.persist.grid = g.map(|(c, r)| (c.clamp(COLS_MIN, COLS_MAX), r.clamp(ROWS_MIN, ROWS_MAX)));
            }
            PersistCmd::GridFor { width, height } => self.persist.grid = Some(grid_for(width, height)),
            PersistCmd::Mask(m) => self.apply_mask(m)?,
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
            ..
        } = persist_of(&value, &ups, (0, 2000), 2, None, 0.0, (COLS, ROWS)).unwrap();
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
        assert!(persist_of(&value, &[50], (0, 2000), 2, None, 0.0, (COLS, ROWS)).is_none());
    }

    #[test]
    fn a_scale_of_its_own_leaves_out_what_is_outside_it() {
        // the same square wave on a scale of 0.5 to 2: the low level (0) below the grid, left out; the high one (1)
        // on the row two thirds of the way up; the edges from 0.5 up to 1
        let value = |k: usize| if k % 100 >= 50 { 1.0 } else { 0.0 };
        let ups: Vec<usize> = (0..20).map(|i| 50 + 100 * i).collect();
        let c = persist_of(&value, &ups, (0, 2000), 2, Some([0.5, 2.0]), 0.0, (COLS, ROWS)).unwrap();
        assert_eq!((c.range, c.data), ([0.5, 2.0], [0.0, 1.0]));
        let row = |r: usize| &c.hits[r * COLS..(r + 1) * COLS];
        let bottom = row(ROWS - 1).iter().filter(|&&n| n > 0).count();
        assert!(
            (1..=8).contains(&bottom),
            "the edges reach the bottom, the low level left out: {bottom}"
        );
        let high = ((2.0 - 1.0) / 1.5 * (ROWS - 1) as f64).round() as usize;
        assert!(row(high).iter().filter(|&&n| n > 0).count() > COLS / 3);
        assert!((0..high - 1).all(|r| row(r).iter().all(|&n| n == 0)));
        // a scale with nothing in it: the values' own
        let c = persist_of(&value, &ups, (0, 2000), 2, Some([1.0, 1.0]), 0.0, (COLS, ROWS)).unwrap();
        assert_eq!(c.range, [0.0, 1.0]);
    }

    #[test]
    fn a_holdoff_takes_no_crossing_within_it() {
        // a crossing 30 samples after each one: within a holdoff of 80, left; the period the median of all the gaps
        let ups = [100, 130, 200, 230, 300, 330];
        assert_eq!(held_off(&ups, 80.0), vec![100, 200, 300]);
        assert_eq!(held_off(&ups, 0.0), ups.to_vec());
        // a holdoff of a gap exactly: taken
        assert_eq!(held_off(&[0, 50, 100], 50.0), vec![0, 50, 100]);
        // a holdoff past a period and a half: every other one
        assert_eq!(held_off(&[0, 100, 200, 300, 400], 150.0), vec![0, 200, 400]);
        let value = |k: usize| if k % 100 >= 50 { 1.0 } else { 0.0 };
        let ups: Vec<usize> = (0..20).map(|i| 50 + 100 * i).collect();
        let c = persist_of(&value, &ups, (0, 2000), 2, None, 150.0, (COLS, ROWS)).unwrap();
        assert_eq!((c.period, c.sweeps, c.held), (100.0, 9, 10));
    }

    #[test]
    fn a_grid_as_large_as_it_is_drawn() {
        // rounded up to 32 each way, within the least and the most
        assert_eq!(grid_for(720.0, 360.0), (736, 384));
        assert_eq!(grid_for(704.0, 352.0), (704, 352));
        assert_eq!(grid_for(10.0, 0.0), (COLS_MIN, ROWS_MIN));
        assert_eq!(grid_for(1e6, f64::NAN), (COLS_MAX, ROWS_MIN));
        // the square wave on a grid of 1024 x 512: its levels' rows each a single row, every column of a level
        // between two edges lit (no gap where the samples are fewer than the columns)
        let value = |k: usize| if k % 100 >= 50 { 1.0 } else { 0.0 };
        let ups: Vec<usize> = (0..20).map(|i| 50 + 100 * i).collect();
        let c = persist_of(&value, &ups, (0, 2000), 2, None, 0.0, (1024, 512)).unwrap();
        assert_eq!(c.hits.len(), 1024 * 512);
        let top = &c.hits[..1024];
        let first = top.iter().position(|&n| n > 0).unwrap();
        assert!(
            top[first..first + 200].iter().all(|&n| n == 18),
            "{:?}",
            &top[first..first + 200]
        );
        assert!(c.hits[1024..2 * 1024].iter().all(|&n| n == 0 || n == 18));
    }
}
