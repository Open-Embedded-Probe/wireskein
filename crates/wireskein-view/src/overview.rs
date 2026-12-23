//! The overview (minimap): the whole part at a glance, at a width the frontend gives. Its activity (changes a
//! pixel over every line), where items failed a check, were doubtful or went unread, where the search hit, the
//! markers, the selection and the views' windows; and, along the whole recording, its parts, the gaps between them
//! and the data lost ([`PartStrip`]).
//!
//! What it shows that common logic analyzers leave out: errors, doubtful readings and losses placed along the
//! whole capture, so a long recording's trouble is found without scrolling it.

use crate::ann::{AnnShape, Status, Tally};
use crate::digital::{LineView, read_view};
use crate::document::Document;
use crate::{Tick, Viewport};

/// What a mark of the overview stands for.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum MarkKind {
    /// an item whose check failed
    Error,
    /// a doubtful reading (an ambiguous claim, a clock restored, glitches removed, cut short)
    Warn,
    /// activity no claim read
    Unread,
    /// a test's expectation not met (verify's NG: placed by a frontend that opened a run)
    Ng,
    /// a search hit
    Hit,
    /// a marker (a point or a span)
    Marker,
    /// the selected range
    Selection,
    /// a difference of the main recording and the reference (`compare::Differences`)
    Difference,
    /// a hit of the pattern searched for on the waveform (`pattern`)
    Pattern,
    /// a failure of a measurement's limit (`limits`)
    Limit,
}

/// A mark of the overview, in its pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    pub x0: f32,
    pub x1: f32,
    pub kind: MarkKind,
    /// of the analysis's items in the stretch, the share that are of this kind (0 to 1: a frontend draws it as
    /// tall as its share, so a few errors among many items stay a thin line); 1 for the other kinds
    pub share: f32,
}

impl Mark {
    /// A mark of a whole kind (share 1).
    pub fn new(x0: f32, x1: f32, kind: MarkKind) -> Mark {
        Mark {
            x0,
            x1,
            kind,
            share: 1.0,
        }
    }
}

/// The overview of the part in view.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Overview {
    pub width: usize,
    /// changes a pixel over every line, 0 to 1 (the square root of the share of the busiest pixel)
    pub density: Vec<f32>,
    /// pixels not summarised yet (the summaries are still being built)
    pub unknown: Vec<bool>,
    pub marks: Vec<Mark>,
    /// each wave view's window (x0, x1)
    pub windows: Vec<(f32, f32)>,
    /// the reference recording on the same pixels (`Session::overview` with a reference open)
    pub reference: Option<RefOverview>,
    /// a ring capture running: the pixels of what it would keep if stopped now (x0, x1; `Session::ring_kept`)
    pub ring_kept: Option<(f32, f32)>,
}

/// The reference recording on the main one's overview: its activity on the main one's time, and where it lies.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RefOverview {
    /// as `Overview::density`, a pixel of the main one's overview each (0 where the reference has nothing)
    pub density: Vec<f32>,
    /// pixels of it not summarised yet
    pub unknown: Vec<bool>,
    /// the pixels it spans (x0 to x1, cut to the overview)
    pub x0: f32,
    pub x1: f32,
}

impl RefOverview {
    /// The reference across the `width` pixels of the main recording's overview (`fit`).
    pub fn build(r: &crate::compare::Reference, fit: &Viewport, width: usize) -> RefOverview {
        let width = width.max(1);
        let (a, b) = (fit.x_of(r.to_main(0.0)), fit.x_of(r.to_main(r.doc.n_ticks as f64)));
        let (x0, x1) = (a.clamp(0.0, width as f32), b.clamp(0.0, width as f32));
        let mut density = vec![0.0; width];
        let mut unknown = vec![false; width];
        let (p0, p1) = (x0.floor() as usize, (x1.ceil() as usize).min(width));
        if p1 > p0 {
            // the reference's ticks under pixels p0..p1, as a view of its own
            let vp = Viewport {
                t0: r.to_ref(fit.t_of(p0 as f32)),
                tpp: fit.tpp / r.scale,
                width: (p1 - p0) as f32,
            };
            let (acc, unk) = activity_in(&r.doc, &vp, p1 - p0);
            let max = acc.iter().copied().max().unwrap_or(0).max(1) as f32;
            for (k, (&c, &u)) in acc.iter().zip(&unk).enumerate() {
                density[p0 + k] = if c == 0 { 0.0 } else { (c as f32 / max).sqrt().max(0.08) };
                unknown[p0 + k] = u;
            }
        }
        RefOverview {
            density,
            unknown,
            x0,
            x1: x1.max(x0 + 1.0),
        }
    }
}

