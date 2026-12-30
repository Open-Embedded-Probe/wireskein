//! A second recording beside the main one, aligned in time: the same test taken twice, two probes on one board,
//! a capture against a known good one. Its lines are drawn under the main one's on the main one's time axis, and
//! the cursors measure across both (an edge of one to an edge of the other). Its markers are drawn (read only,
//! `Scene::ref_markers`) and it is analysed as a job of its own (its claims in `Reference::doc`'s analysis, its
//! annotation lanes `LaneKind::RefAnn` under its lines), all on the main one's time through the alignment.
//!
//! One main and one reference, not N: what a reference adds is how its ticks become the main one's
//! (main tick = `offset` + `scale` × reference tick), and how that was found ([`AlignBy`]):
//!
//! 1. **File**: an alignment written in either file to the other (`attach/alignment.json`'s `files`,
//!    wireskein-format §5.1.1, matched by the capture's `id`): edges matched by analysis, drift included.
//! 2. **Clock**: both parts' tick 0 on the same probe clock (`start_ns`, the same `boot_id`): one probe's two
//!    captures.
//! 3. **Wall**: both with the host's wall clock beside the probe's (`meta.probe.clock`'s `unix_ns`,
//!    `Document::wall_ns`): two probes read by one host, or by hosts whose clocks agree.
//! 4. **Markers**: a marker in each placed on the same event (by hand, or the first label both have).
//! 5. **Offset**: by hand (where the reference's tick 0 falls on the main's time, in seconds).
//!
//! `Auto` takes the first of 1 to 4 both recordings allow, else no offset (by hand from there).

use crate::document::Document;
use crate::layout::Layout;
use crate::markers::MarkerId;
use crate::{Tick, Viewport};
use serde::{Deserialize, Serialize};

/// How the reference is aligned to the main recording.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum AlignBy {
    /// the first that both allow: file, clock, wall, a marker label both have; else none (offset 0)
    Auto,
    /// an alignment one file holds to the other (`attach/alignment.json`'s `files`)
    File,
    /// the probe's clock (`start_ns`) both parts were taken on (the same boot)
    Clock,
    /// the host's wall clock both were read with (`unix_ns`)
    Wall,
    /// a marker of the main recording and one of the reference's on the same event
    Markers { main: MarkerId, reference: MarkerId },
    /// the reference's tick 0 at this time of the main one (seconds from its tick 0)
    Offset { seconds: f64 },
}

impl AlignBy {
    /// The text key of its name (`text::tr`).
    pub fn text_key(&self) -> &'static str {
        match self {
            AlignBy::Auto => "ref.by_none",
            AlignBy::File => "ref.by_file",
            AlignBy::Clock => "ref.by_clock",
            AlignBy::Wall => "ref.by_wall",
            AlignBy::Markers { .. } => "ref.by_markers",
            AlignBy::Offset { .. } => "ref.by_offset",
        }
    }
}

/// The reference recording and how its time maps onto the main one's.
pub struct Reference {
    pub doc: Document,
    /// how its channels are shown (from its file's `view/layout.json`, else fresh)
    pub layout: Layout,
    /// main tick = offset + scale × reference tick
    pub offset: f64,
    pub scale: f64,
    /// how the mapping was found (`Auto` resolved: never `Auto` here once aligned)
    pub by: AlignBy,
    /// what was asked (`Auto` kept, so a new main recording is aligned afresh the same way)
    pub asked: AlignBy,
    /// the math lines its own file's layout makes (`view/layout.json`'s `math`), kept to make when `math_own`
    pub own_math: Vec<crate::math::Math>,
    /// whether its math lines are its own file's (`own_math`); else (the default) the main recording's, so that a
    /// line made on both is the same expression
    pub math_own: bool,
    /// the digital lines its own file's layout makes from analog ones by a threshold (`view/layout.json`'s
    /// `derived`), kept to make when `derived_own`
    pub own_derived: Vec<crate::derived::Derived>,
    /// whether its threshold lines are its own file's (`own_derived`); else (the default) the main recording's, the
    /// same thresholds on the values as shown
    pub derived_own: bool,
}

