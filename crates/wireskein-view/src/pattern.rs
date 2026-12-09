//! A pattern searched for on the waveform, over the lines' own changes (not the analysis): levels on some lines
//! (0 / 1 / either), edges on some (rising / falling / either), and a condition on a width — the pulse of a line
//! that ends at the hit, or the gap since the last change on the pattern's lines (longer than / shorter than /
//! between).
//!
//! Where a hit is:
//! - with an edge asked for: at each tick where every line with an edge asked for changes that way and every line
//!   with a level asked for is at it (after the changes there); its span from where the width asked for starts;
//! - with no edge but a pulse width: where that line changes, its pulse before (the span) as asked, the levels too;
//! - with no edge but a gap: at each change on the pattern's lines after a gap as asked;
//! - a period (`WidthOf::Period`): as a pulse, from the line's edge of the same direction before;
//! - a dropout (`WidthOf::Idle`): the lines quiet longer than the width at the levels asked, the hit that long after
//!   the quiet's start (its span the whole quiet), the range's end too;
//! - levels alone: each stretch where the lines become as asked (the span: until they no longer are).
//!
//! It runs as a job (`JobKind::Pattern`), a block of changes a step; the hits (up to `MAX_HITS`, all counted) go
//! to the overview and are gone through with next / previous (`PatternCmd`).
//!
//! In stages: a pattern, then another after it (within a time from the first's hit, or at any time later), and so
//! on (`PatternSearch::stages`). Each stage is searched over the range as above; a hit of the sequence starts at a
//! hit of the first stage and takes, for each next stage, its first hit after the stage before's (strictly later),
//! within that stage's time when it has one. The next sequence starts after the last one's end, so they do not
//! overlap. Its span runs from the first stage's hit to the last's; the cursors go to both ends.

use crate::busval::{BusCond, BusSource, Resolved, ValueCmp, Word};
use crate::document::{DLine, Document};
use crate::job::{Job, JobControl, JobId, JobKind, JobOutput, Work};
use crate::stats::{Scope, scope_range};
use crate::{Session, Tick};
use serde::{Deserialize, Serialize};
use std::sync::Arc;

/// The hits kept (more are counted).
pub const MAX_HITS: usize = 2_000_000;
/// The changes a job's step reads (over every line of the pattern).
pub const STEP_EDGES: usize = 1 << 20;

/// A level asked of a line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Level {
    /// either
    #[default]
    X,
    Low,
    High,
}

/// An edge asked of a line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Edge {
    #[default]
    None,
    Rising,
    Falling,
    Any,
}

/// What is asked of a line.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Term {
    pub line: String,
    pub level: Level,
    pub edge: Edge,
}

/// How a width compares.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Cmp {
    /// longer than a
    #[default]
    Gt,
    /// shorter than a
    Lt,
    /// a to b
    Between,
}

/// Which width.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum WidthOf {
    /// the pulse of this line that ends at the hit
    Pulse(String),
    /// the time since the last change on the pattern's lines (on any line when the pattern names none)
    Gap,
    /// the period of this line that ends at the hit: from its edge of the same direction before
    Period(String),
    /// a dropout: no change on the pattern's lines (any line when it names none) for longer than the width, the
    /// levels asked all the while; the hit that long after the last change, not waiting for the next (longer than
    /// only; levels, not edges)
    Idle,
}

impl WidthOf {
    /// The line it measures (a pulse's or a period's).
    pub fn line(&self) -> Option<&str> {
        match self {
            WidthOf::Pulse(n) | WidthOf::Period(n) => Some(n),
            WidthOf::Gap | WidthOf::Idle => None,
        }
    }
}

/// A condition on a width, in seconds.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct WidthCond {
    pub of: WidthOf,
    pub cmp: Cmp,
    pub a: f64,
    #[serde(default)]
    pub b: f64,
}

impl WidthCond {
    fn holds(&self, w: f64) -> bool {
        match self.cmp {
            Cmp::Gt => w > self.a,
            Cmp::Lt => w < self.a,
            Cmp::Between => w >= self.a.min(self.b) && w <= self.a.max(self.b),
        }
    }
}

/// An analog line crossing a level (an analog trigger, searched in the recording whatever the device that took it
/// could trigger on): rising, falling or either (`Edge::None` taken as rising), the level as shown (None: the middle
/// of the line's least and most in the range), with a hysteresis (as shown; None: a tenth of the swing in the
/// range: the line has to go that far below the level, then that far above it, for a rising crossing), and a holdoff
/// (seconds: a crossing within it after the last one taken is not one; None: none). The hit is at the first sample
/// past the level.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AnalogCond {
    pub line: String,
    #[serde(default)]
    pub edge: Edge,
    #[serde(default)]
    pub level: Option<f64>,
    #[serde(default)]
    pub hysteresis: Option<f64>,
    #[serde(default)]
    pub holdoff: Option<f64>,
}

