//! The delay between two lines: each edge of line A (rising, falling or either) to the next edge of line B (the
//! same, or another kind), as rows, their statistics and a histogram, as every period has them (`stats`). Setup and
//! hold are this with a limit: a data line's change to the clock's next rising edge (setup), the clock's rising
//! edge to the data's next change (hold); each delay outside the limit is a failure one can step through.
//!
//! Every edge of A in the range waits for B's next edge after it (at the same tick too, when B is another line):
//! several edges of A before one of B all end at it. An edge of A with no edge of B after it before the range ends
//! is counted as unmatched. Read as every period is: two passes over the changes (the rows and statistics, then the
//! histogram whose range the first found), at once when small, else as a job (`JobKind::Delays`).

use crate::document::{DLine, Document};
use crate::job::{Job, JobControl, JobId, JobKind, JobOutput, Work};
use crate::limits::Limit;
use crate::stats::{
    Acc, DEFAULT_BINS, HistBar, Histogram, INLINE_EDGES, MAX_ROWS, STEP_EDGES, Scope, Stat, scope_range,
};
use crate::time::fmt_time;
use crate::{Session, Tick};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

/// Which edges of a line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EdgeSel {
    #[default]
    Rising,
    Falling,
    Any,
}

impl EdgeSel {
    pub const ALL: [EdgeSel; 3] = [EdgeSel::Rising, EdgeSel::Falling, EdgeSel::Any];
    /// Whether a change to level `to` is one of these.
    pub fn takes(self, to: u8) -> bool {
        match self {
            EdgeSel::Rising => to == 1,
            EdgeSel::Falling => to == 0,
            EdgeSel::Any => true,
        }
    }
    pub fn text_key(self) -> &'static str {
        match self {
            EdgeSel::Rising => "delay.rising",
            EdgeSel::Falling => "delay.falling",
            EdgeSel::Any => "delay.any",
        }
    }
    pub fn arrow(self) -> &'static str {
        match self {
            EdgeSel::Rising => "↑",
            EdgeSel::Falling => "↓",
            EdgeSel::Any => "↕",
        }
    }
}

/// A delay: an edge of A and the edge of B it waits for; ticks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DelayRow {
    pub from: Tick,
    pub to: Tick,
}

impl DelayRow {
    pub fn delay(&self) -> Tick {
        self.to - self.from
    }
}

/// The delays of A to B over a range.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct DelayTable {
    pub from: String,
    pub from_edge: EdgeSel,
    pub to: String,
    pub to_edge: EdgeSel,
    pub range: (Tick, Tick),
    /// of every delay, ticks
    pub stat: Stat,
    pub rows: Vec<DelayRow>,
    /// more delays than `rows` holds (the statistics and histogram count them all)
    pub truncated: bool,
    pub hist: Histogram,
    /// edges of A with no edge of B after them in the range
    pub unmatched: u64,
    /// the limit (seconds) and the delays outside it
    pub limit: Option<Limit>,
    pub fails: u64,
}

