//! What a wave view draws in a frame: its lanes top to bottom (each with its shapes in the view's pixels), the
//! ruler, the markers, the cursors, the pointer, the selection and the trigger. A frontend paints these as they
//! are (rectangles, lines, text) with its own colours for the statuses; the lane colours come from the layout.
//!
//! Digital lines are read through tiles of 256 px at a power-of-two zoom ([`crate::tiles`]), kept in the session
//! while they stay in use, so panning and zooming inside an octave read nothing new; a tile not wholly summarised
//! yet is read every frame until it is.

use crate::analog::AnalogView;
use crate::ann::{AnnShape, Fit, Status};
use crate::callouts::CalloutId;
use crate::command::{Cursor, ViewId};
use crate::digital::{LineView, read_view};
use crate::document::Document;
use crate::layout::{Lane, LaneKind, Rgba, RowKey};
use crate::markers::MarkerId;
use crate::measure::{self, BusSeg};
use crate::session::Session;
use crate::shapes::{Seg, digital_segs};
use crate::tiles::{TILE_PX, placement, tile_viewport, tiles_for};
use crate::time::{RulerTick, ruler};
use crate::{Tick, Viewport};

/// An annotation laid out, with the text that fits.
#[derive(Clone, Debug, PartialEq)]
pub struct AnnBox {
    pub x0: f32,
    pub x1: f32,
    pub status: Status,
    /// the text that fits (None: a bare box; a merge of items gives its count)
    pub text: Option<String>,
    /// the item's row (None: a merge of `count` items)
    pub row: Option<usize>,
    pub count: u32,
    /// how many of its items read badly, by how (a merge's share of errors is drawn in their colours, as tall as
    /// their share: `Tally::shares(count)`)
    pub tally: crate::ann::Tally,
    pub hit: bool,
    pub selected: bool,
    /// an event at an instant (I2C's START, STOP): its x, drawn as a mark there (`mark_rects`), its text right of it
    /// (`text_span`); its box (x0, x1) the mark and the text, where the pointer finds it
    pub at: Option<f32>,
    /// the layer its item is of, where it is not the lane's own (a row of several layers, `rows`: an I2C bus's
    /// words and START / STOP on its transactions' lane); None: the lane's
    pub layer: Option<usize>,
}

impl AnnBox {
    /// The lane its item is of: `lane`, or its own layer's of the same claim (`layer`).
    pub fn lane_of(&self, lane: &LaneKind) -> LaneKind {
        match (lane, self.layer) {
            (LaneKind::Ann { claim, .. }, Some(layer)) => LaneKind::Ann { claim: *claim, layer },
            _ => lane.clone(),
        }
    }
    /// Where its text goes (x0, x1): right of an event's mark (left of it where its box begins before the mark:
    /// `rows::letters`), else the box.
    pub fn text_span(&self) -> (f32, f32) {
        match self.at {
            Some(x) if x - self.x0 > crate::ann::MARK_HALF + 0.5 => {
                (self.x0, x - crate::ann::MARK_HALF - crate::ann::MARK_GAP)
            }
            Some(x) => (x + crate::ann::MARK_HALF + crate::ann::MARK_GAP, self.x1),
            None => (self.x0, self.x1),
        }
    }
}

/// How much wider than `char_px` a character of an event's name may be drawn (`AnnBox::text_span`): a frontend's
/// font measures its digit `0`, a name is in capitals.
pub const MARK_TEXT_SLACK: f32 = 1.4;

/// An event's mark at x on a lane from y0 to y1 (`AnnBox::at`), as rectangles (x0, y0, x1, y1) a frontend fills in
/// the item's status colour: a line 2 px wide down the lane and a head of `ann::MARK_HALF` each side at its top
/// narrowing down (a pin), so an instant is found whatever the zoom.
pub fn mark_rects(x: f32, y0: f32, y1: f32) -> [(f32, f32, f32, f32); 4] {
    let h = crate::ann::MARK_HALF;
    [
        (x - 1.0, y0, x + 1.0, y1),
        (x - h, y0, x + h, y0 + 2.0),
        (x - h + 1.0, y0 + 2.0, x + h - 1.0, y0 + 4.0),
        (x - h + 2.0, y0 + 4.0, x + h - 2.0, y0 + 6.0),
    ]
}

/// The thresholds the digital lines made of analog line `name` change at (one where the two are the same).
fn cuts_of(derived: &[crate::derived::Derived], name: &str) -> Vec<f32> {
    let mut v: Vec<f32> = derived
        .iter()
        .filter(|d| d.from == name)
        .flat_map(|d| [d.low as f32, d.high as f32])
        .collect();
    v.sort_by(f32::total_cmp);
    v.dedup();
    v
}

/// What a lane draws.
#[derive(Clone, Debug, PartialEq)]
pub enum LaneContent {
    Digital(Vec<Seg>),
    Analog {
        view: AnalogView,
        min: f32,
        max: f32,
        unit: String,
        /// the thresholds the digital line made of it changes at, on its values as shown
        cuts: Vec<f32>,
    },
    /// a bus's value stretches and their text in its radix (None where too many changes)
    Bus(Vec<(BusSeg, Option<String>)>),
    Ann(Vec<AnnBox>),
    Unread(Vec<(f32, f32)>),
    Group {
        collapsed: bool,
    },
    /// a hidden channel's thin lane (`Lane::thin`): nothing of its data, a hairline where its waveform would be
    Thin,
}

/// A lane of the scene: where it is (y from the top of the lanes) and what it draws.
#[derive(Clone, Debug, PartialEq)]
pub struct LaneScene {
    pub lane: Lane,
    pub y: f32,
    pub content: LaneContent,
}

/// A marker in view.
#[derive(Clone, Debug, PartialEq)]
pub struct MarkerShape {
    pub id: MarkerId,
    pub x0: f32,
    /// a span's end (= x0 for a point)
    pub x1: f32,
    pub name: String,
    pub color: Option<Rgba>,
    /// the time base's zero
    pub zero: bool,
    /// its name as written (`name_markers`: "(t=0)" after it where it is the zero, cut where the next one's starts;
    /// empty: no room for it) and where that starts
    pub label: String,
    pub label_x: f32,
    /// the lanes of the channel it is on, from the lanes' top (`Marker::line`): framed there alone; empty: over every
    /// lane (of none, or of a channel not shown)
    pub spans: Vec<(f32, f32)>,
}

