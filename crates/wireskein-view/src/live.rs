//! A capture's recording as it grows (bench/notes/2026-11-25-gui-study.ja.md §18.6, §18.8): the waveform drawn while
//! the device still sends, from what the capture's watcher hands over ([`wireskein_capture::Live`]: per part and
//! line, the changes, or bins of them when many).
//!
//! The session opens it as the recording ([`crate::document::Source::Live`]) when a capture starts, extends it as
//! the frontend pumps what came ([`crate::Session::pump_live`]), and replaces it by the capture's recording once the
//! capture is done. Each line is a source of changes ([`LiveSrc`]: those told one by one, kept up to a bound) and a
//! summary built as it comes (level 0 of [`Lod`] extended bucket by bucket, as a summary job extends it; coarser
//! when the capture outgrows it). Where only bins were told, a stretch lost on the way, or past the changes kept,
//! the source says it cannot give the changes and a view draws the summary.
//!
//! Times: a take's parts at their own tick0 (a loss shows as a stretch with nothing told), a repeat's next take
//! after the last one's end (the capture's recording puts them where the device says).

use crate::digital::{Col, EdgeSource, Lod};
use crate::document::{DLine, Document, PartInfo, Source};
use crate::markers::MarkerSet;
use crate::{Tick, Viewport};
use std::sync::{Arc, RwLock};
use wireskein_capture::live::{Changes, Live, LiveLine};

/// Changes kept one by one per line, at most (past it, the summary alone).
pub const KEPT_MAX: usize = 1 << 20;
/// Level-0 buckets per line, at most (past it, buckets twice as wide).
pub const BUCKETS_MAX: Tick = 1 << 20;

#[derive(Default)]
struct Kept {
    initial: u8,
    n_ticks: Tick,
    edges: Vec<Tick>,
    /// stretches whose changes are not all kept (bins, losses, past `KEPT_MAX`), in order, joined when they touch
    coarse: Vec<(Tick, Tick)>,
}

impl Kept {
    fn mark(&mut self, a: Tick, b: Tick) {
        if b <= a {
            return;
        }
        match self.coarse.last_mut() {
            Some(l) if l.1 >= a => l.1 = l.1.max(b),
            _ => self.coarse.push((a, b)),
        }
    }
    fn whole(&self, t0: Tick, t1: Tick) -> bool {
        let k = self.coarse.partition_point(|c| c.1 <= t0);
        self.coarse.get(k).is_none_or(|c| c.0 >= t1)
    }
}

/// A growing line's changes (those told one by one).
pub struct LiveSrc {
    kept: RwLock<Kept>,
}

impl LiveSrc {
    fn read(&self) -> std::sync::RwLockReadGuard<'_, Kept> {
        self.kept.read().unwrap_or_else(|e| e.into_inner())
    }
    fn write(&self) -> std::sync::RwLockWriteGuard<'_, Kept> {
        self.kept.write().unwrap_or_else(|e| e.into_inner())
    }
    /// The changes kept so far.
    pub fn edges(&self) -> Vec<Tick> {
        self.read().edges.clone()
    }
    /// Whether every change in [t0, t1) is kept.
    pub fn whole(&self, t0: Tick, t1: Tick) -> bool {
        self.read().whole(t0, t1)
    }
}

impl EdgeSource for LiveSrc {
    fn n_ticks(&self) -> Tick {
        self.read().n_ticks
    }
    fn initial(&self) -> u8 {
        self.read().initial
    }
    fn edges_in(&self, t0: Tick, t1: Tick, cap: usize, out: &mut Vec<Tick>) -> bool {
        let k = self.read();
        if !k.whole(t0, t1) {
            return false;
        }
        let (a, b) = (
            k.edges.partition_point(|&e| e < t0),
            k.edges.partition_point(|&e| e < t1),
        );
        let take = (b - a).min(cap);
        out.extend_from_slice(&k.edges[a..a + take]);
        take == b - a
    }
    fn columns_direct(&self, _vp: &Viewport, _out: &mut Vec<Col>) -> bool {
        false
    }
    fn approx_edges(&self) -> u64 {
        self.read().edges.len() as u64
    }
    fn mem_bytes(&self) -> usize {
        self.read().edges.capacity() * 8
    }
}