impl AnalogCond {
    /// Its level, hysteresis and holdoff as a field shows them (`PatternCmd::AnalogText` reads them back; empty: not
    /// set), the line's unit `unit`.
    pub fn texts(&self, unit: &str) -> [String; 3] {
        // "250.0000 mV" as "250 mV"
        let v = |x: Option<f64>| {
            x.map(|x| {
                let t = crate::stats::fmt_value(x, unit);
                let (n, u) = t.split_once(' ').unwrap_or((&t, ""));
                let n = if n.contains('.') {
                    n.trim_end_matches('0').trim_end_matches('.')
                } else {
                    n
                };
                format!("{n} {u}").trim_end().to_string()
            })
            .unwrap_or_default()
        };
        [
            v(self.level),
            v(self.hysteresis),
            self.holdoff.map(crate::time::fmt_time).unwrap_or_default(),
        ]
    }
}

/// A pattern.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Pattern {
    pub terms: Vec<Term>,
    pub width: Option<WidthCond>,
    /// a bus's value asked for (`busval`): a parallel bus's at the hit, or the word spanning it
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bus: Option<BusCond>,
    /// an analog line's crossing asked for (`AnalogCond`): the hits are its crossings, each where the levels asked
    /// of the logic lines hold (their edges, a width or a bus not taken with it)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub analog: Option<AnalogCond>,
}

impl Pattern {
    /// What is asked of a line (None: nothing).
    pub fn term(&self, line: &str) -> Option<&Term> {
        self.terms.iter().find(|t| t.line == line)
    }
    /// Its analog crossing's fields as text (`AnalogCond::texts`, the unit of its line in `doc`).
    pub fn analog_texts(&self, doc: Option<&Document>) -> Option<[String; 3]> {
        let c = self.analog.as_ref()?;
        let unit = doc
            .and_then(|d| d.analog.iter().find(|a| a.name == c.line))
            .map(|a| a.unit.as_str())
            .unwrap_or("");
        Some(c.texts(unit))
    }
    /// Whether it asks for anything.
    pub fn is_empty(&self) -> bool {
        self.width.is_none()
            && self.bus.is_none()
            && self.analog.is_none()
            && self.terms.iter().all(|t| t.level == Level::X && t.edge == Edge::None)
    }
}

/// A stage after the first of a pattern in stages: its pattern, and how soon after the stage before's hit its own
/// must come (seconds; None: at any time later).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Stage {
    pub pattern: Pattern,
    #[serde(default)]
    pub within: Option<f64>,
}

/// A hit: the stretch it spans and the tick it is at (where the edge is, or where the levels became as asked).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Hit {
    pub t0: Tick,
    pub t1: Tick,
    pub at: Tick,
}

/// The hits of a search.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PatternHits {
    pub hits: Vec<Hit>,
    /// every hit counted (more than `hits` past `MAX_HITS`)
    pub count: u64,
    pub range: (Tick, Tick),
    /// a search in stages: where each hit's last stage is (as many as `hits`; empty for one stage)
    pub ends: Vec<Tick>,
}

/// The pattern search's form and its hits (`Session::pattern`).
#[derive(Clone, Debug, Default)]
pub struct PatternSearch {
    pub pattern: Pattern,
    /// the stages after the first (`pattern`), in order (none: a pattern of one stage)
    pub stages: Vec<Stage>,
    pub scope: Scope,
    /// the hits of the last search (None: not searched since the recording opened or the search was cleared)
    pub found: Option<PatternHits>,
    /// the hit gone to last
    pub cur: Option<usize>,
    /// the job searching, if any
    pub job: Option<JobId>,
}

/// A change of the pattern search (`Command::Pattern`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum PatternCmd {
    /// what is asked of a line (`X` and no edge: nothing)
    Term {
        line: String,
        level: Level,
        edge: Edge,
    },
    /// the width condition (None: none)
    Width(Option<WidthCond>),
    Scope(Scope),
    /// the whole pattern at once
    Set(Pattern),
    /// nothing asked of any line, the hits let go
    Clear,
    /// searched (a job; the hits before let go)
    Run,
    Next,
    Prev,
    /// a hit (an index of the hits) shown
    Show(usize),
    /// another stage after the last (an empty pattern, at any time later)
    AddStage,
    /// a stage after the first dropped (an index of `stages`: 0 is the second stage)
    RemoveStage(usize),
    /// what is asked of a line in a stage after the first (`X` and no edge: nothing)
    StageTerm {
        stage: usize,
        line: String,
        level: Level,
        edge: Edge,
    },
    /// a stage's width condition (None: none)
    StageWidth {
        stage: usize,
        width: Option<WidthCond>,
    },
    /// how soon after the stage before a stage's hit must come, seconds (None: at any time later)
    StageWithin {
        stage: usize,
        within: Option<f64>,
    },
    /// the stages after the first at once
    SetStages(Vec<Stage>),
    /// the bus's value the first stage asks for (None: none)
    Bus(Option<BusCond>),
    /// a stage's after the first
    StageBus {
        stage: usize,
        bus: Option<BusCond>,
    },
    /// the same typed (`ValueCmp::parse`: "0x50", "!=5", "0x10..0x1f", "!16..31"; empty, or no source: none), for
    /// the first stage (None) or a stage after it
    BusText {
        stage: Option<usize>,
        source: Option<BusSource>,
        text: String,
    },
    /// the analog crossing asked for by the first stage (None) or a stage after it (`analog` None: none)
    Analog {
        stage: Option<usize>,
        analog: Option<AnalogCond>,
    },
    /// the same typed: the line (None: none), the edge, the level and the hysteresis as a number with an SI prefix and
    /// the unit or not ("1.65", "300 mV"; empty: the middle, a tenth of the swing), the holdoff as a time ("800 us";
    /// empty: none)
    AnalogText {
        stage: Option<usize>,
        line: Option<String>,
        edge: Edge,
        level: String,
        hysteresis: String,
        holdoff: String,
    },
    /// a marker at each hit of the last search (named by its number; at most `MARK_MAX` hits)
    Mark,
}