impl DelayTable {
    /// Whether a delay (ticks) is outside the limit, at `tick_hz`.
    pub fn fails_limit(&self, d: Tick, tick_hz: f64) -> bool {
        self.limit.is_some_and(|l| !l.holds(d as f64 / tick_hz))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct DelayKey {
    generation: u64,
    range: (Tick, Tick),
    from: usize,
    from_edge: EdgeSel,
    to: usize,
    to_edge: EdgeSel,
    bins: usize,
    /// in ticks
    limit: Option<Limit>,
}

/// The delay table's settings and what it found (`Session::delays`).
#[derive(Clone, Debug)]
pub struct Delays {
    /// line A and line B by name (None: not chosen; nothing worked out until both are)
    pub from: Option<String>,
    pub from_edge: EdgeSel,
    pub to: Option<String>,
    pub to_edge: EdgeSel,
    pub scope: Scope,
    pub bins: usize,
    /// the limit of a delay, seconds (setup / hold)
    pub limit: Option<Limit>,
    pub table: Option<DelayTable>,
    /// the row shown last
    pub shown: Option<usize>,
    pub(crate) key: Option<DelayKey>,
    pub job: Option<JobId>,
}

impl Default for Delays {
    fn default() -> Self {
        Delays {
            from: None,
            from_edge: EdgeSel::Rising,
            to: None,
            to_edge: EdgeSel::Rising,
            scope: Scope::Whole,
            bins: DEFAULT_BINS,
            limit: None,
            table: None,
            shown: None,
            key: None,
            job: None,
        }
    }
}

/// A change of the delay table (`Command::Delays`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum DelayCmd {
    /// line A and which of its edges (None: none)
    From {
        line: Option<String>,
        edge: EdgeSel,
    },
    /// line B and which of its edges (None: none)
    To {
        line: Option<String>,
        edge: EdgeSel,
    },
    Scope(Scope),
    Bins(usize),
    /// the limit of a delay, seconds (None: none)
    Limit(Option<Limit>),
    /// the same typed ("10ns", "1.5 us"; empty: no minimum / maximum)
    LimitText {
        min: String,
        max: String,
    },
    /// a row shown: the view about it, the cursors on its two edges
    Show(usize),
    /// the next / previous row past 3 σ, or outside the limit, from the one shown
    NextOutlier,
    PrevOutlier,
    NextFail,
    PrevFail,
}

/// One pass over the changes of A and B in [a, b).
struct DelayScan {
    a_line: DLine,
    b_line: DLine,
    same: bool,
    from_edge: EdgeSel,
    to_edge: EdgeSel,
    b: Tick,
    pos: Tick,
    span: Tick,
    level_a: u8,
    level_b: u8,
    pending: VecDeque<Tick>,
    acc: Acc,
    rows: Option<Vec<DelayRow>>,
    truncated: bool,
    hist: Option<Histogram>,
    unmatched: u64,
    limit: Option<Limit>,
    fails: u64,
    buf: Vec<Tick>,
    merged: Vec<(Tick, u8)>,
    a: Tick,
    done: bool,
}

/// A line's copy for a scan (its changes shared).
fn dl(l: &DLine) -> DLine {
    DLine {
        name: l.name.clone(),
        src: l.src.clone(),
        lod: l.lod.clone(),
    }
}

impl DelayScan {
    fn new(a_line: DLine, b_line: DLine, k: &DelayKey, rows: bool, hist: Option<Histogram>) -> DelayScan {
        let (a, b) = k.range;
        DelayScan {
            level_a: crate::measure::level_before(&a_line, a),
            level_b: crate::measure::level_before(&b_line, a),
            a_line,
            b_line,
            same: k.from == k.to,
            from_edge: k.from_edge,
            to_edge: k.to_edge,
            b,
            pos: a,
            span: ((b - a) / 64).max(1),
            pending: VecDeque::new(),
            acc: Acc::default(),
            rows: rows.then(Vec::new),
            truncated: false,
            hist,
            unmatched: 0,
            limit: k.limit.filter(|_| rows),
            fails: 0,
            buf: vec![],
            merged: vec![],
            a,
            done: b <= a,
        }
    }

    fn delay(&mut self, from: Tick, to: Tick) {
        let d = to - from;
        match &mut self.hist {
            Some(h) => h.push(d as f64),
            None => {
                self.acc.push(d as f64);
                if self.limit.is_some_and(|l| !l.holds(d as f64)) {
                    self.fails += 1;
                }
                if let Some(rows) = &mut self.rows {
                    if rows.len() < MAX_ROWS {
                        rows.push(DelayRow { from, to });
                    } else {
                        self.truncated = true;
                    }
                }
            }
        }
    }

    /// The changes at tick t: of A (bit 1) and of B (bit 2).
    fn at(&mut self, t: Tick, which: u8) {
        if which & 1 != 0 {
            self.level_a ^= 1;
            if self.from_edge.takes(self.level_a) {
                if self.pending.len() < MAX_ROWS {
                    self.pending.push_back(t);
                } else {
                    self.unmatched += 1;
                }
            }
        }
        if which & 2 != 0 {
            if !self.same {
                self.level_b ^= 1;
            }
            let lb = if self.same { self.level_a } else { self.level_b };
            if self.to_edge.takes(lb) {
                // the edges of A before this one (at it too when B is another line)
                while let Some(&f) = self.pending.front() {
                    if f < t || (f == t && !self.same) {
                        self.pending.pop_front();
                        self.delay(f, t);
                    } else {
                        break;
                    }
                }
            }
        }
    }

