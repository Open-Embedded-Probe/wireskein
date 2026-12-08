//! Measuring the lines: the pulse under the pointer (width, period, frequency, duty), what lies between a pair of
//! cursors (Δt, and per line its edges and the time it was high), the next or previous edge (any, rising,
//! falling), the next glitch (a pulse shorter than a width), the edge nearest a tick (to snap a marker to), and a
//! bus's value over a view.
//!
//! All read a line's changes in windows that grow from the tick asked, so the cost follows what is near, not the
//! recording's size.

use crate::document::{DLine, Document};
use crate::{Tick, Viewport};
use serde::{Deserialize, Serialize};

/// The most changes read in one window.
const WINDOW_CAP: usize = 1 << 20;

/// The level just before tick t (after the changes before it).
pub fn level_before(l: &DLine, t: Tick) -> u8 {
    if let Some(v) = l.src.level_before(t) {
        return v;
    }
    l.lod().level_before(l.src.as_ref(), t, &mut Vec::new())
}

/// The pulse under the pointer on a line.
#[derive(Clone, Debug, PartialEq)]
pub struct Pulse {
    pub line: usize,
    pub t: Tick,
    /// the level at t
    pub level: u8,
    /// the change at or before t, and the next two after it
    pub prev: Option<Tick>,
    pub next: Option<Tick>,
    pub next2: Option<Tick>,
    /// a line of the reference recording (`compare`): `line` is its index there, the ticks the main one's
    pub reference: bool,
}

impl Pulse {
    /// The width of the pulse at t, ticks.
    pub fn width(&self) -> Option<Tick> {
        Some(self.next? - self.prev?)
    }
    /// From its start to the start of the next pulse of the same level, ticks.
    pub fn period(&self) -> Option<Tick> {
        Some(self.next2? - self.prev?)
    }
    /// The share of the period the line is high, 0 to 1.
    pub fn duty(&self) -> Option<f64> {
        let (w, p) = (self.width()? as f64, self.period()? as f64);
        if p <= 0.0 {
            return None;
        }
        Some(if self.level == 1 { w / p } else { 1.0 - w / p })
    }
}

/// The pulse on line `line` at tick t.
pub fn pulse(doc: &Document, line: usize, t: Tick) -> Option<Pulse> {
    let l = doc.lines.get(line)?;
    let (level, prev, next, next2) = crate::digital::around(l.src.as_ref(), &l.lod(), t);
    Some(Pulse {
        line,
        t,
        level,
        prev,
        next,
        next2,
        reference: false,
    })
}

/// What a line did between a pair of cursors.
#[derive(Clone, Debug, PartialEq)]
pub struct LineSpan {
    pub line: usize,
    pub edges: u64,
    pub rising: u64,
    pub falling: u64,
    /// ticks it was high
    pub high: Tick,
    /// false: more changes than were read (`edges` from the summary, the rest unknown)
    pub exact: bool,
}

impl LineSpan {
    /// The share of the span it was high, 0 to 1.
    pub fn duty(&self, span: Tick) -> f64 {
        if span <= 0 { 0.0 } else { self.high as f64 / span as f64 }
    }
}

/// What lies between two cursors.
#[derive(Clone, Debug, PartialEq)]
pub struct PairMeasure {
    pub a: Tick,
    pub b: Tick,
    /// b − a (positive: b is later)
    pub dt: Tick,
    pub lines: Vec<LineSpan>,
}

impl PairMeasure {
    /// 1 / |Δt| in Hz.
    pub fn freq(&self, tick_hz: f64) -> f64 {
        tick_hz / (self.dt.unsigned_abs().max(1) as f64)
    }
}

/// Each line between ticks a and b (in either order).
pub fn pair(doc: &Document, a: Tick, b: Tick) -> PairMeasure {
    let (lo, hi) = (a.min(b), a.max(b));
    let mut lines = vec![];
    let mut buf = vec![];
    for (i, l) in doc.lines.iter().enumerate() {
        buf.clear();
        let exact = l.src.edges_in(lo, hi, WINDOW_CAP, &mut buf);
        let mut lvl = level_before(l, lo);
        let (mut rising, mut falling, mut high, mut t) = (0, 0, 0, lo);
        for &e in &buf {
            if lvl == 1 {
                high += e - t;
            }
            lvl ^= 1;
            if lvl == 1 {
                rising += 1
            } else {
                falling += 1
            }
            t = e;
        }
        let edges = if exact {
            if lvl == 1 {
                high += hi - t;
            }
            buf.len() as u64
        } else {
            l.lod().estimate(lo, hi).max(buf.len() as u64)
        };
        lines.push(LineSpan {
            line: i,
            edges,
            rising,
            falling,
            high,
            exact,
        });
    }
    PairMeasure { a, b, dt: b - a, lines }
}