/// The most hits `PatternCmd::Mark` puts a marker at.
pub const MARK_MAX: usize = 1000;

/// An analog crossing as typed (`PatternCmd::AnalogText`); None: none asked.
pub fn analog_from_text(
    line: Option<String>,
    edge: Edge,
    level: &str,
    hysteresis: &str,
    holdoff: &str,
    lang: crate::Lang,
) -> Result<Option<AnalogCond>, String> {
    let Some(line) = line.filter(|l| !l.is_empty()) else {
        return Ok(None);
    };
    let value = |t: &str, key: &str, min0: bool| -> Result<Option<f64>, String> {
        let t = t.trim();
        if t.is_empty() {
            return Ok(None);
        }
        crate::limits::parse_si(t)
            .filter(|v| v.is_finite() && (!min0 || *v >= 0.0))
            .map(Some)
            .ok_or_else(|| format!("{}: {t}", crate::text::tr(key, lang)))
    };
    let level = value(level, "pattern.analog_level", false)?;
    let hysteresis = value(hysteresis, "pattern.analog_hysteresis", true)?;
    let h = holdoff.trim();
    let holdoff = if h.is_empty() {
        None
    } else {
        Some(
            crate::time::parse_secs(h, false)
                .filter(|h| h.is_finite() && *h >= 0.0)
                .ok_or_else(|| format!("{}: {h}", crate::text::tr("persist.holdoff", lang)))?,
        )
        .filter(|&h| h > 0.0)
    };
    Ok(Some(AnalogCond {
        line,
        edge,
        level,
        hysteresis,
        holdoff,
    }))
}

/// The hits of an analog crossing `c` in ticks [a, b) of a recording: each crossing (`AnalogLine::crossings_with`)
/// not within the holdoff after the last one taken, where every line of `levels` (a line and the level asked of it,
/// 0 or 1) is at it.
pub fn analog_hits(
    doc: &Document,
    c: &AnalogCond,
    levels: &[(DLine, u8)],
    a: Tick,
    b: Tick,
) -> Result<PatternHits, String> {
    let l = doc
        .analog
        .iter()
        .find(|x| x.name == c.line)
        .ok_or(format!("no analog line {}", c.line))?;
    if c.level.is_some_and(|v| !v.is_finite())
        || c.hysteresis.is_some_and(|h| !(h.is_finite() && h >= 0.0))
        || c.holdoff.is_some_and(|h| !(h.is_finite() && h >= 0.0))
    {
        return Err("an analog crossing's level, hysteresis and holdoff are numbers".into());
    }
    let mut out = PatternHits {
        range: (a, b),
        ..Default::default()
    };
    let n = l.values.len();
    if n == 0 || l.dt <= 0.0 || b <= a {
        return Ok(out);
    }
    let k = |t: Tick| (((t as f64 - l.t0) / l.dt).ceil().max(0.0) as usize).min(n);
    let (k0, k1) = (k(a), k(b));
    // as shown to as the samples are (the gain is above 0)
    let (g, o) = l.map64;
    let raw = c.level.map(|v| (v - o) / g);
    let hyst = c.hysteresis.map(|h| h / g.abs());
    let mut ks = match c.edge {
        Edge::Falling => l.crossings_with(k0, k1, true, raw, hyst),
        Edge::Rising | Edge::None => l.crossings_with(k0, k1, false, raw, hyst),
        Edge::Any => l.crossings_with(k0, k1, false, raw, hyst).map(|mut up| {
            up.extend(l.crossings_with(k0, k1, true, raw, hyst).unwrap_or_default());
            up.sort_unstable();
            up.dedup();
            up
        }),
    }
    .unwrap_or_default();
    if let Some(h) = c.holdoff {
        ks = crate::persist::held_off(&ks, h * doc.tick_hz / l.dt);
    }
    for kk in ks {
        let at = (l.t0 + kk as f64 * l.dt).round() as Tick;
        if at < a || at >= b {
            continue;
        }
        if levels
            .iter()
            .any(|(dl, want)| crate::measure::level_before(dl, at + 1) != *want)
        {
            continue;
        }
        out.count += 1;
        if out.hits.len() < MAX_HITS {
            out.hits.push(Hit { t0: at, t1: at, at });
        }
    }
    Ok(out)
}

