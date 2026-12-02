//! The tools' findings as bands along a wave view's time axis, as the test run's sections are drawn: the failures
//! of the measurements' limits, the pattern search's hits and the delays that are outliers or outside their limit.
//! Each kind on a row of its own under the ruler, shown or not (`Command::SetBands`); a band clicked shows what it
//! stands for (`BandShape::command`). Items closer than a pixel are drawn as one band (its `count` of them).

use crate::command::Command;
use crate::{Session, Tick, Viewport};
use serde::{Deserialize, Serialize};

/// The items a view's bands go through at most (more in view: the rest left out until zoomed in).
pub const MAX_ITEMS: usize = 200_000;

/// What a band stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BandKind {
    /// a failure of a measurement's limit (`limits`)
    Limits,
    /// a hit of the pattern search (`pattern`)
    Pattern,
    /// a delay that is an outlier or outside its limit (`delay`)
    Delays,
}

impl BandKind {
    pub const ALL: [BandKind; 3] = [BandKind::Limits, BandKind::Pattern, BandKind::Delays];
    /// Its row under the ruler (from the top).
    pub fn row(self) -> usize {
        match self {
            BandKind::Limits => 0,
            BandKind::Pattern => 1,
            BandKind::Delays => 2,
        }
    }
    pub fn text_key(self) -> &'static str {
        match self {
            BandKind::Limits => "bands.limits",
            BandKind::Pattern => "bands.pattern",
            BandKind::Delays => "bands.delays",
        }
    }
}

/// Which kinds are drawn (all by default).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BandsShown {
    pub limits: bool,
    pub pattern: bool,
    pub delays: bool,
}

impl Default for BandsShown {
    fn default() -> Self {
        BandsShown {
            limits: true,
            pattern: true,
            delays: true,
        }
    }
}

impl BandsShown {
    pub fn get(&self, k: BandKind) -> bool {
        match k {
            BandKind::Limits => self.limits,
            BandKind::Pattern => self.pattern,
            BandKind::Delays => self.delays,
        }
    }
    pub fn set(&mut self, k: BandKind, on: bool) {
        match k {
            BandKind::Limits => self.limits = on,
            BandKind::Pattern => self.pattern = on,
            BandKind::Delays => self.delays = on,
        }
    }
}

/// A band in a view's pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BandShape {
    pub kind: BandKind,
    pub x0: f32,
    pub x1: f32,
    /// the first item it stands for (an index of the failures, the hits, the delay rows)
    pub index: usize,
    /// the items it stands for (closer than a pixel)
    pub count: usize,
    /// the one gone to last is among them
    pub current: bool,
    /// a delay outside its limit (else an outlier); a failure of a whole range's value
    pub strong: bool,
}

impl BandShape {
    /// The command that shows what it stands for (its first item).
    pub fn command(&self) -> Command {
        match self.kind {
            BandKind::Limits => Command::Measure(crate::stats::MeasureCmd::ShowFail(self.index)),
            BandKind::Pattern => Command::Pattern(crate::pattern::PatternCmd::Show(self.index)),
            BandKind::Delays => Command::Delays(crate::delay::DelayCmd::Show(self.index)),
        }
    }
}

/// Items (index, t0, t1, strong) in time order merged into bands where they touch at the view's pixels.
fn layout(
    kind: BandKind,
    vp: &Viewport,
    cur: Option<usize>,
    items: impl Iterator<Item = (usize, Tick, Tick, bool)>,
    out: &mut Vec<BandShape>,
) {
    let first = out.len();
    for (i, t0, t1, strong) in items.take(MAX_ITEMS) {
        let x0 = vp.x_of(t0 as f64).max(-1.0);
        let x1 = vp.x_of(t1 as f64).min(vp.width + 1.0).max(x0 + 2.0);
        if x0 > vp.width || x1 < 0.0 {
            continue;
        }
        if out.len() > first
            && let Some(last) = out.last_mut()
            && x0 <= last.x1 + 1.0
        {
            last.x1 = last.x1.max(x1);
            last.count += 1;
            last.current |= cur == Some(i);
            last.strong |= strong;
            continue;
        }
        out.push(BandShape {
            kind,
            x0,
            x1,
            index: i,
            count: 1,
            current: cur == Some(i),
            strong,
        });
    }
}