    /// Reads up to about `budget` changes; false once done.
    fn advance(&mut self, budget: usize) -> bool {
        let mut read = 0;
        while !self.done && read < budget {
            let end = self.pos.saturating_add(self.span).min(self.b);
            self.merged.clear();
            self.buf.clear();
            let whole_a = self.a_line.src.edges_in(self.pos, end, budget, &mut self.buf);
            if !whole_a && self.span > 1 {
                self.span = (self.span / 4).max(1);
                continue;
            }
            self.merged.extend(self.buf.iter().map(|&e| (e, 1u8)));
            if !self.same {
                self.buf.clear();
                let whole_b = self.b_line.src.edges_in(self.pos, end, budget, &mut self.buf);
                if !whole_b && self.span > 1 {
                    self.span = (self.span / 4).max(1);
                    continue;
                }
                self.merged.extend(self.buf.iter().map(|&e| (e, 2u8)));
            } else {
                for m in &mut self.merged {
                    m.1 = 3;
                }
            }
            self.merged.sort_unstable();
            let merged = std::mem::take(&mut self.merged);
            let mut i = 0;
            while i < merged.len() {
                let t = merged[i].0;
                let mut which = 0;
                while i < merged.len() && merged[i].0 == t {
                    which |= merged[i].1;
                    i += 1;
                }
                self.at(t, which);
            }
            read += merged.len();
            self.merged = merged;
            if read < budget / 8 {
                self.span = self.span.saturating_mul(2);
            }
            self.pos = end;
            if self.pos >= self.b {
                self.unmatched += self.pending.len() as u64;
                self.pending.clear();
                self.done = true;
            }
        }
        !self.done
    }

    fn fraction(&self) -> f64 {
        if self.done {
            1.0
        } else {
            (self.pos - self.a) as f64 / (self.b - self.a).max(1) as f64
        }
    }
}

/// The delays of A to B: the rows and statistics, then the histogram (a second pass over the same changes).
pub struct DelayWork {
    key: DelayKey,
    names: (String, String),
    first: DelayScan,
    second: Option<DelayScan>,
    out: Option<DelayTable>,
    tick_hz: f64,
}

impl DelayWork {
    fn new(doc: &Document, key: &DelayKey) -> DelayWork {
        let first = DelayScan::new(dl(&doc.lines[key.from]), dl(&doc.lines[key.to]), key, true, None);
        DelayWork {
            names: (doc.lines[key.from].name.clone(), doc.lines[key.to].name.clone()),
            key: key.clone(),
            first,
            second: None,
            out: None,
            tick_hz: doc.tick_hz,
        }
    }