/// The hits of a search in stages: each stage's hits (sorted by where they are) made into sequences.
pub fn chain(first: &PatternHits, stages: &[(&PatternHits, Option<Tick>)]) -> PatternHits {
    let mut out = PatternHits {
        range: first.range,
        ..Default::default()
    };
    let mut after = Tick::MIN;
    'hits: for h1 in &first.hits {
        if h1.at <= after {
            continue;
        }
        let (mut cur, mut t0, mut t1) = (h1.at, h1.t0, h1.t1);
        for (hits, within) in stages {
            let k = hits.hits.partition_point(|h| h.at <= cur);
            let Some(h) = hits.hits.get(k) else { break 'hits };
            if within.is_some_and(|w| h.at - cur > w) {
                continue 'hits;
            }
            cur = h.at;
            t0 = t0.min(h.t0);
            t1 = t1.max(h.t1).max(h.at);
        }
        out.count += 1;
        if out.hits.len() < MAX_HITS {
            out.hits.push(Hit { t0, t1, at: h1.at });
            out.ends.push(cur);
        }
        after = cur;
    }
    out
}

/// What is asked of a line set in a pattern (in the recording's order of lines).
pub(crate) fn set_term(p: &mut Pattern, order: &[String], line: String, level: Level, edge: Edge) {
    p.terms.retain(|t| t.line != line);
    if level != Level::X || edge != Edge::None {
        p.terms.push(Term { line, level, edge });
        p.terms
            .sort_by_key(|t| order.iter().position(|n| *n == t.line).unwrap_or(usize::MAX));
    }
}

/// The search over the changes of the pattern's lines in [a, b), a block of time a step.
pub struct PatternWork {
    lines: Vec<DLine>,
    want_level: Vec<Option<u8>>,
    want_edge: Vec<Edge>,
    edge_terms: Vec<usize>,
    /// the width condition in ticks: the line of its pulse (None: the gap), the compare
    width: Option<(Option<usize>, WidthCond)>,
    b: Tick,
    pos: Tick,
    span: Tick,
    levels: Vec<u8>,
    last: Vec<Option<Tick>>,
    /// each line's change before its last (a period's start)
    prev: Vec<Option<Tick>>,
    last_any: Option<Tick>,
    /// a dropout's quiet since (the range's start or the last change), in ticks its width (None: not a dropout)
    quiet: Tick,
    idle: Option<f64>,
    was_ok: bool,
    open: Option<Tick>,
    out: PatternHits,
    buf: Vec<Tick>,
    merged: Vec<(Tick, usize)>,
    a: Tick,
    done: bool,
    /// a parallel bus's lines (indices of `lines`, the most significant first) and the value asked of them
    bus_k: Vec<usize>,
    bus_cmp: Option<ValueCmp>,
    /// words whose value is asked for at each hit
    words: Option<(Arc<Vec<Word>>, ValueCmp)>,
}