/// Which edges.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EdgeKind {
    #[default]
    Any,
    Rising,
    Falling,
}

/// The first change strictly after tick t (forward) or strictly before it, where `pick(e, prev, level after e)`
/// holds; prev: the change before e (when read).
fn scan(l: &DLine, t: Tick, forward: bool, mut pick: impl FnMut(Tick, Option<Tick>, u8) -> bool) -> Option<Tick> {
    let n = l.src.n_ticks();
    let mut buf = vec![];
    let mut span: Tick = 64;
    if forward {
        let mut a = (t + 1).max(0);
        let mut prev: Option<Tick> = None;
        while a < n {
            let b = a.saturating_add(span).min(n);
            buf.clear();
            let whole = l.src.edges_in(a, b, WINDOW_CAP, &mut buf);
            let mut lvl = level_before(l, a);
            if prev.is_none() {
                let mut back = vec![];
                prev = last_before(l, a, &mut back);
            }
            for &e in &buf {
                lvl ^= 1;
                if pick(e, prev, lvl) {
                    return Some(e);
                }
                prev = Some(e);
            }
            a = if whole {
                b
            } else {
                buf.last().map(|&e| e + 1).unwrap_or(b)
            };
            span = span.saturating_mul(8);
        }
        None
    } else {
        let mut b = t.min(n);
        while b > 0 {
            let a = b.saturating_sub(span).max(0);
            buf.clear();
            if !l.src.edges_in(a, b, WINDOW_CAP, &mut buf) {
                // too many: a narrower window at the end
                span = (span / 8).max(1);
                continue;
            }
            let mut lvl = level_before(l, a);
            let mut levels = Vec::with_capacity(buf.len());
            for _ in &buf {
                lvl ^= 1;
                levels.push(lvl);
            }
            let first_prev = {
                let mut back = vec![];
                last_before(l, a, &mut back)
            };
            for k in (0..buf.len()).rev() {
                let prev = if k > 0 { Some(buf[k - 1]) } else { first_prev };
                if pick(buf[k], prev, levels[k]) {
                    return Some(buf[k]);
                }
            }
            b = a;
            span = span.saturating_mul(8);
        }
        None
    }
}

/// The last change before tick t.
pub(crate) fn last_before(l: &DLine, t: Tick, buf: &mut Vec<Tick>) -> Option<Tick> {
    let mut span: Tick = 64;
    loop {
        let a = t.saturating_sub(span).max(0);
        buf.clear();
        if l.src.edges_in(a, t, WINDOW_CAP, buf) {
            if let Some(&e) = buf.last() {
                return Some(e);
            }
        } else {
            span = (span / 8).max(1);
            continue;
        }
        if a == 0 {
            return None;
        }
        span = span.saturating_mul(8);
    }
}

/// The next (or previous) edge of a kind on a line, from tick t.
pub fn next_edge(doc: &Document, line: usize, t: Tick, forward: bool, kind: EdgeKind) -> Option<Tick> {
    let l = doc.lines.get(line)?;
    scan(l, t, forward, |_, _, lvl| match kind {
        EdgeKind::Any => true,
        EdgeKind::Rising => lvl == 1,
        EdgeKind::Falling => lvl == 0,
    })
}

/// The rising edges read each side of a tick for a digital line's period (`period_near`).
pub const PERIOD_EDGES: usize = 16;

/// A digital line's period near tick t (autoset where no analog line is shown): the median gap between its rising
/// edges, up to `PERIOD_EDGES` at or before t and as many after it, and the rising edge nearest t; None with fewer
/// than three of them.
pub fn period_near(doc: &Document, line: usize, t: Tick) -> Option<(Tick, f64)> {
    let mut edges = vec![];
    let mut x = t + 1;
    while edges.len() < PERIOD_EDGES {
        let Some(e) = next_edge(doc, line, x, false, EdgeKind::Rising) else {
            break;
        };
        edges.push(e);
        x = e;
    }
    edges.reverse();
    let mut x = t;
    for _ in 0..PERIOD_EDGES {
        let Some(e) = next_edge(doc, line, x, true, EdgeKind::Rising) else {
            break;
        };
        edges.push(e);
        x = e;
    }
    if edges.len() < 3 {
        return None;
    }
    let mut gaps: Vec<Tick> = edges.windows(2).map(|w| w[1] - w[0]).collect();
    gaps.sort_unstable();
    let p = gaps[gaps.len() / 2] as f64;
    let near = *edges.iter().min_by_key(|&&e| (e - t).abs())?;
    Some((near, p))
}