/// The index of the first item whose end may reach `t` (items sorted by their start; those ending before t may be
/// left out): back from the first starting at or after t over those still running.
fn start_at<T>(items: &[T], t: Tick, start: impl Fn(&T) -> Tick, end: impl Fn(&T) -> Tick) -> usize {
    let mut k = items.partition_point(|x| start(x) < t);
    let mut back = 0;
    while k > 0 && back < 4096 && end(&items[k - 1]) >= t {
        k -= 1;
        back += 1;
    }
    k
}

impl Session {
    /// Whether any band is to be drawn on the recording open (a frontend keeps the bands' rows while so, so the
    /// lanes do not jump as the view moves).
    pub fn has_bands(&self) -> bool {
        let b = self.bands;
        (b.limits && self.measures.table.as_ref().is_some_and(|t| !t.fails.is_empty()))
            || (b.pattern && self.pattern.found.as_ref().is_some_and(|f| !f.hits.is_empty()))
            || (b.delays
                && self.delays.table.as_ref().is_some_and(|t| {
                    t.fails > 0 || t.rows.iter().take(MAX_ITEMS).any(|r| t.stat.outlier(r.delay() as f64))
                }))
    }

    /// The bands of the tools' findings in a view.
    pub fn bands_in(&self, vp: &Viewport) -> Vec<BandShape> {
        let mut out = vec![];
        let (ta, tb) = (vp.t0.floor() as Tick, vp.t1().ceil() as Tick);
        let shown = self.bands;
        if shown.limits
            && let Some(t) = &self.measures.table
        {
            let whole = t.range;
            let k = start_at(&t.fails, ta, |f| f.at, |f| f.t1);
            layout(
                BandKind::Limits,
                vp,
                self.measures.cur_fail,
                t.fails[k..]
                    .iter()
                    .enumerate()
                    .take_while(|(_, f)| f.at <= tb)
                    .map(|(j, f)| {
                        // a value of the whole range: at its tick
                        let range = f.t0 <= whole.0 && f.t1 >= whole.1;
                        if range {
                            (k + j, f.at, f.at, true)
                        } else {
                            (k + j, f.t0, f.t1, false)
                        }
                    }),
                &mut out,
            );
        }
        if shown.pattern
            && let Some(f) = &self.pattern.found
        {
            let k = start_at(&f.hits, ta, |h| h.t0, |h| h.t1);
            layout(
                BandKind::Pattern,
                vp,
                self.pattern.cur,
                f.hits[k..]
                    .iter()
                    .enumerate()
                    .take_while(|(_, h)| h.t0 <= tb)
                    .map(|(j, h)| (k + j, h.t0, h.t1.max(f.ends.get(k + j).copied().unwrap_or(h.t1)), false)),
                &mut out,
            );
        }
        if shown.delays
            && let Some(t) = &self.delays.table
        {
            let hz = self.doc.as_ref().map(|d| d.tick_hz).unwrap_or(1.0);
            let k = start_at(&t.rows, ta, |r| r.from, |r| r.to);
            layout(
                BandKind::Delays,
                vp,
                self.delays.shown,
                t.rows[k..]
                    .iter()
                    .enumerate()
                    .take_while(|(_, r)| r.from <= tb)
                    .filter_map(|(j, r)| {
                        let fail = t.fails_limit(r.delay(), hz);
                        (fail || t.stat.outlier(r.delay() as f64)).then_some((k + j, r.from, r.to, fail))
                    }),
                &mut out,
            );
        }
        out
    }
}