impl PatternWork {
    /// The search of `p` over [a, b) of a recording (its lines checked); `bus`: its bus condition resolved
    /// (`Session::resolve_bus`).
    pub fn new(
        doc: &Document,
        p: &Pattern,
        bus: Option<(Resolved, ValueCmp)>,
        a: Tick,
        b: Tick,
    ) -> Result<PatternWork, String> {
        if p.is_empty() {
            return Err("the pattern asks for nothing".into());
        }
        if let Some(c) = &p.analog {
            // an analog crossing: found at once over the line's samples, the levels asked looked up at each
            if p.terms.iter().any(|t| t.edge != Edge::None) || p.width.is_some() || p.bus.is_some() {
                return Err("an analog crossing takes the lines' levels, not their edges, a width or a bus".into());
            }
            let mut levels = vec![];
            for t in &p.terms {
                let want = match t.level {
                    Level::X => continue,
                    Level::Low => 0,
                    Level::High => 1,
                };
                let l = &doc.lines[doc.line_index(&t.line).ok_or(format!("no line {}", t.line))?];
                levels.push((
                    DLine {
                        name: l.name.clone(),
                        src: l.src.clone(),
                        lod: l.lod.clone(),
                    },
                    want,
                ));
            }
            return Ok(PatternWork::done_with(analog_hits(doc, c, &levels, a, b)?, a, b));
        }
        let mut idx: Vec<usize> = vec![];
        let mut want_level = vec![];
        let mut want_edge = vec![];
        let find = |n: &str| doc.line_index(n).ok_or(format!("no line {n}"));
        for t in &p.terms {
            if t.level == Level::X && t.edge == Edge::None {
                continue;
            }
            idx.push(find(&t.line)?);
            want_level.push(match t.level {
                Level::X => None,
                Level::Low => Some(0),
                Level::High => Some(1),
            });
            want_edge.push(t.edge);
        }
        let mut width = None;
        if let Some(w) = &p.width {
            if !(w.a.is_finite() && w.b.is_finite()) || w.a < 0.0 {
                return Err("a width is a number of seconds".into());
            }
            let ticks = |s: f64| s * doc.tick_hz;
            let wt = WidthCond {
                a: ticks(w.a),
                b: ticks(w.b),
                ..w.clone()
            };
            if w.of == WidthOf::Idle {
                if w.cmp != Cmp::Gt {
                    return Err("a dropout is longer than a time".into());
                }
                if p.terms.iter().any(|t| t.edge != Edge::None) {
                    return Err("a dropout takes levels, not edges".into());
                }
            }
            let line = match &w.of {
                WidthOf::Pulse(n) | WidthOf::Period(n) => {
                    let i = find(n)?;
                    Some(match idx.iter().position(|&x| x == i) {
                        Some(k) => k,
                        None => {
                            idx.push(i);
                            want_level.push(None);
                            want_edge.push(Edge::None);
                            idx.len() - 1
                        }
                    })
                }
                WidthOf::Gap | WidthOf::Idle => None,
            };
            width = Some((line, wt));
        }
        let mut bus_k = vec![];
        let mut bus_cmp = None;
        let mut words = None;
        match bus {
            Some((Resolved::Lines(ls), cmp)) => {
                for i in ls {
                    let k = match idx.iter().position(|&x| x == i) {
                        Some(k) => k,
                        None => {
                            idx.push(i);
                            want_level.push(None);
                            want_edge.push(Edge::None);
                            idx.len() - 1
                        }
                    };
                    bus_k.push(k);
                }
                bus_cmp = Some(cmp);
            }
            Some((Resolved::Words(w), cmp)) => words = Some((w, cmp)),
            None => {}
        }
        // words alone: each word in the range whose value holds
        if idx.is_empty()
            && width.is_none()
            && let Some((w, cmp)) = &words
        {
            let mut out = PatternHits {
                range: (a, b),
                ..Default::default()
            };
            for x in w.iter().filter(|x| x.s >= a && x.s < b && cmp.holds(x.v)) {
                out.count += 1;
                if out.hits.len() < MAX_HITS {
                    out.hits.push(Hit {
                        t0: x.s,
                        t1: x.e,
                        at: x.s,
                    });
                }
            }
            return Ok(PatternWork::done_with(out, a, b));
        }
        if idx.is_empty() {
            // a gap alone: on every line
            idx = (0..doc.lines.len()).collect();
            want_level = vec![None; idx.len()];
            want_edge = vec![Edge::None; idx.len()];
        }
        let lines: Vec<DLine> = idx
            .iter()
            .map(|&i| {
                let l = &doc.lines[i];
                DLine {
                    name: l.name.clone(),
                    src: l.src.clone(),
                    lod: l.lod.clone(),
                }
            })
            .collect();
        let levels: Vec<u8> = lines.iter().map(|l| crate::measure::level_before(l, a)).collect();
        let mut back = vec![];
        let last: Vec<Option<Tick>> = lines
            .iter()
            .map(|l| crate::measure::last_before(l, a, &mut back))
            .collect();
        let last_any = last.iter().flatten().copied().max();
        let prev = vec![None; lines.len()];
        let idle = width
            .as_ref()
            .filter(|w: &&(Option<usize>, WidthCond)| w.1.of == WidthOf::Idle)
            .map(|w| w.1.a);
        let edge_terms = (0..lines.len()).filter(|&k| want_edge[k] != Edge::None).collect();
        let mut w = PatternWork {
            lines,
            want_level,
            want_edge,
            edge_terms,
            width,
            b,
            pos: a,
            span: ((b - a) / 64).max(1),
            levels,
            last,
            prev,
            last_any,
            quiet: last_any.unwrap_or(a),
            idle,
            was_ok: false,
            open: None,
            out: PatternHits {
                range: (a, b),
                ..Default::default()
            },
            buf: vec![],
            merged: vec![],
            a,
            done: b <= a,
            bus_k,
            bus_cmp,
            words,
        };
        w.was_ok = w.levels_ok();
        Ok(w)
    }

    fn levels_ok(&self) -> bool {
        self.want_level
            .iter()
            .zip(&self.levels)
            .all(|(w, &l)| w.is_none_or(|v| v == l))
            && self
                .bus_cmp
                .is_none_or(|c| c.holds(crate::busval::value_of(self.bus_k.iter().map(|&k| self.levels[k]))))
    }

    fn hit(&mut self, t0: Tick, t1: Tick, at: Tick) {
        if let Some((w, cmp)) = &self.words
            && !crate::busval::word_at(w, at).is_some_and(|x| cmp.holds(x.v))
        {
            return;
        }
        self.out.count += 1;
        if self.out.hits.len() < MAX_HITS {
            self.out.hits.push(Hit { t0, t1, at });
        }
    }