impl Reference {
    /// A recording as the reference (not aligned yet: offset 0, the ticks' rates).
    pub fn new(doc: Document) -> Reference {
        let kept = doc
            .view_layout
            .as_ref()
            .and_then(|v| serde_json::from_value::<Layout>(v.clone()).ok());
        let own_math = kept.as_ref().map(|l| l.math.clone()).unwrap_or_default();
        let own_derived = kept.as_ref().map(|l| l.derived.clone()).unwrap_or_default();
        let layout = kept
            .map(|l| crate::session::fit_layout(l, &doc))
            .unwrap_or_else(|| Layout::for_document(&doc));
        Reference {
            doc,
            layout,
            offset: 0.0,
            scale: 1.0,
            by: AlignBy::Offset { seconds: 0.0 },
            asked: AlignBy::Auto,
            own_math,
            math_own: false,
            own_derived,
            derived_own: false,
        }
    }
    /// One captured with the main recording (`beside`): its lines as its own file has them, a voltage that is a digital
    /// signal's read as one.
    pub fn captured_with(doc: Document) -> Reference {
        let mut r = Reference::new(doc);
        (r.math_own, r.derived_own) = (true, true);
        crate::session::derive_own(&mut r);
        r
    }
    /// What its threshold lines are made by (`derived_own`): its own file's definitions, else the main one's.
    pub fn derived<'a>(&'a self, main: &'a Layout) -> &'a [crate::derived::Derived] {
        if self.derived_own {
            &self.own_derived
        } else {
            &main.derived
        }
    }
    /// One of its lines' name where it stands alone (`Layout::full_name`): a digital line made of a voltage says what
    /// it is ("CS digital").
    pub fn full_name(&self, key: &str, main: &Layout, lang: crate::text::Lang) -> String {
        match self.layout.made_by(key, self.derived(main)) {
            Some(from) => crate::layout::digital_of(self.layout.shown_name(from), lang),
            None => key.to_string(),
        }
    }
    /// The main recording's tick of reference tick t.
    pub fn to_main(&self, t: f64) -> f64 {
        self.offset + self.scale * t
    }
    /// The reference's tick of main tick t.
    pub fn to_ref(&self, t: f64) -> f64 {
        (t - self.offset) / self.scale
    }
    /// The reference's view of what a main view shows (the same pixels).
    pub fn viewport(&self, vp: &Viewport) -> Viewport {
        Viewport {
            t0: self.to_ref(vp.t0),
            tpp: vp.tpp / self.scale,
            width: vp.width,
        }
    }
    /// How its ticks map onto the main one's, as its file keeps it (`attach/alignment.json`'s `files`,
    /// wireskein-format §5.1.1; `main_hz`: the main's ticks a second).
    pub fn entry(&self, main_hz: f64) -> wireskein_io::j::J {
        let mut e = wireskein_io::j::J::dict();
        e.set("offset_ticks", self.offset);
        e.set("scale", self.scale);
        let clock = matches!(self.by, AlignBy::Clock | AlignBy::Wall);
        e.set("method", if clock { "clock" } else { "manual" });
        e.set("offset_us", self.offset / main_hz * 1e6);
        e
    }
    /// The reference's tick 0 on the main one's time, seconds (`main_hz`: the main's ticks a second).
    pub fn offset_s(&self, main_hz: f64) -> f64 {
        self.offset / main_hz
    }
    /// Aligned to `main` as asked (`Auto`: the first way both allow). An error leaves it as it was.
    pub fn align(&mut self, main: &Document, by: &AlignBy) -> Result<(), String> {
        let (offset, scale, got) = alignment(main, &self.doc, by)?;
        self.offset = offset;
        self.scale = scale;
        self.by = got;
        self.asked = by.clone();
        Ok(())
    }
}