/// The names of the markers as written: each from its line, one that began before the view from the view's left
/// edge, up to where the next one's starts (cut with "…"; none where there is no room), so that none is written over
/// another. `char_px`: a character's width in the items' text, which is as large.
fn name_markers(v: &mut [MarkerShape], char_px: f32) {
    let size = (char_px / 0.61).clamp(8.0, 40.0);
    let mut order: Vec<usize> = (0..v.len()).collect();
    for m in v.iter_mut() {
        m.label_x = m.x0.max(0.0);
    }
    order.sort_by(|&a, &b| {
        (v[a].label_x, v[a].x0)
            .partial_cmp(&(v[b].label_x, v[b].x0))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    for (k, &i) in order.iter().enumerate() {
        let next = order.get(k + 1).map_or(f32::INFINITY, |&j| v[j].label_x);
        let m = &mut v[i];
        // (one that began before the view: not past its end)
        let end = if m.x0 < 0.0 { next.min(m.x1) } else { next };
        let name = if m.zero {
            format!("{} (t=0)", m.name)
        } else {
            m.name.clone()
        };
        m.label = crate::paint::fit_text(&name, size, end - m.label_x - 4.0).unwrap_or_default();
    }
}

/// The ruler's numbers that a marker's name is written over, wholly or in part, are left out: what is left of one
/// beside the name would say another time ("s" of "635.0 µs"). Their ticks stay.
fn clear_under_names(ruler: &mut [RulerTick], markers: &[MarkerShape], char_px: f32) {
    let size = (char_px / 0.61).clamp(8.0, 40.0);
    // (as both are written: the name a pixel from its line on a ground 2 px wider, the number 3 px from its tick)
    let names: Vec<(f32, f32)> = markers
        .iter()
        .filter(|m| !m.label.is_empty())
        .map(|m| (m.label_x - 1.0, m.label_x + 3.0 + crate::paint::text_w(&m.label, size)))
        .collect();
    for t in ruler.iter_mut().filter(|t| t.major) {
        let a = t.x + 3.0;
        let b = a + crate::paint::text_w(&t.label, -size * 10.5 / 11.0);
        if names.iter().any(|&(x0, x1)| x0 < b && x1 > a) {
            t.label.clear();
        }
    }
}

/// A callout in view: its arrow's tip (x from the plot's left, y from the lanes' top, as a lane's `y`) and its box
/// ([x0, y0, x1, y1] in the same pixels, `callouts::box_of` at the scene's `char_px`).
#[derive(Clone, Debug, PartialEq)]
pub struct CalloutShape {
    pub id: CalloutId,
    pub tip: (f32, f32),
    pub bx: [f32; 4],
    pub text: String,
    /// its text as drawn in the box (`callouts::text_lines`: wrapped to a width made), at the scene's `char_px`
    pub lines: Vec<String>,
    pub char_px: f32,
    pub color: Option<Rgba>,
    /// the tip is on its line (false: on the time axis, the line not shown)
    pub on_line: bool,
    /// a range's ends (x from the plot's left; the tip at its middle): drawn as a band on its line's lane (on the
    /// time axis: along the lanes' top)
    pub span: Option<(f32, f32)>,
    /// its line's lane's top and height (on the time axis: none), for the band
    pub lane: Option<(f32, f32)>,
    /// its other arrows (`Callout::more`), in order
    pub more: Vec<ArrowShape>,
}

/// Another arrow of a callout in view: its tip, whether on its line, a range's ends and its lane (as
/// `CalloutShape`'s).
#[derive(Clone, Debug, PartialEq)]
pub struct ArrowShape {
    pub tip: (f32, f32),
    /// its own colour (None: the callout's)
    pub color: Option<Rgba>,
    pub on_line: bool,
    pub span: Option<(f32, f32)>,
    pub lane: Option<(f32, f32)>,
}

/// What of a callout the pointer is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CalloutPart {
    Box,
    Tip,
    /// another arrow's tip (`CalloutShape::more`'s index)
    More(usize),
    /// the box's lower right corner: a drag makes the box larger or smaller
    Corner,
}

/// How near the box's lower right corner the pointer takes it (pixels).
pub const CORNER_PX: f32 = 6.0;

/// How near the arrow's tip the pointer takes it (pixels).
pub const TIP_PX: f32 = 7.0;

/// A section of the test run open, on this recording, in view.
#[derive(Clone, Debug, PartialEq)]
pub struct SectionShape {
    /// its index in `RunView::sections` (`Command::ShowSection`)
    pub index: usize,
    pub x0: f32,
    pub x1: f32,
    pub path: String,
    pub status: crate::run::RunStatus,
    /// what more there is to say of it (`RunSection::why`: a verdict's checks one a line, or why no capture holds it)
    pub detail: String,
}

impl SectionShape {
    /// The text of its tip: its path and status, then its detail.
    pub fn tip(&self, lang: crate::text::Lang) -> String {
        let head = format!("{} · {}", self.path, crate::text::tr(self.status.text_key(), lang));
        if self.detail.is_empty() {
            head
        } else {
            format!("{head}\n{}", self.detail)
        }
    }
}

/// The item chosen as the wave view shows it: its time across the lanes, and its row framed.
#[derive(Clone, Debug, PartialEq)]
pub struct ChosenShape {
    /// its time, in pixels, no narrower than 2
    pub x0: f32,
    pub x1: f32,
    /// the lanes (of `Scene::lanes`) to frame it in: its row, where no box of it is drawn there. The zoom has a
    /// transaction as its words, a word in its transaction's box or in a merge of many: what is chosen is seen all
    /// the same.
    pub lanes: Vec<usize>,
}

/// What a wave view draws.
#[derive(Clone, Debug, PartialEq)]
pub struct Scene {
    pub view: ViewId,
    pub viewport: Viewport,
    pub lanes: Vec<LaneScene>,
    /// the lanes' height together
    pub height: f32,
    pub ruler: Vec<RulerTick>,
    pub markers: Vec<MarkerShape>,
    pub cursors: Vec<(Cursor, f32)>,
    pub hover: Option<f32>,
    pub selection: Option<(f32, f32)>,
    /// the item chosen, while it is in view
    pub chosen: Option<ChosenShape>,
    pub trigger: Option<f32>,
    /// the summaries' progress (the right of the view may still be drawn "not summarised")
    pub summary_progress: f64,
    /// the test run's sections on this recording in view, as bands along the time axis
    pub sections: Vec<SectionShape>,
    /// the reference recording's markers in view, on the main one's time (read only: a frontend draws them in a
    /// colour of their own and does not move them)
    pub ref_markers: Vec<MarkerShape>,
    /// the tools' findings in view as bands along the time axis (`bands`; a row a kind)
    pub bands: Vec<crate::bands::BandShape>,
    /// where a line's glitch filter hid pulses: (the lane's index in `lanes`, x0, x1), at least a pixel wide, merged
    /// where they touch; none for a line with more than `HIDDEN_MAX` changes in view (drawn as it is filtered then)
    pub hidden: Vec<(usize, f32, f32)>,
    /// where the readings took their bits, as marks on their clocks' lanes (`reads`): only where each has room, and
    /// none when they are turned off (`Layout::read_marks_off`)
    pub reads: Vec<crate::reads::ReadMarks>,
    /// what was read there, a 0 or a 1 on each data line's lane (`reads::bits_in`)
    pub bits: Vec<crate::reads::BitMarks>,
    /// what the analysis found worth a look, each a frame around its lanes (`findings`); none when they are turned off
    /// (`Layout::findings_off`)
    pub findings: Vec<crate::findings::FindingShape>,
    /// a ring capture running: the stretch it would keep if stopped now (x0, x1; `Session::ring_kept`), drawn over
    /// the growing waveform so the part before it shows as what goes
    pub ring_kept: Option<(f32, f32)>,
    /// the callouts whose tip or box is in view, in the order they were made (the last on top)
    pub callouts: Vec<CalloutShape>,
}

/// What of a view's lanes is above and below what it shows (`Session::lanes_more`).
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct LanesMore {
    /// lanes out of sight above, below
    pub above: usize,
    pub below: usize,
    /// "▲ 3 more", "▼ 12 more" (empty: none): written side by side beside the ruler, where the labels' column has
    /// no lane (over a lane it hid its name); a press scrolls by `page` (`Command::ScrollLanes`)
    pub above_text: String,
    pub below_text: String,
    /// "▲ 3", "▼ 12": where the column has no room for the two in words
    pub above_short: String,
    pub below_short: String,
    /// as read out: "12 more lanes below: show them"
    pub above_said: String,
    pub below_said: String,
    /// the pixels a press scrolls: a view's height less a little, so a lane seen before is still there
    pub page: f32,
    /// where the view is among all its lanes, as fractions (top, bottom) of the whole: a scroll bar's thumb.
    /// None: all fit, no bar
    pub thumb: Option<(f32, f32)>,
}

/// The item of an annotation lane under the pointer at x (the plot's pixels): the box x is in, else the nearest
/// within `NEAR_PX` (an event at an instant is a box of a pixel).
pub fn ann_box_at(boxes: &[AnnBox], x: f32) -> Option<&AnnBox> {
    let dist = |b: &AnnBox| {
        let x1 = b.x1.max(b.x0 + 1.0);
        if x < b.x0 {
            b.x0 - x
        } else if x > x1 {
            x - x1
        } else {
            0.0
        }
    };
    boxes
        .iter()
        .filter(|b| dist(b) <= NEAR_PX)
        .min_by(|a, b| dist(a).total_cmp(&dist(b)))
}

/// How far from an item the pointer still shows it (`ann_box_at`).
pub const NEAR_PX: f32 = 3.0;

/// Where the time under the pointer is written: in the ruler's strip on a box of its own, never over the lanes
/// (the waves under it stay in sight); its box's left edge in the plot's pixels: right of the pointer's line at
/// `x`, or left of it where a box `text_w` wide would pass the plot's right end (`plot_w`).
pub fn pointer_time_x(x: f32, text_w: f32, plot_w: f32) -> f32 {
    let right = x + POINTER_TIME_GAP;
    if right + text_w + 2.0 > plot_w {
        (x - POINTER_TIME_GAP - text_w).max(0.0)
    } else {
        right
    }
}

/// The pixels between the pointer's line and the time written beside it (`pointer_time_x`).
pub const POINTER_TIME_GAP: f32 = 4.0;

/// The callout of `callouts` (a scene's, as drawn) under the pointer at (x, y) (x from the plot's left, y from the
/// lanes' top as the scene's): its tip (within `TIP_PX`) first, then its box; the one on top first.
pub fn callout_at(callouts: &[CalloutShape], x: f32, y: f32) -> Option<(CalloutId, CalloutPart)> {
    let near_at = |p: (f32, f32)| (p.0 - x).hypot(p.1 - y) <= TIP_PX;
    let near = |c: &CalloutShape| near_at(c.tip);
    let inside = |c: &CalloutShape| c.bx[0] <= x && x <= c.bx[2] && c.bx[1] <= y && y <= c.bx[3];
    let corner = |c: &CalloutShape| (c.bx[2] - x).abs() <= CORNER_PX && (c.bx[3] - y).abs() <= CORNER_PX;
    callouts
        .iter()
        .rev()
        .find_map(|c| near(c).then_some((c.id, CalloutPart::Tip)))
        .or_else(|| {
            callouts.iter().rev().find_map(|c| {
                let k = c.more.iter().position(|m| near_at(m.tip))?;
                Some((c.id, CalloutPart::More(k)))
            })
        })
        .or_else(|| {
            callouts
                .iter()
                .rev()
                .find_map(|c| corner(c).then_some((c.id, CalloutPart::Corner)))
        })
        .or_else(|| {
            callouts
                .iter()
                .rev()
                .find_map(|c| inside(c).then_some((c.id, CalloutPart::Box)))
        })
}

/// The commands that make callout `now`'s box reach (x, y) with its lower right corner (in the scene's pixels, as
/// `callout_at`'s), its upper left corner where it is: its size (at least `callouts::MIN_W` × `MIN_H`; narrower than
/// its text, the text wrapped to it, and never shorter than the wrapped text, as `box_of` draws it) and its place
/// from the tip (the box's middle as `box_of` draws it at that size).
pub fn resize_callout(now: &CalloutShape, at: (f32, f32)) -> Vec<crate::command::Command> {
    use crate::callouts::{MIN_H, MIN_W};
    let w = (at.0 - now.bx[0]).max(MIN_W);
    let h = (at.1 - now.bx[1]).max(MIN_H);
    // the box as drawn at that size: as tall as its text wrapped to the width where that is taller
    let b = crate::callouts::box_of((0.0, 0.0), 0.0, 0.0, &now.text, now.char_px, Some((w, h)));
    let (cx, cy) = (now.bx[0] + (b[2] - b[0]) / 2.0, now.bx[1] + (b[3] - b[1]) / 2.0);
    vec![
        crate::command::Command::ResizeCallout {
            id: now.id,
            size: Some((w, h)),
        },
        crate::command::Command::MoveCallout {
            id: now.id,
            dx: cx - now.tip.0,
            dy: cy - now.tip.1,
        },
    ]
}

/// The most changes of a line in view whose hidden pulses are marked.
pub const HIDDEN_MAX: usize = 1 << 16;

/// Where line `line`'s glitch filter of `glitch` ticks hid pulses in view `vp`: its changes not drawn, those within
/// the width of each other one stretch; in pixels, at least 1 wide, merged where they touch. None past `HIDDEN_MAX`.
fn hidden_spans(s: &mut Session, doc: &Document, line: usize, vp: &Viewport, glitch: Tick) -> Vec<(f32, f32)> {
    let (t0, t1) = (
        vp.t0.floor().max(0.0) as Tick,
        (vp.t1().ceil() as Tick + 1).min(doc.n_ticks),
    );
    if t1 <= t0 {
        return vec![];
    }
    let mut all = vec![];
    if !doc.lines[line].src.edges_in(t0, t1, HIDDEN_MAX, &mut all) {
        return vec![];
    }
    let kept_line = s.glitch_line(doc, line, glitch);
    let mut kept = vec![];
    kept_line.src.edges_in(t0, t1, usize::MAX, &mut kept);
    // the changes drawn are some of the line's own (`digital::deglitch`): the rest were hidden
    let mut hid: Vec<(Tick, Tick)> = vec![];
    let mut k = 0;
    for &e in &all {
        while k < kept.len() && kept[k] < e {
            k += 1;
        }
        if kept.get(k) == Some(&e) {
            continue;
        }
        match hid.last_mut() {
            Some(h) if e - h.1 < glitch => h.1 = e,
            _ => hid.push((e, e)),
        }
    }
    let mut out: Vec<(f32, f32)> = vec![];
    for (a, b) in hid {
        let x0 = vp.x_of(a as f64).clamp(0.0, vp.width);
        let x1 = vp.x_of(b as f64).clamp(0.0, vp.width).max(x0 + 1.0);
        match out.last_mut() {
            Some(l) if x0 <= l.1 + 1.0 => l.1 = l.1.max(x1),
            _ => out.push((x0, x1)),
        }
    }
    out
}

/// The shapes of line `line` in view `vp`, through the tiles (cached while whole).
/// `glitch`: the line's glitch filter in ticks (0: none; `Session::glitch_ticks`), its pulses shorter left out.
fn digital_lane(s: &mut Session, doc_gen: u64, line: usize, vp: &Viewport, doc: &Document, glitch: Tick) -> Vec<Seg> {
    let filtered = (glitch > 1).then(|| s.glitch_line(doc, line, glitch));
    let l = filtered.as_deref().unwrap_or(&doc.lines[line]);
    let lod = l.lod();
    let mut out = vec![];
    for k in tiles_for(vp, doc.n_ticks) {
        let tv = tile_viewport(k);
        let make = || {
            let mut lv = LineView::default();
            read_view(l.src.as_ref(), &lod, &tv, TILE_PX as usize, &mut lv);
            let mut segs = vec![];
            digital_segs(&lv, &tv, &mut segs);
            segs
        };
        let whole = tv.t1() <= lod.built_until as f64 || lod.built_until >= doc.n_ticks;
        let fresh;
        let segs: &Vec<Seg> = if whole {
            s.tiles.get_or_make((doc_gen, line), k, make)
        } else {
            fresh = make();
            &fresh
        };
        let (off, scale) = placement(k, vp);
        let (lo, hi) = (0.0f32, vp.width);
        let cl = |x: f32| (off + x * scale).clamp(lo, hi);
        for seg in segs {
            let placed = match *seg {
                Seg::Run { x0, x1, high } => Seg::Run {
                    x0: cl(x0),
                    x1: cl(x1),
                    high,
                },
                Seg::Edge { x } => {
                    let xv = off + x * scale;
                    if !(lo..=hi).contains(&xv) {
                        continue;
                    }
                    Seg::Edge { x: xv }
                }
                Seg::Busy { x0, x1, density } => Seg::Busy {
                    x0: cl(x0),
                    x1: cl(x1),
                    density,
                },
                Seg::Unknown { x0, x1 } => Seg::Unknown { x0: cl(x0), x1: cl(x1) },
            };
            match (placed, out.last_mut()) {
                (Seg::Run { x0, x1, .. } | Seg::Busy { x0, x1, .. } | Seg::Unknown { x0, x1 }, _) if x1 <= x0 => {}
                // a run or block across a tile's edge: one shape
                (Seg::Run { x0, x1, high }, Some(Seg::Run { x1: px1, high: ph, .. })) if *ph == high && *px1 == x0 => {
                    *px1 = x1
                }
                (
                    Seg::Busy { x0, x1, density },
                    Some(Seg::Busy {
                        x1: px1, density: pd, ..
                    }),
                ) if *pd == density && *px1 == x0 => *px1 = x1,
                (p, _) => out.push(p),
            }
        }
    }
    out
}

impl Session {
    /// The scene of wave view `view` (None without a recording); `char_px`: the width of a character of the
    /// annotation font, to tell which text fits.
    pub fn scene(&mut self, view: ViewId, char_px: f32) -> Option<Scene> {
        let axis = self.axis();
        let doc = self.doc.take()?;
        let out = self.scene_of(&doc, axis, view, char_px);
        self.doc = Some(doc);
        let mut out = out?;
        // the reference's lanes under the main one's, on the main one's time
        if let Some(r) = self.reference.take() {
            self.reference_lanes(&r, &mut out, char_px);
            self.reference = Some(r);
        }
        self.tiles.sweep(2);
        let vp = out.viewport;
        let n = self.doc.as_ref().map(|d| d.n_ticks).unwrap_or(0);
        out.sections = self
            .run_sections()
            .into_iter()
            .filter_map(|(index, s)| {
                let (a, b) = s.window.unwrap_or((0, n));
                let (x0, x1) = (vp.x_of(a as f64), vp.x_of(b as f64));
                (x1 >= 0.0 && x0 <= vp.width).then(|| SectionShape {
                    index,
                    x0,
                    x1,
                    path: s.path.clone(),
                    status: s.status,
                    detail: s.why.clone(),
                })
            })
            .collect();
        out.bands = self.bands_in(&vp);
        out.ring_kept = self.ring_kept().map(|(a, b)| (vp.x_of(a as f64), vp.x_of(b as f64)));
        Some(out)
    }

    fn scene_of(&mut self, doc: &Document, axis: crate::time::TimeAxis, view: ViewId, char_px: f32) -> Option<Scene> {
        let vp = self.view_by(view)?.vp;
        let mut lanes = self.layout.lanes(doc);
        crate::lane_info::label_lanes(
            &mut lanes,
            doc.analysis.as_ref(),
            None,
            (Some(doc.tick_hz), None),
            &self.layout,
            self.lang,
        );
        crate::lane_info::label_made(&mut lanes, doc, &self.layout, self.lang);
        let mut out = vec![];
        let mut hidden = vec![];
        let mut y = 0.0;
        let doc_gen = doc.generation;
        for lane in lanes {
            let h = lane.height;
            let content = match &lane.kind {
                // a hidden channel's thin lane: its name alone
                _ if lane.thin => LaneContent::Thin,
                LaneKind::Digital(i) => {
                    let g = self.glitch_ticks(doc, *i);
                    if g > 1 {
                        let li = out.len();
                        hidden.extend(hidden_spans(self, doc, *i, &vp, g).into_iter().map(|(a, b)| (li, a, b)));
                    }
                    LaneContent::Digital(digital_lane(self, doc_gen, *i, &vp, doc, g))
                }
                LaneKind::Analog(i) => {
                    let a = &doc.analog[*i];
                    // its vertical scale as set, else its data's
                    let (min, max) = match self.layout.style(&a.name).and_then(|c| c.range) {
                        Some([lo, hi]) => (lo as f32, hi as f32),
                        None => a.scale(),
                    };
                    LaneContent::Analog {
                        view: a.read_view(&vp),
                        min,
                        max,
                        unit: a.unit.clone(),
                        cuts: cuts_of(&self.layout.derived, &a.name),
                    }
                }
                LaneKind::Bus(id) => {
                    let Some(b) = self.layout.bus(*id) else { continue };
                    let idx: Vec<usize> = b.lines.iter().filter_map(|n| doc.line_index(n)).collect();
                    let bits = idx.len() as u32;
                    let segs = measure::bus_view(doc, &idx, &vp);
                    let radix = b.radix;
                    LaneContent::Bus(
                        segs.into_iter()
                            .map(|s| {
                                let t = s.value.map(|v| radix.format(v, bits));
                                let fits = t
                                    .as_ref()
                                    .filter(|t| t.chars().count() as f32 * char_px <= s.x1 - s.x0 - 4.0)
                                    .cloned();
                                (s, fits)
                            })
                            .collect(),
                    )
                }
                LaneKind::Group(id) => LaneContent::Group {
                    collapsed: self.layout.groups.iter().any(|g| g.id == *id && g.collapsed),
                },
                LaneKind::Ann { claim, layer } => {
                    let Some(l) = doc.analysis.as_ref().and_then(|a| a.layer(*claim, *layer)) else {
                        continue;
                    };
                    let (search, item) = (&self.search, self.item);
                    let mark = |layer: usize, i: usize| {
                        (
                            search.is_hit(*claim, layer, i),
                            item.is_some_and(|it| (it.claim, it.layer, it.row) == (*claim, layer, i)),
                        )
                    };
                    // a row of several layers: an I2C bus's transactions, words and START / STOP, as the zoom has room
                    let c = doc.analysis.as_ref().and_then(|a| a.claims.get(*claim));
                    match c.and_then(|c| Some((c, crate::rows::merge_at(c, *layer)?))) {
                        Some((c, m)) => crate::rows::merged_content(c, m, &vp, char_px, mark),
                        None => ann_content(l, &vp, char_px, |i| mark(*layer, i)),
                    }
                }
                // the reference's lanes are put under these by `reference_lanes`
                LaneKind::RefHeader
                | LaneKind::RefDigital(_)
                | LaneKind::RefAnalog(_)
                | LaneKind::RefAnn { .. }
                | LaneKind::RefUnread { .. } => continue,
                LaneKind::Unread { claim } => {
                    let Some(u) = doc
                        .analysis
                        .as_ref()
                        .and_then(|a| a.claims.get(*claim))
                        .and_then(|c| c.unread.as_ref())
                    else {
                        continue;
                    };
                    unread_content(u, &vp, char_px)
                }
            };
            out.push(LaneScene { lane, y, content });
            y += h;
        }
        let x = |t: Tick| vp.x_of(t as f64);
        let x_f = |t: f64| vp.x_of(t);
        let inside = |a: f32, b: f32| b >= 0.0 && a <= vp.width;
        let zero = match self.time_base {
            crate::time::TimeBase::Marker(id) => Some(id),
            _ => None,
        };
        let mut markers: Vec<MarkerShape> = doc
            .markers
            .iter()
            // (the recording is out of the session while its scene is made: its own bounds)
            .filter(|m| crate::range::drawn_in(m, doc.bounds(), self.markers_hidden))
            .filter_map(|m| {
                let (a, b) = m.range();
                let (x0, x1) = (x(a), x(b));
                inside(x0, x1).then(|| MarkerShape {
                    id: m.id,
                    x0,
                    x1,
                    name: m.name.clone(),
                    color: m.color,
                    zero: zero == Some(m.id),
                    label: String::new(),
                    label_x: 0.0,
                    spans: match &m.line {
                        Some(l) => crate::findings::line_spans(l, doc, &self.layout, &out),
                        None => vec![],
                    },
                })
            })
            .collect();
        name_markers(&mut markers, char_px);
        // the callouts: the tip on its line's lane (its middle), else on the lanes' top
        let lane_y = |name: &str| {
            out.iter().find_map(|l: &LaneScene| {
                let n = match l.lane.kind {
                    LaneKind::Digital(i) => &doc.lines.get(i)?.name,
                    LaneKind::Analog(i) => &doc.analog.get(i)?.name,
                    _ => return None,
                };
                (n == name).then_some((l.y, l.lane.height))
            })
        };
        let callouts = doc
            .callouts
            .iter()
            .filter_map(|c| {
                let lane = c.line.as_deref().and_then(lane_y);
                let tip = (x_f(c.tip_t()), lane.map(|(y, h)| y + h / 2.0).unwrap_or(0.0));
                let span = c.end.map(|e| (x(c.t), x(e)));
                let bx = crate::callouts::box_of(tip, c.dx, c.dy, &c.text, char_px, c.size);
                let more: Vec<ArrowShape> = c
                    .more
                    .iter()
                    .map(|m| {
                        let lane = m.line.as_deref().and_then(lane_y);
                        ArrowShape {
                            tip: (x_f(m.tip_t()), lane.map(|(y, h)| y + h / 2.0).unwrap_or(0.0)),
                            color: m.color,
                            on_line: lane.is_some(),
                            span: m.end.map(|e| (x(m.t), x(e))),
                            lane,
                        }
                    })
                    .collect();
                let seen = inside(tip.0, tip.0)
                    || inside(bx[0], bx[2])
                    || span.is_some_and(|(a, b)| inside(a, b))
                    || more
                        .iter()
                        .any(|m| inside(m.tip.0, m.tip.0) || m.span.is_some_and(|(a, b)| inside(a, b)));
                seen.then(|| CalloutShape {
                    id: c.id,
                    tip,
                    bx,
                    text: c.text.clone(),
                    lines: crate::callouts::text_lines(&c.text, char_px, c.size),
                    char_px,
                    color: c.color,
                    on_line: lane.is_some(),
                    span,
                    lane,
                    more,
                })
            })
            .collect();
        let cursors = [Cursor::A, Cursor::B]
            .into_iter()
            .filter_map(|c| self.cursors[c as usize].map(|t| (c, x(t))))
            .filter(|(_, px)| inside(*px, *px))
            .collect();
        let (reads, bits) = match doc.analysis.as_ref() {
            Some(a) if !self.layout.read_marks_off => {
                let hidden = &self.layout.hidden_claims;
                (
                    crate::reads::marks_in(doc, &a.claims, hidden, &out, &vp, self.lang),
                    crate::reads::bits_in(doc, &a.claims, &self.layout, &out, &vp, self.lang),
                )
            }
            _ => (vec![], vec![]),
        };
        let findings = if self.layout.findings_off {
            vec![]
        } else {
            crate::findings::shapes_in(doc, &self.layout, &out, &vp, self.lang, self.item)
        };
        // (a finding chosen is its own frame, on its lanes alone)
        let chosen = self
            .chosen_shape(doc, &vp, &out)
            .filter(|_| !findings.iter().any(|f| f.current));
        let mut ruler = ruler(&vp, &axis, 90.0);
        clear_under_names(&mut ruler, &markers, char_px);
        Some(Scene {
            view,
            chosen,
            viewport: vp,
            reads,
            bits,
            findings,
            height: y,
            lanes: out,
            ruler,
            markers,
            cursors,
            hover: self.hover.map(|h| vp.x_of(h.0)).filter(|px| inside(*px, *px)),
            selection: self
                .selection
                .map(|(a, b)| (x(a), x(b)))
                .filter(|(a, b)| inside(*a, *b)),
            trigger: doc.part_info().trigger_tick.map(x).filter(|px| inside(*px, *px)),
            summary_progress: doc.summary_progress(),
            sections: vec![],
            bands: vec![],
            ref_markers: vec![],
            hidden,
            ring_kept: None,
            callouts,
        })
    }

    /// The item chosen in view `vp`, whose lanes are `lanes`.
    fn chosen_shape(&self, doc: &crate::Document, vp: &Viewport, lanes: &[LaneScene]) -> Option<ChosenShape> {
        let it = self.item?;
        let a = doc.analysis.as_ref()?;
        let c = a.claims.get(it.claim)?;
        let l = c.layers.get(it.layer)?;
        let t = *(it.row < l.len()).then(|| l.track.item(it.row))?;
        let (x0, x1) = (vp.x_of(t.s as f64), vp.x_of(t.e as f64));
        if x1 < 0.0 || x0 > vp.width {
            return None;
        }
        let x1 = x1.max(x0 + 2.0);
        // its own row, or the one that shows its layer among others; a layer with no row of its own (a bus's
        // frames): the bus's rows of several layers
        let of = |own: bool| -> Vec<usize> {
            let is = |k: &LaneKind| match k {
                LaneKind::Ann { claim, layer } if *claim == it.claim => match crate::rows::merge_at(c, *layer) {
                    Some(m) => !own || m.has(it.layer) || m.over == it.layer,
                    None => *layer == it.layer,
                },
                _ => false,
            };
            (0..lanes.len()).filter(|&i| is(&lanes[i].lane.kind)).collect()
        };
        let mut rows = of(true);
        if rows.is_empty() {
            rows = of(false);
        }
        rows.retain(|&i| match &lanes[i].content {
            LaneContent::Ann(bs) => !bs.iter().any(|b| b.selected),
            _ => true,
        });
        Some(ChosenShape { x0, x1, lanes: rows })
    }

    /// The reference's header (its title, how it is aligned, where its tick 0 falls), in the session's language.
    fn reference_header(&self) -> Option<Lane> {
        let r = self.reference.as_ref()?;
        Some(header_of(r, self.lang, self.doc.as_ref().map(|d| d.tick_hz)))
    }

    /// Every lane of a view top to bottom: the main recording's, then the reference's header and lines.
    pub fn lanes(&self) -> Vec<Lane> {
        let Some(doc) = self.doc.as_ref() else { return vec![] };
        let mut v = self.layout.lanes(doc);
        if let (Some(h), Some(r)) = (self.reference_header(), &self.reference) {
            v.push(h);
            v.extend(crate::compare::lanes(r));
        }
        if let Some(r) = &self.reference {
            crate::lane_info::label_made_ref(&mut v, r, &self.layout, self.lang);
        }
        let r = self.reference.as_ref().map(|r| &r.doc);
        let hz = (Some(doc.tick_hz), r.map(|d| d.tick_hz));
        let r = r.and_then(|d| d.analysis.as_ref());
        crate::lane_info::label_lanes(&mut v, doc.analysis.as_ref(), r, hz, &self.layout, self.lang);
        crate::lane_info::label_made(&mut v, doc, &self.layout, self.lang);
        v
    }

    /// The reference's lanes put under the scene's (its lines read at the reference's view of the same pixels).
    fn reference_lanes(&mut self, r: &crate::compare::Reference, out: &mut Scene, char_px: f32) {
        let rvp = r.viewport(&out.viewport);
        let mut y = out.height;
        let header = header_of(r, self.lang, self.doc.as_ref().map(|d| d.tick_hz));
        let h = header.height;
        out.lanes.push(LaneScene {
            lane: header,
            y,
            content: LaneContent::Group { collapsed: false },
        });
        y += h;
        let mut lanes = crate::compare::lanes(r);
        crate::lane_info::label_lanes(
            &mut lanes,
            None,
            r.doc.analysis.as_ref(),
            (None, Some(r.doc.tick_hz)),
            &self.layout,
            self.lang,
        );
        crate::lane_info::label_made_ref(&mut lanes, r, &self.layout, self.lang);
        for lane in lanes {
            let h = lane.height;
            let content = match lane.kind {
                LaneKind::RefDigital(i) => {
                    LaneContent::Digital(digital_lane(self, r.doc.generation, i, &rvp, &r.doc, 0))
                }
                LaneKind::RefAnalog(i) => {
                    // as the main one's line of the same name: its probe, offset and unit (`analog_maps`), its
                    // vertical scale
                    let a = &r.doc.analog[i];
                    let (min, max) = match self.layout.style(&a.name).and_then(|c| c.range) {
                        Some([lo, hi]) => (lo as f32, hi as f32),
                        None => a.scale(),
                    };
                    LaneContent::Analog {
                        view: a.read_view(&rvp),
                        min,
                        max,
                        unit: a.unit.clone(),
                        cuts: vec![],
                    }
                }
                // its analysis's annotations, read at the reference's view of the same pixels (read only: no hit, no
                // item chosen)
                LaneKind::RefAnn { claim, layer } => {
                    let Some(l) = r.doc.analysis.as_ref().and_then(|a| a.layer(claim, layer)) else {
                        continue;
                    };
                    ann_content(l, &rvp, char_px, |_| (false, false))
                }
                LaneKind::RefUnread { claim } => {
                    let Some(u) = r
                        .doc
                        .analysis
                        .as_ref()
                        .and_then(|a| a.claims.get(claim))
                        .and_then(|c| c.unread.as_ref())
                    else {
                        continue;
                    };
                    unread_content(u, &rvp, char_px)
                }
                _ => continue,
            };
            out.lanes.push(LaneScene { lane, y, content });
            y += h;
        }
        out.height = y;
        // its markers, on the main one's time (read only: drawn apart from the main one's, never dragged)
        let vp = out.viewport;
        out.ref_markers = r
            .doc
            .markers
            .iter()
            .filter_map(|m| {
                let (a, b) = m.range();
                let (x0, x1) = (vp.x_of(r.to_main(a as f64)), vp.x_of(r.to_main(b as f64)));
                (x1 >= 0.0 && x0 <= vp.width).then(|| MarkerShape {
                    id: m.id,
                    x0,
                    x1,
                    name: m.name.clone(),
                    color: m.color,
                    zero: false,
                    label: String::new(),
                    label_x: 0.0,
                    spans: vec![],
                })
            })
            .collect();
        name_markers(&mut out.ref_markers, char_px);
    }

    /// What of view `id`'s lanes is out of sight when the frontend shows them `room` high: how many above and
    /// below, in words, and where the view is among them (a scroll bar's thumb). A lane counts as out of sight when
    /// its middle is (one cut at the edge by less than its half is seen); the slivers of what a claim did not read
    /// are not counted.
    pub fn lanes_more(&self, id: ViewId, room: f32) -> LanesMore {
        let scroll = self.lanes_scroll(id, room);
        let (mut above, mut below, mut top) = (0, 0, 0.0);
        for lane in self.lanes() {
            let mid = top + lane.height / 2.0;
            top += lane.height;
            if matches!(lane.kind, LaneKind::Unread { .. } | LaneKind::RefUnread { .. }) {
                continue;
            }
            if mid < scroll {
                above += 1;
            } else if mid > scroll + room {
                below += 1;
            }
        }
        let said = |key: &'static str, n: usize| {
            if n == 0 {
                String::new()
            } else {
                crate::plan::fill(crate::text::tr(key, self.lang), &[("n", n.to_string())])
            }
        };
        // all that scrolls: the lanes and the room kept below the last one (`lanes_scroll_max`)
        let max = self.lanes_scroll_max(room);
        let all = (max + room).max(1.0);
        // (lanes that fit still move by the room kept below them: no bar for that, unless they are moved)
        let scrolls = room > 0.0 && (max > 20.5 || scroll > 0.5);
        LanesMore {
            above,
            below,
            above_text: said("ll.more_above", above),
            below_text: said("ll.more_below", below),
            above_short: if above > 0 {
                format!("▲ {above}")
            } else {
                String::new()
            },
            below_short: if below > 0 {
                format!("▼ {below}")
            } else {
                String::new()
            },
            above_said: said("ll.more_above_said", above),
            below_said: said("ll.more_below_said", below),
            page: (room * 0.85).max(20.0),
            thumb: scrolls.then(|| (scroll / all, ((scroll + room) / all).min(1.0))),
        }
    }

    /// The lane under a y of a view's lanes, and the main recording's line it shows (to send `Hover` with; the
    /// reference's lanes give none: `hover_at` tells them apart).
    pub fn lane_at(&self, y: f32) -> Option<(Lane, Option<usize>)> {
        let mut top = 0.0;
        for lane in self.lanes() {
            if y >= top && y < top + lane.height {
                let line = match lane.kind {
                    LaneKind::Digital(i) if !lane.thin => Some(i),
                    _ => None,
                };
                return Some((lane, line));
            }
            top += lane.height;
        }
        None
    }

    /// The channel (a digital or analog line) whose lane is at `y` (from the lanes' top).
    pub fn channel_at(&self, y: f32) -> Option<String> {
        let d = self.doc.as_ref()?;
        match self.lane_at(y)?.0.kind {
            LaneKind::Digital(i) => Some(d.lines.get(i)?.name.clone()),
            LaneKind::Analog(i) => Some(d.analog.get(i)?.name.clone()),
            _ => None,
        }
    }

    /// What a row dragged by its name beside the waves and let go at `y` (from the lanes' top) does: the row (a
    /// picked channel: every picked one, `picked`, in the order they have) put before the row there when let go on its upper
    /// half, after it on its lower, at the end below the last; None on a row it takes.
    pub fn rows_dropped(&self, k: &RowKey, y: f32) -> Option<crate::command::Command> {
        let d = self.doc.as_ref()?;
        let rows: Vec<RowKey> = match k {
            RowKey::Channel(c) if self.picked.contains(c) => {
                self.picked.iter().map(|p| RowKey::Channel(p.clone())).collect()
            }
            _ => vec![k.clone()],
        };
        let mut top = 0.0;
        let mut before = None;
        for lane in self.layout.lanes(d) {
            if y >= top && y < top + lane.height {
                let target = match lane.kind {
                    LaneKind::Digital(i) => RowKey::Channel(d.lines.get(i)?.name.clone()),
                    LaneKind::Analog(i) => RowKey::Channel(d.analog.get(i)?.name.clone()),
                    LaneKind::Bus(id) => RowKey::Bus(id),
                    _ => return None,
                };
                if rows.contains(&target) {
                    return None;
                }
                before = if y < top + lane.height / 2.0 {
                    Some(target)
                } else {
                    let i = self.layout.order.iter().position(|r| *r == target)?;
                    self.layout.order.get(i + 1).cloned()
                };
                break;
            }
            top += lane.height;
        }
        Some(crate::command::Command::MoveRowsBefore { rows, before })
    }

    /// The commands that point callout `id`'s arrow at (x, y) (x from the plot's left, y from the lanes' top): the
    /// tick there and the line of the lane there (none: the time axis, the lanes' top), its box left where it is
    /// (`now`: its shape in the scene drawn).
    pub fn point_callout(
        &self,
        view: ViewId,
        now: &CalloutShape,
        at: (f32, f32),
    ) -> Option<Vec<crate::command::Command>> {
        use crate::command::Command;
        let vp = self.view_by(view)?.vp;
        let t = vp.t_of(at.0).round() as Tick;
        let line = self.channel_at(at.1);
        // the new tip's y as the scene puts it: its lane's middle
        let ty = match &line {
            Some(_) => {
                let mut top = 0.0;
                let mut mid = 0.0;
                for lane in self.lanes() {
                    if at.1 >= top && at.1 < top + lane.height {
                        mid = top + lane.height / 2.0;
                        break;
                    }
                    top += lane.height;
                }
                mid
            }
            None => 0.0,
        };
        let (mx, my) = ((now.bx[0] + now.bx[2]) / 2.0, (now.bx[1] + now.bx[3]) / 2.0);
        Some(vec![
            Command::PointCallout { id: now.id, t, line },
            Command::MoveCallout {
                id: now.id,
                dx: mx - vp.x_of(t as f64),
                dy: my - ty,
            },
        ])
    }

    /// The commands that point callout `now`'s other arrow `k` at (x, y) (x from the plot's left, y from the lanes'
    /// top): the tick there and the line of the lane there (none: the time axis); its box and other arrows stay.
    pub fn point_callout_arrow(
        &self,
        view: ViewId,
        now: &CalloutShape,
        k: usize,
        at: (f32, f32),
    ) -> Option<Vec<crate::command::Command>> {
        let vp = self.view_by(view)?.vp;
        Some(vec![crate::command::Command::PointCalloutArrow {
            id: now.id,
            k,
            t: vp.t_of(at.0).round() as Tick,
            line: self.channel_at(at.1),
        }])
    }

    /// The analog line whose lane is at `y` (from the lanes' top), the place of y in its scale (0 at the foot, 1 at
    /// the top, as the apps draw it: 4 pixels in from each edge) and the scale's height in pixels: what a drag or the
    /// wheel on it scales (`Command::ScaleAnalog`).
    pub fn analog_at(&self, y: f32) -> Option<(String, f64, f32)> {
        let d = self.doc.as_ref()?;
        let mut top = 0.0;
        for lane in self.lanes() {
            if y >= top && y < top + lane.height {
                let LaneKind::Analog(i) = lane.kind else { return None };
                if lane.thin {
                    return None;
                }
                let h = (lane.height - 8.0).max(1.0);
                let frac = ((top + lane.height - 4.0 - y) / h) as f64;
                return Some((d.analog.get(i)?.name.clone(), frac, h));
            }
            top += lane.height;
        }
        None
    }
}