    /// The changes at tick t on lines `changed` (indices of the pattern's lines).
    /// A dropout before t (the lines quiet through t, at their levels): hit that long after the quiet's start.
    fn quiet_until(&mut self, t: Tick) {
        let Some(w) = self.idle else { return };
        let q = self.quiet;
        if (t - q) as f64 > w && self.levels_ok() {
            let at = q + w.floor() as Tick + 1;
            if at >= self.a {
                self.hit(q, t, at);
            }
        }
        // once a quiet
        self.quiet = Tick::MAX / 2;
    }

    fn at(&mut self, t: Tick, changed: &[usize]) {
        self.quiet_until(t);
        for &k in changed {
            self.levels[k] ^= 1;
        }
        let ok = self.levels_ok();
        let width_from = |w: &(Option<usize>, WidthCond), last: &[Option<Tick>], prev: &[Option<Tick>], last_any| {
            let from = match w.0 {
                Some(k) => {
                    if !changed.contains(&k) {
                        return None;
                    }
                    if matches!(w.1.of, WidthOf::Period(_)) {
                        prev[k]?
                    } else {
                        last[k]?
                    }
                }
                None => last_any?,
            };
            w.1.holds((t - from) as f64).then_some(from)
        };
        if self.idle.is_some() {
            // a dropout's hits are its quiets' (`quiet_until`)
        } else if !self.edge_terms.is_empty() {
            let edges_ok = self.edge_terms.iter().all(|&k| {
                changed.contains(&k)
                    && match self.want_edge[k] {
                        Edge::Rising => self.levels[k] == 1,
                        Edge::Falling => self.levels[k] == 0,
                        _ => true,
                    }
            });
            if edges_ok && ok {
                match &self.width {
                    None => self.hit(t, t, t),
                    Some(w) => {
                        if let Some(from) = width_from(w, &self.last, &self.prev, self.last_any) {
                            self.hit(from, t, t);
                        }
                    }
                }
            }
        } else if let Some(w) = &self.width {
            if ok && let Some(from) = width_from(w, &self.last, &self.prev, self.last_any) {
                self.hit(from, t, t);
            }
        } else {
            if ok && !self.was_ok {
                self.open = Some(t);
            }
            if !ok
                && self.was_ok
                && let Some(s) = self.open.take()
            {
                self.hit(s, t, s);
            }
        }
        for &k in changed {
            self.prev[k] = self.last[k];
            self.last[k] = Some(t);
        }
        self.last_any = Some(t);
        self.quiet = t;
        self.was_ok = ok;
    }

    /// A search already done: its hits `out`.
    fn done_with(out: PatternHits, a: Tick, b: Tick) -> PatternWork {
        PatternWork {
            lines: vec![],
            want_level: vec![],
            want_edge: vec![],
            edge_terms: vec![],
            width: None,
            b,
            pos: b,
            span: 1,
            levels: vec![],
            last: vec![],
            prev: vec![],
            last_any: None,
            quiet: a,
            idle: None,
            was_ok: false,
            open: None,
            out,
            buf: vec![],
            merged: vec![],
            a,
            done: true,
            bus_k: vec![],
            bus_cmp: None,
            words: None,
        }
    }

    /// Reads up to about `budget` changes; false once done.
    pub fn advance(&mut self, budget: usize) -> bool {
        let mut read = 0;
        while !self.done && read < budget {
            let end = self.pos.saturating_add(self.span).min(self.b);
            self.merged.clear();
            let mut capped = false;
            for (k, l) in self.lines.iter().enumerate() {
                self.buf.clear();
                if !l.src.edges_in(self.pos, end, budget, &mut self.buf) {
                    capped = true;
                    break;
                }
                self.merged.extend(self.buf.iter().map(|&e| (e, k)));
            }
            if capped && self.span > 1 {
                self.span = (self.span / 4).max(1);
                continue;
            }
            self.merged.sort_unstable();
            let merged = std::mem::take(&mut self.merged);
            let mut i = 0;
            let mut changed = vec![];
            while i < merged.len() {
                let t = merged[i].0;
                changed.clear();
                while i < merged.len() && merged[i].0 == t {
                    changed.push(merged[i].1);
                    i += 1;
                }
                self.at(t, &changed);
            }
            read += merged.len();
            self.merged = merged;
            if read < budget / 8 {
                self.span = self.span.saturating_mul(2);
            }
            self.pos = end;
            if self.pos >= self.b {
                // a dropout still quiet at the range's end (through its last tick)
                self.quiet_until(self.b - 1);
                if let Some(s) = self.open.take() {
                    self.hit(s, self.b, s);
                }
                self.done = true;
            }
        }
        !self.done
    }

    pub fn fraction(&self) -> f64 {
        if self.done {
            1.0
        } else {
            (self.pos - self.a) as f64 / (self.b - self.a).max(1) as f64
        }
    }

    pub fn finish(self) -> PatternHits {
        self.out
    }
}