/// main tick = offset + scale × reference tick, by `by`; and the way it was found.
pub fn alignment(main: &Document, r: &Document, by: &AlignBy) -> Result<(f64, f64, AlignBy), String> {
    let rate = main.tick_hz / r.tick_hz;
    let from_ns = |main_ns: i64, ref_ns: i64| (ref_ns - main_ns) as f64 * 1e-9 * main.tick_hz;
    match by {
        AlignBy::Auto => {
            for way in [AlignBy::File, AlignBy::Clock, AlignBy::Wall] {
                if let Ok(x) = alignment(main, r, &way) {
                    return Ok(x);
                }
            }
            if let Some((a, b)) = same_label(main, r) {
                return alignment(main, r, &AlignBy::Markers { main: a, reference: b });
            }
            Ok((0.0, rate, AlignBy::Offset { seconds: 0.0 }))
        }
        AlignBy::File => file_alignment(main, r).ok_or_else(|| "neither file holds an alignment to the other".into()),
        AlignBy::Clock => {
            let (a, b) = (main.part_info().start_ns, r.part_info().start_ns);
            let (Some(a), Some(b)) = (a, b) else {
                return Err("both need their tick 0 on the probe's clock (start_ns)".into());
            };
            match (boot_of(main), boot_of(r)) {
                (Some(x), Some(y)) if x == y => Ok((from_ns(a, b), rate, AlignBy::Clock)),
                _ => Err("not taken on the same probe clock (boot_id)".into()),
            }
        }
        AlignBy::Wall => {
            let (Some(a), Some(b)) = (main.wall_ns(), r.wall_ns()) else {
                return Err("both need the host's wall clock beside the probe's (meta.probe.clock unix_ns)".into());
            };
            Ok((from_ns(a, b), rate, AlignBy::Wall))
        }
        AlignBy::Markers { main: a, reference: b } => {
            let ma = main.markers.get(*a).ok_or("no such marker in the main recording")?;
            let mb = r.markers.get(*b).ok_or("no such marker in the reference")?;
            Ok((ma.t as f64 - rate * mb.t as f64, rate, by.clone()))
        }
        AlignBy::Offset { seconds } => {
            if !seconds.is_finite() {
                return Err("an offset in seconds".into());
            }
            Ok((seconds * main.tick_hz, rate, by.clone()))
        }
    }
}

/// The boot of a part's probe clock: the part's `boot_id`, else the probe's clock reading's.
fn boot_of(d: &Document) -> Option<serde_json::Value> {
    if let Some(b) = d.meta.get("boot_id") {
        return Some(b.clone());
    }
    let c = d.meta.get("probe")?.get("clock")?;
    ["before", "after"]
        .iter()
        .find_map(|k| c.get(*k).and_then(|r| r.get("boot_id")).cloned())
}

/// The first marker label both recordings have: their markers.
fn same_label(main: &Document, r: &Document) -> Option<(MarkerId, MarkerId)> {
    main.markers.iter().find_map(|a| {
        (!a.name.is_empty())
            .then(|| r.markers.iter().find(|b| b.name == a.name))
            .flatten()
            .map(|b| (a.id, b.id))
    })
}

/// An alignment either file holds to the other (`files`, matched by name and capture id): wireskein-format
/// §5.1.1 says a file's logic tick t is tick a + b × t of the file it names.
fn file_alignment(main: &Document, r: &Document) -> Option<(f64, f64, AlignBy)> {
    let of = |holder: &Document, named: &Document| -> Option<(f64, f64)> {
        let files = holder.alignment.as_ref()?;
        if files.get("format")?.as_str()? != "wireskein-alignment/1" {
            return None;
        }
        let e = files.get("files")?.get(named.title.as_str())?;
        let id = e.get("capture_id")?.as_str()?;
        (named.capture_id.as_deref() == Some(id)).then_some(())?;
        Some((e.get("offset_ticks")?.as_f64()?, e.get("scale")?.as_f64()?))
    };
    // the reference names the main: main = a + b ref
    if let Some((a, b)) = of(r, main) {
        return Some((a, b, AlignBy::File));
    }
    // the main names the reference: ref = a + b main, so main = (ref - a) / b
    let (a, b) = of(main, r)?;
    (b != 0.0).then(|| (-a / b, 1.0 / b, AlignBy::File))
}

