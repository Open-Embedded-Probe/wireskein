//! The overview (minimap): the whole part at a glance, at a width the frontend gives. Its activity (how busy the
//! lines are a pixel: `busy`), where items failed a check, were doubtful or went unread, where the search hit, the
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
    /// how busy each pixel is, 0 to 1 (`busy`: every line's changes there on its own logarithmic scale, summed, as
    /// a share of the busiest pixel; 0 where no line changes)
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
            let (counts, unk) = line_counts(&r.doc, &vp, p1 - p0);
            for (k, (&c, &u)) in busy(&counts, p1 - p0).iter().zip(&unk).enumerate() {
                density[p0 + k] = c;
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

    /// Several on the same pixels: the busiest of them on each, and all the pixels one of them spans.
    pub fn with(mut self, o: RefOverview) -> RefOverview {
        self.density
            .iter_mut()
            .zip(&o.density)
            .for_each(|(a, b)| *a = a.max(*b));
        self.unknown.iter_mut().zip(&o.unknown).for_each(|(a, b)| *a |= *b);
        (self.x0, self.x1) = (self.x0.min(o.x0), self.x1.max(o.x1));
        self
    }
}

/// The changes of each line a pixel across the `width` pixels of `fit` (a line of the part each, in their order), and
/// which pixels are not summarised yet.
///
/// The counts are where the changes are: a line held in memory counts them itself (`EdgeSource::columns_direct`: two
/// searches a pixel), another is read through its summary with its changes one by one when they are few. (The
/// waveform's reading of a summary coarser than a pixel says "it changes somewhere in here" on every pixel of the
/// bucket: right for a lane, wrong here, where a line of a few changes became a plateau across the strip.)
pub fn line_counts(doc: &Document, fit: &Viewport, width: usize) -> (Vec<Vec<u32>>, Vec<bool>) {
    let fit = Viewport {
        width: width as f32,
        ..*fit
    };
    let mut unknown = vec![false; width];
    let mut lv = LineView::default();
    let mut out = Vec::with_capacity(doc.lines.len());
    for l in &doc.lines {
        let mut acc = vec![0u32; width];
        lv.cols.clear();
        if l.src.columns_direct(&fit, &mut lv.cols) {
            for (x, c) in lv.cols.iter().enumerate().take(width) {
                acc[x] = c.count;
            }
            out.push(acc);
            continue;
        }
        // (a summary whose buckets are wider than a pixel has about `PER_BUCKET` changes a bucket: fewer than
        // this in all, read one by one)
        read_view(l.src.as_ref(), &l.lod(), &fit, width * 64, &mut lv);
        if lv.exact {
            for &e in &lv.edges {
                let x = fit.x_of(e as f64);
                if x >= 0.0 && (x as usize) < width {
                    acc[x as usize] += 1;
                }
            }
        } else {
            for (x, c) in lv.cols.iter().enumerate().take(width) {
                acc[x] = c.count;
                unknown[x] |= !c.known;
            }
        }
        out.push(acc);
    }
    (out, unknown)
}

/// The least a pixel with any change is drawn as (of the strip's height): one change is seen.
pub const LEAST: f32 = 0.08;

/// The changes a pixel at which a line counts as at its busiest, whatever more it has elsewhere (`busy`).
pub const FULL: u32 = 15;

/// How busy each pixel is, 0 to 1, from the lines' changes a pixel (`line_counts`).
///
/// A line gives each pixel the logarithm of its changes there, as a share of the logarithm of its own busiest
/// pixel (of `FULL` changes when its busiest has fewer): 0 where it does not change, 1 where it is at its busiest.
/// The pixel's value is the lines' sum, as a share of the busiest pixel's. So:
/// - a line that never changes (held high or low) gives nothing, anywhere;
/// - more changes are taller, up to a line's own most: a clock that never stops gives the same everywhere, a
///   floor under the hills of the lines that come and go, not a wall that hides them (its thousand changes a pixel
///   count as one line at its busiest, not as a thousand times a data line's);
/// - a single change of a quiet line is seen (`LEAST`) and is lower than a burst, and nothing changing is 0: an
///   empty strip.
pub fn busy(counts: &[Vec<u32>], width: usize) -> Vec<f32> {
    let mut sum = vec![0f32; width];
    for c in counts {
        let most = c.iter().copied().max().unwrap_or(0);
        if most == 0 {
            continue;
        }
        let top = (most.max(FULL) as f32).ln_1p();
        for (s, &n) in sum.iter_mut().zip(c) {
            if n > 0 {
                *s += (n as f32).ln_1p() / top;
            }
        }
    }
    let max = sum.iter().copied().fold(0.0, f32::max);
    if max <= 0.0 {
        return sum;
    }
    sum.iter()
        .map(|&v| if v <= 0.0 { 0.0 } else { (v / max).max(LEAST) })
        .collect()
}

/// The activity of a part across `width` pixels: changes a pixel over its lines, and which pixels are not
/// summarised yet.
pub fn activity(doc: &Document, width: usize) -> (Vec<u64>, Vec<bool>) {
    activity_in(doc, &Viewport::fit(doc.n_ticks, width as f32), width)
}

/// The activity of a part across the `width` pixels of `fit`.
pub fn activity_in(doc: &Document, fit: &Viewport, width: usize) -> (Vec<u64>, Vec<bool>) {
    let (counts, unknown) = line_counts(doc, fit, width);
    let mut acc = vec![0u64; width];
    for c in &counts {
        for (a, &n) in acc.iter_mut().zip(c) {
            *a += n as u64;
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
        let (counts, unknown) = line_counts(doc, &fit, width);
        let density = busy(&counts, width);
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