/// A reference's header lane: its title, how it is aligned and where its tick 0 falls on the main one's time
/// (`main_hz`: the main's ticks a second).
fn header_of(r: &crate::compare::Reference, lang: crate::text::Lang, main_hz: Option<f64>) -> Lane {
    let axis = crate::time::TimeAxis::new(main_hz.unwrap_or(r.doc.tick_hz));
    let sign = if r.offset < 0.0 { "−" } else { "+" };
    Lane {
        kind: LaneKind::RefHeader,
        height: crate::layout::GROUP_H,
        label: format!(
            "{} {} · {} · {sign}{}",
            crate::text::tr("ref.title", lang),
            r.doc.title,
            crate::text::tr(r.by.text_key(), lang),
            axis.duration(r.offset.abs()),
        ),
        color: Rgba::rgb(0x90, 0x90, 0x90),
        tag: String::new(),
        thin: false,
        head: false,
        row: String::new(),
        more: 0,
    }
}

/// A layer of annotations laid out in view `vp` (`mark`: whether row i is a search hit and whether it is the item
/// chosen).
fn ann_content(
    l: &crate::analysis::Layer,
    vp: &Viewport,
    char_px: f32,
    mark: impl Fn(usize) -> (bool, bool),
) -> LaneContent {
    let mut shapes = vec![];
    l.track.layout(vp, char_px, &mut shapes);
    LaneContent::Ann(
        shapes
            .iter()
            .map(|s| match *s {
                AnnShape::Box {
                    x0,
                    x1,
                    idx,
                    fit,
                    status,
                } => {
                    let i = idx as usize;
                    let text = match fit {
                        Fit::Full => Some(l.track.text(i).to_string()),
                        Fit::Short => Some(l.track.short(i).to_string()),
                        Fit::None => None,
                    };
                    let (hit, selected) = mark(i);
                    AnnBox {
                        x0,
                        x1,
                        status,
                        text,
                        row: Some(i),
                        count: 1,
                        tally: crate::ann::Tally::of(status),
                        hit,
                        selected,
                        at: None,
                        layer: None,
                    }
                }
                AnnShape::Mark {
                    x,
                    idx,
                    fit,
                    status,
                    room,
                } => {
                    let i = idx as usize;
                    let text = match fit {
                        Fit::Full => Some(l.track.text(i).to_string()),
                        Fit::Short => Some(l.track.short(i).to_string()),
                        Fit::None => None,
                    };
                    let h = crate::ann::MARK_HALF;
                    // its text's room: as wide as a frontend's font may draw it (its capitals wider than the
                    // digit `char_px` measures), within the room to the next mark
                    let text_w = text.as_ref().map_or(0.0, |t| {
                        crate::ann::MARK_GAP + t.chars().count() as f32 * char_px * MARK_TEXT_SLACK + 4.0
                    });
                    let (hit, selected) = mark(i);
                    AnnBox {
                        x0: x - h,
                        x1: (x + h + text_w).min(room).max(x + h),
                        status,
                        text,
                        row: Some(i),
                        count: 1,
                        tally: crate::ann::Tally::of(status),
                        hit,
                        selected,
                        at: Some(x),
                        layer: None,
                    }
                }
                AnnShape::Busy {
                    x0,
                    x1,
                    n,
                    status,
                    tally,
                } => {
                    let t = n.to_string();
                    let text = (t.len() as f32 * char_px <= x1 - x0 - 4.0).then_some(t);
                    AnnBox {
                        x0,
                        x1,
                        status,
                        text,
                        row: None,
                        count: n,
                        tally,
                        hit: false,
                        selected: false,
                        at: None,
                        layer: None,
                    }
                }
            })
            .collect(),
    )
}