struct PatternJob(Option<PatternWork>, Option<PatternHits>);

impl Work for PatternJob {
    fn step(&mut self, ctl: &JobControl) -> bool {
        let Some(w) = self.0.as_mut() else { return false };
        if w.advance(STEP_EDGES) {
            ctl.set_progress(w.fraction());
            return true;
        }
        self.1 = self.0.take().map(|w| w.finish());
        false
    }
    fn finish(self: Box<Self>) -> JobOutput {
        JobOutput::Pattern(self.1.unwrap_or_default())
    }
}

/// A search in stages: each stage searched in turn over the range, then the hits chained.
struct StagedJob {
    works: Vec<PatternWork>,
    /// each stage's time limit, ticks (the first's None)
    within: Vec<Option<Tick>>,
    k: usize,
    found: Vec<PatternHits>,
    out: Option<PatternHits>,
}

impl Work for StagedJob {
    fn step(&mut self, ctl: &JobControl) -> bool {
        let n = self.works.len();
        if self.k < n {
            if self.works[self.k].advance(STEP_EDGES) {
                ctl.set_progress((self.k as f64 + self.works[self.k].fraction()) / n as f64);
                return true;
            }
            self.k += 1;
            if self.k < n {
                return true;
            }
        }
        if self.out.is_none() {
            for w in std::mem::take(&mut self.works) {
                let mut h = w.finish();
                h.hits.sort_by_key(|h| h.at);
                self.found.push(h);
            }
            let rest: Vec<(&PatternHits, Option<Tick>)> = self.found[1..]
                .iter()
                .zip(&self.within[1..])
                .map(|(h, w)| (h, *w))
                .collect();
            self.out = Some(chain(&self.found[0], &rest));
        }
        false
    }
    fn finish(self: Box<Self>) -> JobOutput {
        JobOutput::Pattern(self.out.unwrap_or_default())
    }
}