/// The reference's lines and analog channels as the scene's lanes take them, in its layout's order; under each line
/// the annotation layers of the reference's claims read on it (its analysis, `Reference::doc`'s), then those of the
/// claims anchored on no line shown (as `Layout::lanes` puts the main recording's).
pub(crate) fn lanes(of: usize, r: &Reference) -> Vec<crate::layout::Lane> {
    use crate::layout::{ANN_H, Lane, LaneKind, RowKey, UNREAD_H};
    let claims = r.doc.analysis.as_ref().map(|a| &a.claims[..]).unwrap_or(&[]);
    let shown = |ci: usize| !r.layout.hidden_claims.contains(&ci);
    let ann_color = crate::layout::Rgba::rgb(0x90, 0x90, 0x90);
    let add_claim = |out: &mut Vec<Lane>, ci: usize| {
        let c = &claims[ci];
        for li in 0..c.layers.len().min(r.layout.ann_layers.max(1)) {
            out.push(Lane {
                kind: LaneKind::RefAnn {
                    of,
                    claim: ci,
                    layer: li,
                },
                height: ANN_H,
                label: format!("{} {}", c.protocol, c.layers[li].name),
                color: ann_color,
                tag: String::new(),
                thin: false,
                head: li == 0,
                row: String::new(),
                more: 0,
            });
        }
        if c.unread.as_ref().is_some_and(|u| !u.is_empty()) {
            out.push(Lane {
                kind: LaneKind::RefUnread { of, claim: ci },
                height: UNREAD_H,
                label: String::new(),
                color: ann_color,
                tag: String::new(),
                thin: false,
                head: false,
                row: String::new(),
                more: 0,
            });
        }
    };
    let mut out = vec![];
    let mut anchored = vec![false; claims.len()];
    for row in &r.layout.order {
        let RowKey::Channel(key) = row else { continue };
        let Some(st) = r.layout.style(key) else { continue };
        if st.hidden {
            continue;
        }
        let kind = if st.analog {
            r.doc
                .analog
                .iter()
                .position(|a| a.name == *key)
                .map(|line| LaneKind::RefAnalog { of, line })
        } else {
            r.doc.line_index(key).map(|line| LaneKind::RefDigital { of, line })
        };
        let Some(kind) = kind else { continue };
        let line = match kind {
            LaneKind::RefDigital { line, .. } => Some(line),
            _ => None,
        };
        out.push(Lane {
            kind,
            height: st.height,
            label: st.shown_name().into(),
            color: st.color,
            tag: match (line, r.doc.analysis.as_ref()) {
                (Some(_), Some(a)) => crate::lane_info::tag(&crate::lane_info::roles_of(a, key), st.shown_name()),
                _ => String::new(),
            },
            thin: false,
            head: false,
            row: String::new(),
            more: 0,
        });
        for (ci, c) in claims.iter().enumerate() {
            if line.is_some() && c.anchor.as_ref() == Some(key) {
                anchored[ci] = true;
                if shown(ci) {
                    add_claim(&mut out, ci);
                }
            }
        }
    }
    for (ci, a) in anchored.iter().enumerate() {
        if !a && shown(ci) {
            add_claim(&mut out, ci);
        }
    }
    out
}

/// The ticks of the reference that a main stretch [a, b) covers.
pub fn ref_span(r: &Reference, a: Tick, b: Tick) -> (Tick, Tick) {
    (r.to_ref(a as f64).round() as Tick, r.to_ref(b as f64).round() as Tick)
}

// ---------------------------------------------------------------------------------------------------------------
// the differences between the two