/// What a claim did not read, laid out in view `vp`.
fn unread_content(u: &crate::ann::Track, vp: &Viewport, char_px: f32) -> LaneContent {
    let mut shapes = vec![];
    u.layout(vp, char_px, &mut shapes);
    LaneContent::Unread(
        shapes
            .iter()
            .map(|s| match *s {
                AnnShape::Box { x0, x1, .. } | AnnShape::Busy { x0, x1, .. } => (x0, x1),
                AnnShape::Mark { x, .. } => (x, x + 1.0),
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_number_of_the_ruler_under_a_markers_name_is_left_out() {
        let tick = |x: f32, label: &str| RulerTick {
            x,
            major: !label.is_empty(),
            label: label.into(),
        };
        let mark = |x: f32, name: &str| MarkerShape {
            id: MarkerId(0),
            x0: x,
            x1: x,
            name: name.into(),
            color: None,
            zero: false,
            label: name.into(),
            label_x: x,
            spans: vec![],
        };
        let left = |markers: &[MarkerShape]| {
            let mut r = vec![
                tick(0.0, "1 ms"),
                tick(20.0, ""),
                tick(100.0, "2 ms"),
                tick(200.0, "3 ms"),
            ];
            clear_under_names(&mut r, markers, 6.7);
            assert_eq!(r.len(), 4, "the ticks stay");
            r.into_iter().filter(|t| t.major).map(|t| t.label).collect::<Vec<_>>()
        };
        assert_eq!(left(&[]), ["1 ms", "2 ms", "3 ms"]);
        // the name starts in the number, and ends in the next one
        assert_eq!(
            left(&[mark(110.0, "start of the frame")]),
            ["1 ms", "", ""],
            "written over in part"
        );
        // between two numbers; and a marker with no room for its name covers nothing
        assert_eq!(left(&[mark(150.0, "ack")]), ["1 ms", "2 ms", "3 ms"]);
        assert_eq!(left(&[mark(110.0, "")]), ["1 ms", "2 ms", "3 ms"]);
    }
    #[test]
    fn the_markers_names_are_not_written_over_each_other() {
        let names = |v: &[(f32, f32, &str)]| -> Vec<(String, f32)> {
            let mut v: Vec<MarkerShape> = v
                .iter()
                .map(|&(x0, x1, name)| MarkerShape {
                    id: MarkerId(0),
                    x0,
                    x1,
                    name: name.into(),
                    color: None,
                    zero: name == "zero",
                    label: String::new(),
                    label_x: 0.0,
                    spans: vec![],
                })
                .collect();
            name_markers(&mut v, 6.7);
            v.into_iter().map(|m| (m.label, m.label_x)).collect()
        };
        let s = |t: &str, x: f32| (t.to_string(), x);
        // room for all of them, in any order; the zero says so
        assert_eq!(
            names(&[(300.0, 300.0, "stop"), (100.0, 100.0, "zero")]),
            [s("stop", 300.0), s("zero (t=0)", 100.0)]
        );
        // cut where the next one starts; none where there is no room; the last one whole
        let got = names(&[
            (100.0, 100.0, "the address is sent"),
            (150.0, 150.0, "ack"),
            (155.0, 155.0, "the data"),
        ]);
        assert!(got[0].0.ends_with('…') && got[0].0.starts_with("the "), "{got:?}");
        assert_eq!((got[1].0.as_str(), got[2].0.as_str()), ("", "the data"));
        // a span that began before the view: from the view's left edge, not past its end
        assert_eq!(
            names(&[(-500.0, 400.0, "reading"), (200.0, 200.0, "x")]),
            [s("reading", 0.0), s("x", 200.0)]
        );
        assert_eq!(names(&[(-500.0, 9.0, "reading")]), [s("", 0.0)]);
        assert_eq!(
            crate::paint::fit_text("アドレスを送る", 10.0, 45.0).as_deref(),
            Some("アドレ…")
        );
    }
}
