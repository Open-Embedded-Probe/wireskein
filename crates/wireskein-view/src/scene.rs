//! What a wave view draws in a frame: its lanes top to bottom (each with its shapes in the view's pixels), the
//! ruler, the markers, the cursors, the pointer, the selection and the trigger. A frontend paints these as they
//! are (rectangles, lines, text) with its own colours for the statuses; the lane colours come from the layout.
//!
//! Digital lines are read through tiles of 256 px at a power-of-two zoom ([`crate::tiles`]), kept in the session
//! while they stay in use, so panning and zooming inside an octave read nothing new; a tile not wholly summarised
//! yet is read every frame until it is.

use crate::analog::AnalogView;
use crate::ann::{AnnShape, Fit, Status};
use crate::command::{Cursor, ViewId};
use crate::digital::{LineView, read_view};
use crate::document::Document;
use crate::layout::{Lane, LaneKind, Rgba};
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
    },
    /// a bus's value stretches and their text in its radix (None where too many changes)
    Bus(Vec<(BusSeg, Option<String>)>),
    Ann(Vec<AnnBox>),
    Unread(Vec<(f32, f32)>),
    Group {
        collapsed: bool,
    },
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
}

/// A section of the test run open, on this recording, in view.
#[derive(Clone, Debug, PartialEq)]
pub struct SectionShape {
    /// its index in `RunView::sections` (`Command::ShowSection`)
    pub index: usize,
    pub x0: f32,
    pub x1: f32,
    pub path: String,
    pub status: crate::run::RunStatus,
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
    pub trigger: Option<f32>,
    /// the summaries' progress (the right of the view may still be drawn "not summarised")
    pub summary_progress: f64,
    /// the test run's sections on this recording in view, as bands along the time axis
    pub sections: Vec<SectionShape>,
}

/// The shapes of line `line` in view `vp`, through the tiles (cached while whole).
fn digital_lane(s: &mut Session, doc_gen: u64, line: usize, vp: &Viewport, doc: &Document) -> Vec<Seg> {
    let l = &doc.lines[line];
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
        self.tiles.sweep(2);
        let mut out = out?;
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
                })
            })
            .collect();
        Some(out)
    }

    fn scene_of(&mut self, doc: &Document, axis: crate::time::TimeAxis, view: ViewId, char_px: f32) -> Option<Scene> {
        let vp = self.view_by(view)?.vp;
        let lanes = self.layout.lanes(doc);
        let mut out = vec![];
        let mut y = 0.0;
        let doc_gen = doc.generation;
        for lane in lanes {
            let h = lane.height;
            let content = match &lane.kind {
                LaneKind::Digital(i) => LaneContent::Digital(digital_lane(self, doc_gen, *i, &vp, doc)),
                LaneKind::Analog(i) => {
                    let a = &doc.analog[*i];
                    LaneContent::Analog {
                        view: a.read_view(&vp),
                        min: a.min,
                        max: a.max,
                        unit: a.unit.clone(),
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
                    let mut shapes = vec![];
                    l.track.layout(&vp, char_px, &mut shapes);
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
                                    AnnBox {
                                        x0,
                                        x1,
                                        status,
                                        text,
                                        row: Some(i),
                                        count: 1,
                                        tally: crate::ann::Tally::of(status),
                                        hit: self.search.is_hit(*claim, *layer, i),
                                        selected: self
                                            .item
                                            .is_some_and(|it| (it.claim, it.layer, it.row) == (*claim, *layer, i)),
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
                                    }
                                }
                            })
                            .collect(),
                    )
                }
                LaneKind::Unread { claim } => {
                    let Some(u) = doc
                        .analysis
                        .as_ref()
                        .and_then(|a| a.claims.get(*claim))
                        .and_then(|c| c.unread.as_ref())
                    else {
                        continue;
                    };
                    let mut shapes = vec![];
                    u.layout(&vp, char_px, &mut shapes);
                    LaneContent::Unread(
                        shapes
                            .iter()
                            .map(|s| match *s {
                                AnnShape::Box { x0, x1, .. } | AnnShape::Busy { x0, x1, .. } => (x0, x1),
                            })
                            .collect(),
                    )
                }
            };
            out.push(LaneScene { lane, y, content });
            y += h;
        }
        let x = |t: Tick| vp.x_of(t as f64);
        let inside = |a: f32, b: f32| b >= 0.0 && a <= vp.width;
        let zero = match self.time_base {
            crate::time::TimeBase::Marker(id) => Some(id),
            _ => None,
        };
        let markers = doc
            .markers
            .iter()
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
                })
            })
            .collect();
        let cursors = [Cursor::A, Cursor::B]
            .into_iter()
            .filter_map(|c| self.cursors[c as usize].map(|t| (c, x(t))))
            .filter(|(_, px)| inside(*px, *px))
            .collect();
        Some(Scene {
            view,
            viewport: vp,
            height: y,
            lanes: out,
            ruler: ruler(&vp, &axis, 90.0),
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
        })
    }

    /// The lane under a y of a view's lanes, and the line it shows (to send `Hover` with).
    pub fn lane_at(&self, y: f32) -> Option<(Lane, Option<usize>)> {
        let doc = self.doc.as_ref()?;
        let mut top = 0.0;
        for lane in self.layout.lanes(doc) {
            if y >= top && y < top + lane.height {
                let line = match lane.kind {
                    LaneKind::Digital(i) => Some(i),
                    _ => None,
                };
                return Some((lane, line));
            }
            top += lane.height;
        }
        None
    }
}