/// The default tolerance of the differences, in samples of the coarser of the two recordings' rates: an edge that
/// one recording has this much later than the other is the same edge.
pub const DIFF_TOLERANCE_SAMPLES: f64 = 3.0;
/// At most this many differences are kept (`Differences::truncated` past them).
pub const MAX_DIFFERENCES: usize = 100_000;
/// The changes a step of the differences' work reads (both recordings together).
pub const DIFF_STEP_EDGES: usize = 1 << 16;

/// A stretch where a line of the main recording and the reference's line paired with it (by default the one of the
/// same name) are at different levels for longer than the tolerance, after alignment: ticks [t0, t1) of the main recording.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Difference {
    /// the main recording's line's name
    pub name: String,
    /// the reference's line's name compared with it (the same name unless the user paired them otherwise:
    /// `Command::SetDiffPair`)
    #[serde(default)]
    pub ref_name: String,
    /// the main recording's line and the reference's (`Document::lines` indices)
    pub line: usize,
    pub ref_line: usize,
    pub t0: Tick,
    pub t1: Tick,
}

/// The differences of the main recording and the reference: their lines paired (by default those of the same name;
/// `Command::SetDiffPair` pairs others) compared level for level
/// where both were taken (`span`), on the main one's time. A stretch where they disagree for no longer than the
/// tolerance is not one (an edge a little earlier in one, a narrow glitch). Made from both recordings' changes as
/// they are: nothing is tuned to a protocol.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Differences {
    /// in time order (then by line)
    pub items: Vec<Difference>,
    /// how long a disagreement is let pass, in the main recording's ticks, and in seconds
    pub tolerance: f64,
    pub tolerance_s: f64,
    /// the names of the main recording's lines compared (in the main recording's order)
    pub lines: Vec<String>,
    /// the pairs compared: the main recording's line's name and the reference's (in the main recording's order)
    #[serde(default)]
    pub pairs: Vec<(String, String)>,
    /// the main recording's ticks both recordings hold (None: they do not overlap)
    pub span: Option<(Tick, Tick)>,
    /// more than `MAX_DIFFERENCES`: the rest not looked for
    pub truncated: bool,
}

impl Differences {
    /// The difference after (`forward`) or before main tick `t` (None: none). From `current` (the one shown), the
    /// next or previous in the list, so differences that start together are stepped through one by one.
    pub fn next_from(&self, t: f64, current: Option<usize>, forward: bool) -> Option<usize> {
        let mid = |d: &Difference| (d.t0 + d.t1) as f64 / 2.0;
        if let Some(i) = current.filter(|&i| i < self.items.len()) {
            return if forward {
                (i + 1 < self.items.len()).then_some(i + 1)
            } else {
                i.checked_sub(1)
            };
        }
        if forward {
            self.items.iter().position(|d| mid(d) > t)
        } else {
            self.items.iter().rposition(|d| mid(d) < t)
        }
    }
}

/// The tolerance of the differences by default: `DIFF_TOLERANCE_SAMPLES` of the coarser rate, in seconds.
pub fn default_tolerance_s(main: &Document, r: &Document) -> f64 {
    DIFF_TOLERANCE_SAMPLES / main.tick_hz.min(r.tick_hz).max(f64::MIN_POSITIVE)
}

/// The main recording's digital lines and the reference's of the same name: the pairs compared by default.
pub fn pairs_by_name(main: &Document, r: &Document) -> Vec<(usize, usize)> {
    main.lines
        .iter()
        .enumerate()
        .filter_map(|(i, l)| r.line_index(&l.name).map(|j| (i, j)))
        .collect()
}

/// A line of the main recording and the reference's line it is compared with (`Session::diff_pairs`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiffPair {
    /// the main recording's line: its name and index
    pub main: String,
    pub line: usize,
    /// the reference's line compared with it (None: not compared)
    pub reference: Option<String>,
    pub ref_line: Option<usize>,
    /// as by default (the line of the same name, or none when the reference has none), not set by the user
    pub by_name: bool,
}