struct LineBuild {
    src: Arc<LiveSrc>,
    lod: Arc<RwLock<Lod>>,
    shift: u32,
    started: bool,
    /// the bucket being filled, its changes and the level at its start; the level now
    cur: Tick,
    cnt: u32,
    start: u8,
    lvl: u8,
    /// where what was told of it ends
    end: Tick,
    pending: Vec<(u32, u8)>,
    full: bool,
}

impl LineBuild {
    fn close_before(&mut self, t: Tick) {
        let b = t.max(0) >> self.shift;
        while self.cur < b {
            self.pending.push((self.cnt, self.start | (self.lvl << 1)));
            self.cur += 1;
            self.cnt = 0;
            self.start = self.lvl;
        }
    }

    fn change(&mut self, t: Tick) {
        self.close_before(t);
        self.cnt = self.cnt.saturating_add(1);
        self.lvl ^= 1;
    }

    /// The summary's buckets twice as wide, `d` times (what was built joined).
    fn coarser(&mut self, d: u32) {
        if d == 0 {
            return;
        }
        let mut lod = self.lod.write().unwrap_or_else(|e| e.into_inner());
        let l0 = &lod.levels[0];
        let mut out: Vec<(u32, u8)> = vec![];
        let mut idx: Vec<Tick> = vec![];
        let all = l0
            .count
            .iter()
            .zip(&l0.ends)
            .chain(self.pending.iter().map(|(c, e)| (c, e)));
        for (i, (&c, &e)) in all.enumerate() {
            let j = (i as Tick) >> d;
            if idx.last() == Some(&j) {
                let o = out.last_mut().expect("a bucket");
                o.0 = o.0.saturating_add(c);
                o.1 = (o.1 & 1) | (e & 2);
            } else {
                idx.push(j);
                out.push((c, e));
            }
        }
        self.pending.clear();
        let cur = self.cur >> d;
        // the bucket being filled takes what was closed of it
        if idx.last() == Some(&cur) {
            let (c, e) = out.pop().expect("a bucket");
            self.cnt = self.cnt.saturating_add(c);
            self.start = e & 1;
        }
        self.shift += d;
        self.cur = cur;
        let (n, initial) = (lod.n_ticks, lod.initial);
        *lod = Lod::new(n, initial, self.shift);
        lod.append(&out, false);
    }

    fn span(&mut self, t0: Tick, t1: Tick, at: Tick, l: &LiveLine) {
        if !self.started {
            self.started = true;
            self.start = l.before & 1;
            self.lvl = l.before & 1;
            self.src.write().initial = l.before & 1;
            self.lod.write().unwrap_or_else(|e| e.into_inner()).initial = l.before & 1;
        }
        let src = self.src.clone();
        let mut k = src.write();
        // a stretch with nothing told (a loss, a take's gap): its changes unknown
        if t0 > self.end {
            k.mark(self.end, t0);
        }
        if (l.before & 1) != self.lvl {
            // the level taken up again differs: a change in the stretch not told (just before t0), or at t0 itself
            // when nothing is missing (a take after the last one)
            if t0 > self.end {
                self.change(t0 - 1);
            } else {
                self.change(t0);
                k.mark(t0, t0 + 1);
            }
        }
        match &l.changes {
            Changes::Edges(e) => {
                for &p in e {
                    let t = at + p as Tick;
                    self.change(t);
                    if k.edges.len() < KEPT_MAX && !self.full {
                        k.edges.push(t);
                    } else if !self.full {
                        self.full = true;
                        k.mark(t, Tick::MAX);
                    }
                }
            }
            Changes::Bins {
                shift,
                first,
                count,
                ends,
            } => {
                drop(k);
                if *shift > self.shift {
                    self.coarser(*shift - self.shift);
                }
                for (i, (&c, &e)) in count.iter().zip(ends).enumerate() {
                    let tb = (at + ((first + i as u64) << shift) as Tick).max(t0);
                    self.close_before(tb);
                    if (e & 1) != self.lvl {
                        self.cnt = self.cnt.saturating_add(1);
                    }
                    self.cnt = self.cnt.saturating_add(c);
                    self.lvl = (e >> 1) & 1;
                }
                k = src.write();
                k.mark(t0, t1);
            }
            Changes::Unknown => k.mark(t0, t1),
        }
        self.end = self.end.max(t1);
    }