/// The next (or previous) glitch on a line from tick t: a pulse shorter than `max_ticks`; its start and end.
pub fn next_glitch(doc: &Document, line: usize, t: Tick, forward: bool, max_ticks: Tick) -> Option<(Tick, Tick)> {
    let l = doc.lines.get(line)?;
    let mut found = None;
    scan(l, t, forward, |e, prev, _| match prev {
        Some(p) if e - p < max_ticks && (!forward || p > t) => {
            found = Some((p, e));
            true
        }
        _ => false,
    })?;
    found
}

/// The edge nearest tick t on a line (or on any line), within `within` ticks.
pub fn nearest_edge(doc: &Document, line: Option<usize>, t: Tick, within: Tick) -> Option<Tick> {
    let lines: Vec<usize> = match line {
        Some(i) => vec![i],
        None => (0..doc.lines.len()).collect(),
    };
    let mut best: Option<Tick> = None;
    let mut buf = vec![];
    for i in lines {
        let Some(l) = doc.lines.get(i) else { continue };
        buf.clear();
        l.src
            .edges_in((t - within).max(0), t + within + 1, WINDOW_CAP, &mut buf);
        for &e in &buf {
            if best.is_none_or(|b| (e - t).abs() < (b - t).abs()) {
                best = Some(e);
            }
        }
    }
    best
}

/// A stretch of a bus's value in a view.
#[derive(Clone, Debug, PartialEq)]
pub struct BusSeg {
    pub x0: f32,
    pub x1: f32,
    /// None: too many changes to tell apart (a busy block)
    pub value: Option<u64>,
}

/// A bus's values over a view: its lines (MSB first, indices of the document's lines) read together.
pub fn bus_view(doc: &Document, lines: &[usize], vp: &Viewport) -> Vec<BusSeg> {
    let mut out = vec![];
    let ta = vp.t0.floor().max(0.0) as Tick;
    let tb = (vp.t1().ceil() as Tick).min(doc.n_ticks);
    if tb <= ta || lines.is_empty() || lines.iter().any(|&i| i >= doc.lines.len()) {
        return out;
    }
    let cap = (vp.width.max(1.0) as usize) * 2;
    let mut all: Vec<(Tick, usize)> = vec![];
    let mut buf = vec![];
    let mut exact = true;
    for (k, &i) in lines.iter().enumerate() {
        buf.clear();
        exact &= doc.lines[i].src.edges_in(ta, tb, cap, &mut buf);
        all.extend(buf.iter().map(|&e| (e, k)));
        if all.len() > cap {
            exact = false;
        }
    }
    let nb = lines.len();
    let mut value: u64 = lines.iter().enumerate().fold(0, |v, (k, &i)| {
        v | ((level_before(&doc.lines[i], ta) as u64) << (nb - 1 - k))
    });
    if exact {
        all.sort_unstable();
        let mut x = vp.x_of(ta as f64).max(0.0);
        let mut j = 0;
        while j < all.len() {
            let t = all[j].0;
            let xe = vp.x_of(t as f64);
            if xe > x {
                out.push(BusSeg {
                    x0: x,
                    x1: xe,
                    value: Some(value),
                });
                x = xe;
            }
            while j < all.len() && all[j].0 == t {
                value ^= 1 << (nb - 1 - all[j].1);
                j += 1;
            }
        }
        out.push(BusSeg {
            x0: x,
            x1: vp.x_of(tb as f64).min(vp.width),
            value: Some(value),
        });
        return out;
    }
    // dense: per pixel column, the changes of every line together
    let mut lv = crate::digital::LineView::default();
    let w = vp.width.max(1.0).ceil() as usize;
    let mut counts = vec![0u32; w];
    let mut ends = vec![0u64; w];
    for (k, &i) in lines.iter().enumerate() {
        let l = &doc.lines[i];
        crate::digital::read_view(l.src.as_ref(), &l.lod(), vp, 0, &mut lv);
        for (x, c) in lv.cols.iter().enumerate().take(w) {
            counts[x] = counts[x].saturating_add(c.count);
            ends[x] |= (c.end as u64) << (nb - 1 - k);
        }
    }
    for x in 0..w {
        let v = if counts[x] >= 2 { None } else { Some(ends[x]) };
        match out.last_mut() {
            Some(s) if s.value == v && s.x1 == x as f32 => s.x1 = x as f32 + 1.0,
            _ => out.push(BusSeg {
                x0: x as f32,
                x1: x as f32 + 1.0,
                value: v,
            }),
        }
    }
    out
}