/// A line's changes read in blocks, in order, with its level after each.
struct Stream {
    src: std::sync::Arc<dyn crate::digital::EdgeSource>,
    end: Tick,
    buf: Vec<Tick>,
    i: usize,
    /// the last change taken and how many changes at its tick were taken (a tick may hold several)
    last: Tick,
    at_last: usize,
    more: bool,
    level: u8,
}

impl Stream {
    /// The changes of `src` from `start` (from 0 when its level there is not known without reading) up to `end`.
    fn new(src: std::sync::Arc<dyn crate::digital::EdgeSource>, start: Tick, end: Tick) -> Stream {
        let start = start.max(0);
        let (start, level) = match src.level_before(start) {
            Some(l) => (start, l),
            None => (0, src.initial()),
        };
        Stream {
            src,
            end,
            buf: vec![],
            i: 0,
            last: start,
            at_last: 0,
            more: start < end,
            level,
        }
    }
    fn peek(&mut self) -> Option<Tick> {
        while self.i >= self.buf.len() {
            if !self.more {
                return None;
            }
            self.refill();
        }
        Some(self.buf[self.i])
    }
    fn refill(&mut self) {
        let mut cap = DIFF_STEP_EDGES / 2;
        loop {
            self.buf.clear();
            let whole = self.src.edges_in(self.last, self.end, cap, &mut self.buf);
            // the changes at the last tick already taken are read again: passed over
            let skip = self
                .buf
                .iter()
                .take(self.at_last)
                .take_while(|&&e| e == self.last)
                .count();
            if skip == self.buf.len() && !whole {
                cap *= 2; // more changes at one tick than a block holds
                continue;
            }
            self.i = skip;
            self.more = !whole;
            return;
        }
    }
    fn take(&mut self) {
        let e = self.buf[self.i];
        self.i += 1;
        self.level ^= 1;
        if e == self.last {
            self.at_last += 1;
        } else {
            self.last = e;
            self.at_last = 1;
        }
    }
}

/// Two lines compared.
struct Pair {
    name: String,
    ref_name: String,
    line: usize,
    ref_line: usize,
    main: Stream,
    rf: Stream,
    /// the disagreement open since (main ticks)
    since: Option<f64>,
}

/// The differences of the main recording and the reference found as a job (`job::JobKind::Compare`): a block of
/// changes a step, line after line; what it reads is shared (`Send`), as the other jobs'.
pub struct DiffWork {
    pairs: Vec<Pair>,
    k: usize,
    offset: f64,
    scale: f64,
    lo: f64,
    hi: f64,
    out: Differences,
}

impl DiffWork {
    /// The work of comparing `main` and the reference, `tolerance_s` seconds let pass (None: the default), their
    /// lines of the same name paired.
    pub fn new(main: &Document, r: &Reference, tolerance_s: Option<f64>) -> DiffWork {
        DiffWork::paired(main, r, tolerance_s, &pairs_by_name(main, &r.doc))
    }

    /// The same with the lines paired as given: (the main recording's line, the reference's), `Document::lines`
    /// indices, in the main recording's order (a pair naming no line is left out).
    pub fn paired(main: &Document, r: &Reference, tolerance_s: Option<f64>, given: &[(usize, usize)]) -> DiffWork {
        let tol_s = tolerance_s
            .filter(|t| t.is_finite() && *t >= 0.0)
            .unwrap_or_else(|| default_tolerance_s(main, &r.doc));
        let lo = r.to_main(0.0).max(0.0);
        let hi = r.to_main(r.doc.n_ticks as f64).min(main.n_ticks as f64);
        let span = (lo < hi).then(|| (lo.floor() as Tick, hi.ceil() as Tick));
        let mut pairs = vec![];
        let mut lines = vec![];
        let mut named = vec![];
        for &(i, j) in given {
            let (Some(l), Some(rl)) = (main.lines.get(i), r.doc.lines.get(j)) else {
                continue;
            };
            lines.push(l.name.clone());
            named.push((l.name.clone(), rl.name.clone()));
            if span.is_none() {
                continue;
            }
            // each read from a little before the span (its level there) to a little after
            let main = Stream::new(l.src.clone(), lo as Tick - 1, (hi.ceil() as Tick + 1).min(main.n_ticks));
            let rf = Stream::new(
                rl.src.clone(),
                r.to_ref(lo).floor() as Tick - 1,
                (r.to_ref(hi).ceil() as Tick + 1).min(r.doc.n_ticks),
            );
            // where each starts it is before the span: a disagreement from there is cut to the span
            let since = (main.level != rf.level).then_some(f64::NEG_INFINITY);
            pairs.push(Pair {
                name: l.name.clone(),
                ref_name: rl.name.clone(),
                line: i,
                ref_line: j,
                main,
                rf,
                since,
            });
        }
        DiffWork {
            pairs,
            k: 0,
            offset: r.offset,
            scale: r.scale,
            lo,
            hi,
            out: Differences {
                items: vec![],
                tolerance: tol_s * main.tick_hz,
                tolerance_s: tol_s,
                lines,
                pairs: named,
                span,
                truncated: false,
            },
        }
    }