    fn advance(&mut self, budget: usize) -> bool {
        if !self.first.done && self.first.advance(budget) {
            return true;
        }
        let st = self.first.acc.stat();
        if self.second.is_none() {
            let h = Histogram::for_stat(st, self.key.bins, true);
            let mut s = DelayScan::new(
                dl(&self.first.a_line),
                dl(&self.first.b_line),
                &self.key,
                false,
                Some(h),
            );
            if st.n == 0 {
                s.done = true;
            }
            self.second = Some(s);
        }
        let second = self.second.as_mut().expect("the second pass");
        if !second.done && second.advance(budget) {
            return true;
        }
        if self.out.is_none() {
            let hist = second.hist.take().unwrap_or_default();
            self.out = Some(DelayTable {
                from: self.names.0.clone(),
                from_edge: self.key.from_edge,
                to: self.names.1.clone(),
                to_edge: self.key.to_edge,
                range: self.key.range,
                stat: st,
                rows: self.first.rows.take().unwrap_or_default(),
                truncated: self.first.truncated,
                hist,
                unmatched: self.first.unmatched,
                limit: self.key.limit.map(|l| l.scaled(1.0 / self.tick_hz)),
                fails: self.first.fails,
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

struct DelayJob(DelayWork);

impl Work for DelayJob {
    fn step(&mut self, ctl: &JobControl) -> bool {
        let more = self.0.advance(STEP_EDGES);
        ctl.set_progress(self.0.fraction());
        more
    }
    fn finish(self: Box<Self>) -> JobOutput {
        JobOutput::Delays(self.0.out.unwrap_or_default())
    }
}

/// A row of the delay table as text (`Session::delay_rows`).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct DelayRowView {
    pub row: usize,
    pub from: String,
    pub to: String,
    pub delay: String,
    /// past 3 σ of the mean
    pub outlier: bool,
    /// outside the limit
    pub fail: bool,
    pub shown: bool,
}

/// The delay table's statistics and histogram (`Session::delay_view`).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct DelayView {
    pub from: String,
    pub to: String,
    /// "A ↑ → B ↑"
    pub title: String,
    pub rows: usize,
    pub truncated: bool,
    pub n: u64,
    pub min: String,
    pub mean: String,
    pub max: String,
    pub sd: String,
    pub pp: String,
    pub unmatched: u64,
    /// the limit as text (empty: none), the delays outside it
    pub limit: String,
    pub fails: u64,
    pub bars: Vec<HistBar>,
    pub below: u64,
    pub above: u64,
    pub peak: u64,
    pub lo: String,
    pub hi: String,
    pub outliers: usize,
}

impl Session {
    fn delay_key(&self) -> Option<DelayKey> {
        let p = &self.delays;
        let d = self.doc.as_ref()?;
        let from = d.line_index(p.from.as_deref()?)?;
        let to = d.line_index(p.to.as_deref()?)?;
        Some(DelayKey {
            generation: d.generation,
            range: scope_range(self, p.scope)?,
            from,
            from_edge: p.from_edge,
            to,
            to_edge: p.to_edge,
            bins: p.bins,
            limit: p.limit.map(|l| l.scaled(d.tick_hz)),
        })
    }

    /// The delay table worked out again when what it is for changed: at once when small, else as a job.
    pub(crate) fn refresh_delays(&mut self) {
        let key = self.delay_key();
        if key == self.delays.key {
            return;
        }
        if let Some(id) = self.delays.job.take() {
            self.cancel_quietly(id);
        }
        self.delays.key = key.clone();
        self.delays.shown = None;
        match (&key, self.doc.as_ref()) {
            (Some(k), Some(d)) => {
                let mut w = DelayWork::new(d, k);
                if w.advance(INLINE_EDGES) {
                    let label = format!("{} → {}", w.names.0, w.names.1);
                    let job = Job::new(JobKind::Delays, &label, d.generation, Box::new(DelayJob(w)));
                    self.delays.job = Some(self.queue_job(job));
                } else {
                    self.delays.table = w.out;
                }
            }
            _ => self.delays.table = None,
        }
    }

    /// A delays job's table, when it is the one still asked for.
    pub(crate) fn take_delays(&mut self, id: JobId, t: DelayTable) {
        if self.delays.job == Some(id) {
            self.delays.job = None;
            self.delays.table = Some(t);
        }
    }

    pub(crate) fn apply_delays(&mut self, c: DelayCmd) -> Result<(), String> {
        let check_line = |s: &Session, l: &Option<String>| -> Result<(), String> {
            if let Some(n) = l {
                s.doc
                    .as_ref()
                    .ok_or("no recording open")?
                    .line_index(n)
                    .ok_or(format!("no line {n}"))?;
            }
            Ok(())
        };
        match c {
            DelayCmd::From { line, edge } => {
                check_line(self, &line)?;
                self.delays.from = line;
                self.delays.from_edge = edge;
            }
            DelayCmd::To { line, edge } => {
                check_line(self, &line)?;
                self.delays.to = line;
                self.delays.to_edge = edge;
            }
            DelayCmd::Scope(s) => self.delays.scope = s,
            DelayCmd::Bins(n) => self.delays.bins = n.clamp(4, 1024),
            DelayCmd::Limit(l) => {
                let l = l.filter(|l| !l.is_empty());
                if let Some(l) = &l {
                    l.check()?;
                }
                self.delays.limit = l;
            }
            DelayCmd::LimitText { min, max } => {
                let q = crate::limits::Quantity::Period;
                let l = Limit {
                    min: crate::limits::parse_value(q, &min)?,
                    max: crate::limits::parse_value(q, &max)?,
                };
                return self.apply_delays(DelayCmd::Limit(Some(l)));
            }
            DelayCmd::Show(i) => {
                let r = *self
                    .delays
                    .table
                    .as_ref()
                    .and_then(|t| t.rows.get(i))
                    .ok_or(format!("no row {i}"))?;
                self.show_delay(i, r);
            }
            DelayCmd::NextOutlier | DelayCmd::PrevOutlier | DelayCmd::NextFail | DelayCmd::PrevFail => {
                let fwd = matches!(c, DelayCmd::NextOutlier | DelayCmd::NextFail);
                let fail = matches!(c, DelayCmd::NextFail | DelayCmd::PrevFail);
                let hz = self.doc.as_ref().map(|d| d.tick_hz).unwrap_or(1.0);
                let t = self.delays.table.as_ref().ok_or("no delays")?;
                let n = t.rows.len();
                let from = self.delays.shown;
                let order: Box<dyn Iterator<Item = usize>> = match (fwd, from) {
                    (true, Some(k)) => Box::new(k + 1..n),
                    (true, None) => Box::new(0..n),
                    (false, Some(k)) => Box::new((0..k).rev()),
                    (false, None) => Box::new((0..n).rev()),
                };
                let is = |r: &DelayRow| {
                    if fail {
                        t.fails_limit(r.delay(), hz)
                    } else {
                        t.stat.outlier(r.delay() as f64)
                    }
                };
                let mut found = None;
                for i in order {
                    if is(&t.rows[i]) {
                        found = Some(i);
                        break;
                    }
                }
                let i = found.ok_or(if fail { "no more failures" } else { "no more outliers" })?;
                let r = t.rows[i];
                self.show_delay(i, r);
            }
        }
        Ok(())
    }

    fn show_delay(&mut self, i: usize, r: DelayRow) {
        self.delays.shown = Some(i);
        self.cursors = [Some(r.from), Some(r.to)];
        let d = (r.to - r.from) as f64;
        let pad = (d * 0.5).max(2.0);
        self.show_ticks(r.from as f64 - pad, r.to as f64 + pad);
    }

    /// The delay table's rows `first..first + count` as text.
    pub fn delay_rows(&self, first: usize, count: usize) -> Vec<DelayRowView> {
        let Some(t) = &self.delays.table else { return vec![] };
        let ax = self.axis();
        t.rows
            .iter()
            .enumerate()
            .skip(first)
            .take(count)
            .map(|(i, r)| DelayRowView {
                row: i,
                from: ax.label(r.from as f64),
                to: ax.label(r.to as f64),
                delay: ax.duration(r.delay() as f64),
                outlier: t.stat.outlier(r.delay() as f64),
                fail: t.fails_limit(r.delay(), ax.tick_hz),
                shown: self.delays.shown == Some(i),
            })
            .collect()
    }

    /// The delay table's statistics and histogram as text and bars.
    pub fn delay_view(&self) -> Option<DelayView> {
        let t = self.delays.table.as_ref()?;
        let ax = self.axis();
        let dur = |x: f64| ax.duration(x);
        let s = t.stat;
        let h = &t.hist;
        let dash = || "–".to_string();
        Some(DelayView {
            from: t.from.clone(),
            to: t.to.clone(),
            title: format!("{} {} → {} {}", t.from, t.from_edge.arrow(), t.to, t.to_edge.arrow()),
            rows: t.rows.len(),
            truncated: t.truncated,
            n: s.n,
            min: if s.n > 0 { dur(s.min) } else { dash() },
            mean: if s.n > 0 { dur(s.mean) } else { dash() },
            max: if s.n > 0 { dur(s.max) } else { dash() },
            sd: if s.n > 1 { dur(s.sd) } else { dash() },
            pp: if s.n > 0 { dur(s.pp()) } else { dash() },
            unmatched: t.unmatched,
            limit: t
                .limit
                .map(|l| crate::limits::limit_text(&l, &fmt_time))
                .unwrap_or_default(),
            fails: t.fails,
            bars: (0..h.bins.len())
                .map(|k| HistBar {
                    count: h.bins[k],
                    outlier: h.bin_outlier(k),
                    from: dur(h.bin_start(k)),
                    to: dur(h.bin_start(k + 1)),
                })
                .collect(),
            below: h.below,
            above: h.above,
            peak: h.peak(),
            lo: dur(h.lo),
            hi: dur(h.hi),
            outliers: t.rows.iter().filter(|r| s.outlier(r.delay() as f64)).count(),
        })
    }
}