    /// The summary and the source brought to `n` ticks.
    fn to(&mut self, n: Tick) {
        self.close_before(n);
        let over = self.cur.max(0);
        if over > BUCKETS_MAX {
            let mut d = 0;
            while (over >> d) > BUCKETS_MAX {
                d += 1;
            }
            self.coarser(d);
        }
        self.src.write().n_ticks = n;
        let mut lod = self.lod.write().unwrap_or_else(|e| e.into_inner());
        lod.n_ticks = n;
        let p = std::mem::take(&mut self.pending);
        lod.append(&p, false);
    }
}

/// A capture's recording as it grows: what the watcher handed over put into its lines.
pub struct LiveBuild {
    /// the recording it fills (`Document::generation`)
    pub generation: u64,
    lines: Vec<LineBuild>,
    run: Option<u64>,
    base: Tick,
    /// ticks told so far
    pub n_ticks: Tick,
    /// about how many there will be: the recording's length until more come (the view's width)
    pub expected: Tick,
    /// `Live`s that did not reach it (the watcher's queue, or the session's, was full)
    pub missed: u64,
    /// `Live`s put in
    pub taken: u64,
}

impl LiveBuild {
    /// A growing recording of `names` at `tick_hz` (exact), titled `title`, from capture `source`; `expected`: about
    /// how many ticks it will have (its summary's first bucket width), and the recording to open.
    pub fn new(
        names: &[String],
        tick_hz: (i64, i64),
        expected: Tick,
        title: &str,
        source: &str,
    ) -> (LiveBuild, Document) {
        let mut shift = 0;
        while (expected.max(1) >> shift) > (1 << 16) {
            shift += 1;
        }
        let mut lines = vec![];
        let mut dlines = vec![];
        for n in names {
            let src = Arc::new(LiveSrc {
                kept: RwLock::new(Kept::default()),
            });
            let d = DLine::new(n, src.clone());
            *d.lod.write().unwrap_or_else(|e| e.into_inner()) = Lod::new(0, 0, shift);
            lines.push(LineBuild {
                src,
                lod: d.lod.clone(),
                shift,
                started: false,
                cur: 0,
                cnt: 0,
                start: 0,
                lvl: 0,
                end: 0,
                pending: vec![],
                full: false,
            });
            dlines.push(d);
        }
        let hz = tick_hz.0 as f64 / tick_hz.1.max(1) as f64;
        let doc = Document {
            title: title.into(),
            source: Source::Live { source: source.into() },
            kind: None,
            tick_hz_exact: tick_hz,
            tick_hz: hz,
            layout: "timeline".into(),
            complete: true,
            losses: vec![],
            parts: vec![PartInfo {
                number: 0,
                run: None,
                ticks: expected.max(1),
                tick0: Some(0),
                start_ns: None,
                start_unix_ns: None,
                trigger_tick: None,
            }],
            part: 0,
            n_ticks: expected.max(1),
            lines: dlines,
            io_lines: Arc::new(vec![]),
            analog: vec![],
            meta: Default::default(),
            markers: MarkerSet::default(),
            notes: vec![],
            analysis: None,
            total_edges: 0,
            generation: crate::document::next_generation(),
            beside: vec![],
            cut_at: 0,
            remade: 0,
            view_layout: None,
            view_hints: None,
            view_conditions: None,
            view_measures: None,
            view_mask: None,
            view_analysis: None,
            callouts: Default::default(),
            lost_doc: vec![],
            capture_id: None,
            origin: None,
            notes_dirty: false,
            settings_dirty: false,
            carried: vec![],
            verdicts: vec![],
            derived: vec![],
            math: vec![],
            analysis_range: None,
            shown: None,
            active: None,
            disk: None,
            given: (false, false, false),
            alignment: None,
        };
        let b = LiveBuild {
            generation: doc.generation,
            lines,
            run: None,
            base: 0,
            n_ticks: 0,
            expected: expected.max(1),
            missed: 0,
            taken: 0,
        };
        (b, doc)
    }