impl Session {
    pub(crate) fn apply_pattern(&mut self, c: PatternCmd) -> Result<(), String> {
        let order: Vec<String> = self
            .doc
            .as_ref()
            .map(|d| d.lines.iter().map(|l| l.name.clone()).collect())
            .unwrap_or_default();
        let p = &mut self.pattern;
        let stage = |p: &mut PatternSearch, k: usize| -> Result<(), String> {
            if k < p.stages.len() {
                Ok(())
            } else {
                Err(format!("no stage {}", k + 2))
            }
        };
        match c {
            PatternCmd::Term { line, level, edge } => set_term(&mut p.pattern, &order, line, level, edge),
            PatternCmd::AddStage => p.stages.push(Stage::default()),
            PatternCmd::RemoveStage(k) => {
                stage(p, k)?;
                p.stages.remove(k);
            }
            PatternCmd::StageTerm {
                stage: k,
                line,
                level,
                edge,
            } => {
                stage(p, k)?;
                set_term(&mut p.stages[k].pattern, &order, line, level, edge);
            }
            PatternCmd::StageWidth { stage: k, width } => {
                stage(p, k)?;
                p.stages[k].pattern.width = width;
            }
            PatternCmd::StageWithin { stage: k, within } => {
                stage(p, k)?;
                if within.is_some_and(|w| !(w.is_finite() && w > 0.0)) {
                    return Err("a time is a number of seconds above 0".into());
                }
                p.stages[k].within = within;
            }
            PatternCmd::SetStages(s) => p.stages = s,
            PatternCmd::Bus(b) => p.pattern.bus = b,
            PatternCmd::StageBus { stage: k, bus } => {
                stage(p, k)?;
                p.stages[k].pattern.bus = bus;
            }
            PatternCmd::BusText { stage: k, source, text } => {
                let bus = match source {
                    Some(source) if !text.trim().is_empty() => Some(BusCond {
                        source,
                        cmp: ValueCmp::parse(&text)?,
                    }),
                    _ => None,
                };
                return self.apply_pattern(match k {
                    None => PatternCmd::Bus(bus),
                    Some(stage) => PatternCmd::StageBus { stage, bus },
                });
            }
            PatternCmd::Analog { stage: k, analog } => {
                if let Some(c) = &analog {
                    let d = self.doc.as_ref().ok_or("no recording open")?;
                    if !d.analog.iter().any(|a| a.name == c.line) {
                        return Err(format!("no analog line {}", c.line));
                    }
                }
                let p = &mut self.pattern;
                match k {
                    None => p.pattern.analog = analog,
                    Some(k) => {
                        stage(p, k)?;
                        p.stages[k].pattern.analog = analog;
                    }
                }
            }
            PatternCmd::AnalogText {
                stage,
                line,
                edge,
                level,
                hysteresis,
                holdoff,
            } => {
                let analog = analog_from_text(line, edge, &level, &hysteresis, &holdoff, self.lang)?;
                return self.apply_pattern(PatternCmd::Analog { stage, analog });
            }
            PatternCmd::Mark => {
                let f = self.pattern.found.as_ref().ok_or("not searched")?;
                if f.hits.is_empty() {
                    return Err("no hits".into());
                }
                if f.hits.len() > MARK_MAX {
                    return Err(format!(
                        "{}: {} > {MARK_MAX}",
                        crate::text::tr("pattern.mark_too_many", self.lang),
                        f.hits.len()
                    ));
                }
                let ats: Vec<Tick> = f.hits.iter().map(|h| h.at).collect();
                let name = crate::text::tr("pattern.mark_name", self.lang).to_string();
                let m = &mut self.doc.as_mut().ok_or("no recording open")?.markers;
                for (i, at) in ats.into_iter().enumerate() {
                    m.add(Some(&format!("{name}{}", i + 1)), at, None);
                }
            }
            PatternCmd::Width(w) => p.pattern.width = w,
            PatternCmd::Scope(s) => p.scope = s,
            PatternCmd::Set(pat) => p.pattern = pat,
            PatternCmd::Clear => {
                p.pattern = Pattern::default();
                p.stages.clear();
                p.found = None;
                p.cur = None;
                if let Some(id) = p.job.take() {
                    self.cancel_quietly(id);
                }
            }
            PatternCmd::Run => {
                let d = self.doc.as_ref().ok_or("no recording open")?;
                let (a, b) = scope_range(self, self.pattern.scope).ok_or("no range to search")?;
                let bus_of = |p: &Pattern| -> Result<Option<(Resolved, ValueCmp)>, String> {
                    match &p.bus {
                        Some(c) => Ok(Some((self.resolve_bus(&c.source)?, c.cmp))),
                        None => Ok(None),
                    }
                };
                let w = PatternWork::new(d, &self.pattern.pattern, bus_of(&self.pattern.pattern)?, a, b)?;
                let job = if self.pattern.stages.is_empty() {
                    Job::new(JobKind::Pattern, "", d.generation, Box::new(PatternJob(Some(w), None)))
                } else {
                    let mut works = vec![w];
                    let mut within = vec![None];
                    for (k, st) in self.pattern.stages.iter().enumerate() {
                        let w = bus_of(&st.pattern)
                            .and_then(|bus| PatternWork::new(d, &st.pattern, bus, a, b))
                            .map_err(|e| format!("stage {}: {e}", k + 2))?;
                        works.push(w);
                        within.push(st.within.map(|s| (s * d.tick_hz).round() as Tick));
                    }
                    let label = format!("{} stages", works.len());
                    let job = StagedJob {
                        works,
                        within,
                        k: 0,
                        found: vec![],
                        out: None,
                    };
                    Job::new(JobKind::Pattern, &label, d.generation, Box::new(job))
                };
                if let Some(id) = self.pattern.job.take() {
                    self.cancel_quietly(id);
                }
                self.pattern.found = None;
                self.pattern.cur = None;
                self.pattern.job = Some(self.queue_job(job));
            }
            PatternCmd::Next | PatternCmd::Prev => {
                let fwd = c == PatternCmd::Next;
                let f = self.pattern.found.as_ref().ok_or("not searched")?;
                let n = f.hits.len();
                if n == 0 {
                    return Err("no hits".into());
                }
                let k = match self.pattern.cur {
                    Some(c) if fwd => (c + 1) % n,
                    Some(c) => (c + n - 1) % n,
                    None => {
                        let v = self.view().vp;
                        let centre = v.t_of(v.width / 2.0) as Tick;
                        let after = f.hits.partition_point(|h| h.at <= centre);
                        if fwd { after % n } else { (after + n - 1) % n }
                    }
                };
                self.show_hit(k)?;
            }
            PatternCmd::Show(k) => self.show_hit(k)?,
        }
        Ok(())
    }

    fn show_hit(&mut self, k: usize) -> Result<(), String> {
        let h = *self
            .pattern
            .found
            .as_ref()
            .and_then(|f| f.hits.get(k))
            .ok_or(format!("no hit {k}"))?;
        self.pattern.cur = Some(k);
        self.cursors[0] = Some(h.at);
        // a sequence's end: the last stage's hit
        if let Some(&e) = self.pattern.found.as_ref().and_then(|f| f.ends.get(k)) {
            self.cursors[1] = Some(e);
        }
        let v = self.view().vp;
        let span = (h.t1 - h.t0) as f64;
        if span > v.span() * 0.8 {
            let pad = (span * 0.25).max(2.0);
            self.show_ticks(h.t0 as f64 - pad, h.t1 as f64 + pad);
        } else {
            self.center_on(((h.t0 + h.t1) / 2) as f64);
        }
        Ok(())
    }

    /// A pattern job's hits, when it is the search still asked for.
    pub(crate) fn take_pattern(&mut self, id: JobId, hits: PatternHits) {
        if self.pattern.job == Some(id) {
            self.pattern.job = None;
            self.pattern.found = Some(hits);
            self.pattern.cur = None;
            self.auto.patterns_done += 1;
        }
    }
}