    /// Up to `budget` changes read; false when it is done.
    pub fn step(&mut self, budget: usize) -> bool {
        let (lo, hi, tol) = (self.lo, self.hi, self.out.tolerance);
        let (offset, scale) = (self.offset, self.scale);
        let mut left = budget.max(1);
        let close = |a: f64, b: f64, p: &Pair, out: &mut Vec<Difference>| {
            let (a, b) = (a.max(lo), b.min(hi));
            if b - a > tol {
                out.push(Difference {
                    name: p.name.clone(),
                    ref_name: p.ref_name.clone(),
                    line: p.line,
                    ref_line: p.ref_line,
                    t0: a.floor() as Tick,
                    t1: b.ceil() as Tick,
                });
            }
        };
        while let Some(p) = self.pairs.get_mut(self.k) {
            let mut ended = false;
            while left > 0 {
                if self.out.items.len() >= MAX_DIFFERENCES {
                    self.out.truncated = true;
                    ended = true;
                    break;
                }
                let a = p.main.peek().map(|e| e as f64);
                let b = p.rf.peek().map(|e| offset + scale * e as f64);
                let t = match (a, b) {
                    (None, None) => {
                        ended = true;
                        break;
                    }
                    (Some(a), Some(b)) if a <= b => {
                        p.main.take();
                        a
                    }
                    (Some(a), None) => {
                        p.main.take();
                        a
                    }
                    (_, Some(b)) => {
                        p.rf.take();
                        b
                    }
                };
                left -= 1;
                if t >= hi {
                    ended = true;
                    break;
                }
                match (p.main.level != p.rf.level, p.since) {
                    (true, None) => p.since = Some(t),
                    (false, Some(s)) => {
                        p.since = None;
                        close(s, t, p, &mut self.out.items);
                    }
                    _ => {}
                }
            }
            if !ended {
                return true;
            }
            if let Some(s) = p.since.take()
                && !self.out.truncated
            {
                close(s, hi, p, &mut self.out.items);
            }
            self.k = if self.out.truncated {
                self.pairs.len()
            } else {
                self.k + 1
            };
        }
        self.out.items.sort_by_key(|x| (x.t0, x.line, x.t1));
        false
    }

    /// How far it is, 0 to 1.
    pub fn fraction(&self) -> f64 {
        let n = self.pairs.len();
        if n == 0 || self.k >= n {
            return 1.0;
        }
        let p = &self.pairs[self.k];
        let span = (self.hi - self.lo).max(1.0);
        let at = ((p.main.last as f64 - self.lo) / span).clamp(0.0, 1.0);
        (self.k as f64 + at) / n as f64
    }

    /// The differences found (all of them once `step` gave false).
    pub fn finish(self) -> Differences {
        self.out
    }

    /// Every difference at once (a test, a frontend that does not step it).
    pub fn run(mut self) -> Differences {
        while self.step(DIFF_STEP_EDGES) {}
        self.finish()
    }
}