/// The activity of a part across `width` pixels: changes a pixel, and which pixels are not summarised yet.
pub fn activity(doc: &Document, width: usize) -> (Vec<u64>, Vec<bool>) {
    activity_in(doc, &Viewport::fit(doc.n_ticks, width as f32), width)
}

/// The activity of a part across the `width` pixels of `fit`.
pub fn activity_in(doc: &Document, fit: &Viewport, width: usize) -> (Vec<u64>, Vec<bool>) {
    let fit = *fit;
    let mut acc = vec![0u64; width];
    let mut unknown = vec![false; width];
    let mut lv = LineView::default();
    for l in &doc.lines {
        read_view(l.src.as_ref(), &l.lod(), &fit, 0, &mut lv);
        if lv.exact {
            for &e in &lv.edges {
                let x = fit.x_of(e as f64) as usize;
                if x < width {
                    acc[x] += 1;
                }
            }
            continue;
        }
        for (x, c) in lv.cols.iter().enumerate().take(width) {
            acc[x] += c.count as u64;
            unknown[x] |= !c.known;
        }
    }
    (acc, unknown)
}

impl Overview {
    /// The overview's marks of the analysis, the search, the markers and the selection over the part.
    pub fn marks(
        doc: &Document,
        fit: &Viewport,
        hits: &[i64],
        selection: Option<(Tick, Tick)>,
        drawn: &dyn Fn(&crate::markers::Marker) -> bool,
    ) -> Vec<Mark> {
        let mut out = vec![];
        let span = |a: f64, b: f64| (fit.x_of(a), fit.x_of(b).max(fit.x_of(a) + 1.0));
        if let Some(a) = &doc.analysis {
            let mut shapes = vec![];
            for c in &a.claims {
                if let Some(l) = c.layers.first() {
                    l.track.layout(fit, 7.0, &mut shapes);
                    for s in &shapes {
                        // each bad status with its share of the stretch's items
                        let (x0, x1, shares) = match *s {
                            AnnShape::Busy { x0, x1, n, tally, .. } => (x0, x1, tally.shares(n)),
                            AnnShape::Box { x0, x1, status, .. } => (x0, x1, Tally::of(status).shares(1)),
                            AnnShape::Mark { x, status, .. } => (x, x + 1.0, Tally::of(status).shares(1)),
                        };
                        for (st, share) in shares {
                            let kind = match st {
                                Status::Error => MarkKind::Error,
                                Status::Warn => MarkKind::Warn,
                                _ => MarkKind::Unread,
                            };
                            out.push(Mark {
                                x0,
                                x1: x1.max(x0 + 1.0),
                                kind,
                                share,
                            });
                        }
                    }
                }
                if let Some(u) = &c.unread {
                    u.layout(fit, 7.0, &mut shapes);
                    for s in &shapes {
                        let (x0, x1) = match *s {
                            AnnShape::Busy { x0, x1, .. } | AnnShape::Box { x0, x1, .. } => (x0, x1),
                            AnnShape::Mark { x, .. } => (x, x + 1.0),
                        };
                        out.push(Mark::new(x0, x1.max(x0 + 1.0), MarkKind::Unread));
                    }
                }
            }
        }
        for &t in hits {
            let (x0, x1) = span(t as f64, t as f64);
            out.push(Mark::new(x0, x1, MarkKind::Hit));
        }
        for m in doc.markers.iter().filter(|m| drawn(m)) {
            let (a, b) = m.range();
            let (x0, x1) = span(a as f64, b as f64);
            out.push(Mark::new(x0, x1, MarkKind::Marker));
        }
        if let Some((a, b)) = selection {
            let (x0, x1) = span(a as f64, b as f64);
            out.push(Mark::new(x0, x1, MarkKind::Selection));
        }
        out
    }