    /// What a `Live` told put in (true: something new).
    pub fn put(&mut self, l: &Live) -> bool {
        self.missed += l.missed;
        self.taken += 1;
        if self.run != Some(l.run) {
            if self.run.is_some() {
                self.base = self.n_ticks;
            }
            self.run = Some(l.run);
        }
        let mut grew = false;
        for s in &l.spans {
            let at = self.base + s.tick0;
            let t0 = at + s.first as Tick;
            let t1 = t0 + s.samples as Tick;
            for (b, line) in self.lines.iter_mut().zip(&s.lines) {
                b.span(t0, t1, at, line);
            }
            if t1 > self.n_ticks {
                self.n_ticks = t1;
                grew = true;
            }
        }
        grew || !l.spans.is_empty()
    }

    /// The recording brought to what was put in (its lines, summaries and length: what is expected until more
    /// came, the lines' own as far as told).
    pub fn update(&mut self, doc: &mut Document) {
        let n = self.n_ticks;
        let mut total = 0;
        for b in &mut self.lines {
            b.to(n);
            total += b.src.approx_edges();
        }
        let n = n.max(self.expected);
        doc.n_ticks = n;
        doc.total_edges = total;
        if let Some(p) = doc.parts.first_mut() {
            p.ticks = n;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wireskein_capture::live::LiveSpan;

    fn line(before: u8, changes: Changes) -> LiveLine {
        LiveLine {
            name: "A".into(),
            before,
            changes,
        }
    }

    #[test]
    fn changes_one_by_one_then_bins_then_a_gap() {
        let (mut b, mut d) = LiveBuild::new(&["A".into()], (1000, 1), 1 << 20, "t", "demo:");
        let span = |first: u64, samples: u64, l: LiveLine| LiveSpan {
            part: 0,
            tick0: 0,
            first,
            samples,
            lines: vec![l],
        };
        b.put(&Live {
            run: 0,
            spans: vec![span(0, 1000, line(1, Changes::Edges(vec![10, 20, 999])))],
            ..Default::default()
        });
        b.update(&mut d);
        assert_eq!(d.n_ticks, 1 << 20, "as long as expected until more come");
        assert_eq!(d.lines[0].src.n_ticks(), 1000);
        let src = d.lines[0].src.clone();
        assert_eq!(src.initial(), 1);
        let mut out = vec![];
        assert!(src.edges_in(0, 1000, 100, &mut out));
        assert_eq!(out, [10, 20, 999]);
        // bins: the changes there are not given one by one, the summary has them
        b.put(&Live {
            run: 0,
            spans: vec![span(
                1000,
                1024,
                line(
                    0,
                    Changes::Bins {
                        shift: 9,
                        first: 1,
                        count: vec![5, 7, 0],
                        ends: vec![2, 3, 3],
                    },
                ),
            )],
            ..Default::default()
        });
        // a loss: part 1 starts later
        b.put(&Live {
            run: 0,
            spans: vec![LiveSpan {
                part: 1,
                tick0: 3000,
                first: 0,
                samples: 100,
                lines: vec![line(1, Changes::Edges(vec![50]))],
            }],
            ..Default::default()
        });
        b.update(&mut d);
        assert_eq!(b.n_ticks, 3100);
        let mut out = vec![];
        assert!(!src.edges_in(900, 1100, 100, &mut out), "bins: not one by one");
        assert!(!src.edges_in(2100, 2200, 100, &mut out), "nothing told there");
        out.clear();
        assert!(src.edges_in(3000, 3100, 100, &mut out));
        assert_eq!(out, [3050]);
        let lod = d.lines[0].lod();
        let l0 = &lod.levels[0];
        let total: u32 = l0.count.iter().sum();
        assert!(total >= 16, "{total}");
        assert_eq!(lod.initial, 1);
    }
}