    /// The overview of ticks `bounds` of the part at `width` pixels; `windows`: the wave views' viewports;
    /// `drawn`: the markers shown.
    pub fn build(
        doc: &Document,
        width: usize,
        bounds: (Tick, Tick),
        hits: &[i64],
        selection: Option<(Tick, Tick)>,
        windows: &[Viewport],
        drawn: &dyn Fn(&crate::markers::Marker) -> bool,
    ) -> Overview {
        let width = width.max(1);
        let fit = Viewport::fit_in(bounds.0, bounds.1, width as f32);
        let (acc, unknown) = activity_in(doc, &fit, width);
        let max = acc.iter().copied().max().unwrap_or(0).max(1) as f32;
        let density = acc
            .iter()
            .map(|&c| if c == 0 { 0.0 } else { (c as f32 / max).sqrt().max(0.08) })
            .collect();
        Overview {
            width,
            density,
            unknown,
            marks: Overview::marks(doc, &fit, hits, selection, drawn),
            windows: windows.iter().map(|v| (fit.x_of(v.t0), fit.x_of(v.t1()))).collect(),
            reference: None,
            ring_kept: None,
        }
    }
}

/// What a stretch of the whole recording is.
#[derive(Clone, Debug, PartialEq)]
pub enum SpanKind {
    /// a part (an index of the document's parts); `current`: the one in view
    Part { index: usize, current: bool },
    /// time between two parts of a timeline, not taken
    Gap,
    /// data lost (a failure): its reason
    Loss { reason: String },
}

/// A stretch of the whole recording, in pixels of the strip.
#[derive(Clone, Debug, PartialEq)]
pub struct StripSpan {
    pub x0: f32,
    pub x1: f32,
    pub kind: SpanKind,
}

/// The whole recording along a strip: its parts, gaps and losses. A timeline is drawn in its own time (the gaps
/// as long as they were); separate captures (segments) side by side, each as long as it is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PartStrip {
    pub spans: Vec<StripSpan>,
}

impl PartStrip {
    pub fn build(doc: &Document, width: f32) -> PartStrip {
        let mut spans = vec![];
        // each part's start and end on one axis (ticks)
        let timeline = doc.layout == "timeline" && doc.parts.iter().all(|p| p.tick0.is_some());
        let mut at: Vec<(Tick, Tick)> = vec![];
        let mut t = 0;
        for p in &doc.parts {
            let a = if timeline { p.tick0.unwrap_or(t) } else { t };
            at.push((a, a + p.ticks));
            t = a + p.ticks;
        }
        // the strip spans the parts; a loss is drawn at the end of the part it follows (its length when known)
        let end = at.last().map(|x| x.1).unwrap_or(0).max(1) as f64;
        let x = |t: Tick| (t as f64 / end * width as f64) as f32;
        for (i, &(a, b)) in at.iter().enumerate() {
            if i > 0 && timeline && a > at[i - 1].1 {
                spans.push(StripSpan {
                    x0: x(at[i - 1].1),
                    x1: x(a),
                    kind: SpanKind::Gap,
                });
            }
            spans.push(StripSpan {
                x0: x(a),
                x1: x(b).max(x(a) + 1.0),
                kind: SpanKind::Part {
                    index: i,
                    current: i == doc.part,
                },
            });
        }
        for l in &doc.losses {
            // after part k (its number in the file): at the end of the part that holds it
            let i = doc
                .parts
                .iter()
                .position(|p| {
                    let (a, b) = p.run.unwrap_or((p.number, p.number));
                    (a as i64..=b as i64).contains(&l.after_part)
                })
                .map(|i| at[i].1)
                .unwrap_or(0);
            let w = l.ticks.map(|n| x(i + n) - x(i)).unwrap_or(0.0).max(3.0);
            spans.push(StripSpan {
                x0: x(i),
                x1: x(i) + w,
                kind: SpanKind::Loss {
                    reason: l.reason.clone(),
                },
            });
        }
        PartStrip { spans }
    }
}
