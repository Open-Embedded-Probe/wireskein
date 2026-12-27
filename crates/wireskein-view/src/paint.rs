//! A wave panel's frame as a display list, for the web (shapes for the GPU, one kind of instance, drawn in one call,
//! and texts for a 2D canvas laid over it) and for a picture in a file (`picture`: no overview and none of the marks a
//! pointer takes, [`Areas::picture`]). The same picture as the desktop app's waveform (crates/wireskein-gui
//! wave.rs): the overview with the strip of parts, gaps and losses, the ruler and grid, the test run's sections, the
//! lanes (labels, digital lines, analog bands, bus values, annotation bands with their confidence, unread activity,
//! group heads), the selection, markers, trigger, cursors, the pointer with its pulse or item.
//!
//! An instance is 8 floats `[x0, y0, x1, y1, color, alpha, kind, width]` in CSS pixels of the canvas: kind 0 a
//! rectangle, 1 a segment `width` thick. A colour is a code: below 0 an entry of the frontend's theme (`-1 - index`,
//! [`pal`]), else `0xRRGGBB` (a channel's own colour); `alpha` multiplies it. Statuses and the rest of the theme stay
//! the frontend's (dark / light is a change of its palette, not of the frame).

use crate::Session;
use crate::analog::AnalogView;
use crate::ann::Status;
use crate::bands::BandKind;
use crate::layout::{LaneKind, Rgba};
use crate::overview::{MarkKind, SpanKind};
use crate::run::RunStatus;
use crate::scene::{LaneContent, Scene};
use crate::shapes::Seg;
use crate::time::fmt_freq;
use serde::Serialize;

/// A dash of an analog lane's threshold, in pixels (as much between two).
pub const DASH: f32 = 6.0;

/// The theme's entries, in the order of the frontend's palette (web/src/gpu.ts `PALETTE_KEYS`).
pub mod pal {
    pub const BG: usize = 0;
    pub const LANE_ALT: usize = 1;
    pub const GRID: usize = 2;
    pub const TEXT: usize = 3;
    pub const DIM: usize = 4;
    pub const ANALOG: usize = 5;
    pub const ACCENT: usize = 6;
    pub const CURSOR_A: usize = 7;
    pub const CURSOR_B: usize = 8;
    pub const MARKER: usize = 9;
    /// the statuses ok, note, warn, error, unread follow in turn
    pub const OK: usize = 10;
    pub const ERROR: usize = 13;
    pub const UNREAD: usize = 14;
    pub const SEL: usize = 15;
    pub const PASS: usize = 16;
    pub const FAIL: usize = 17;
    pub const LIKELY: usize = 18;
    pub const DOUBT: usize = 19;
    pub const UNCHECKED: usize = 20;
    /// the compared recording's markers
    pub const REF_MARKER: usize = 21;
    /// how many there are
    pub const N: usize = 22;
}

/// The code of a theme entry.
pub fn theme(i: usize) -> f32 {
    -(i as f32) - 1.0
}
/// The code of a colour of the layout (its alpha goes with the shape's).
pub fn rgb(c: Rgba) -> f32 {
    let [r, g, b, _] = c.0;
    ((r as u32) << 16 | (g as u32) << 8 | b as u32) as f32
}
fn alpha_of(c: Rgba) -> f32 {
    c.0[3] as f32 / 255.0
}
fn status(s: Status) -> f32 {
    theme(pal::OK + (s as usize).min(4))
}
/// A finding's frame and words by how much it matters (`findings`).
fn found_color(s: Status) -> f32 {
    theme(match s {
        Status::Error => pal::FAIL,
        Status::Warn => pal::ACCENT,
        _ => pal::ANALOG,
    })
}
fn verdict(s: Status) -> f32 {
    theme(match s {
        Status::Ok => pal::PASS,
        Status::Note => pal::LIKELY,
        _ => pal::DOUBT,
    })
}
fn run_color(s: RunStatus) -> f32 {
    theme(match s {
        RunStatus::Ok => pal::PASS,
        RunStatus::Ng => pal::FAIL,
        RunStatus::Unchecked => pal::UNCHECKED,
        RunStatus::Measured => pal::ANALOG,
        RunStatus::None => pal::DIM,
    })
}

/// About a character's width in the monospace font of 10.5 px the time under the pointer is written in.
pub const TIME_CHAR_PX: f32 = 6.4;

/// About a text's width in a font of `size` px (below 0: monospace), as the reader's fonts may be.
pub fn text_w(t: &str, size: f32) -> f32 {
    let em = size.abs();
    t.chars()
        .map(|c| match c {
            _ if (c as u32) >= 0x2e80 => 1.0,
            _ if size < 0.0 => 0.61,
            'i' | 'j' | 'l' | 't' | 'f' | 'r' | ' ' | '.' | ',' | ':' | '\'' | '|' | '(' | ')' => 0.34,
            'm' | 'w' | 'M' | 'W' | '%' => 0.88,
            _ if c.is_ascii_uppercase() => 0.68,
            _ => 0.57,
        })
        .sum::<f32>()
        * em
}

/// `t` in a font of `size` px as it fits in `room` px: whole, or cut with "…"; None where not even two characters do.
pub fn fit_text(t: &str, size: f32, room: f32) -> Option<String> {
    if text_w(t, size) <= room {
        return Some(t.into());
    }
    let mut left = room - size.abs(); // ("…" is an em wide in most fonts)
    let mut out = String::new();
    for c in t.chars() {
        left -= text_w(c.encode_utf8(&mut [0; 4]), size);
        if left < 0.0 {
            break;
        }
        out.push(c);
    }
    (out.chars().count() >= 2).then(|| out.trim_end().to_string() + "…")
}

/// The width of the lanes' labels on the left (as the desktop app's).
pub const LABEL_W: f32 = 196.0;
/// The room at the right of a channel's label for the mark that its settings open (`MORE_X` from the plot), its
/// trigger's mark and its eye (each `MARK_W` wide).
pub const MARKS_W: f32 = 60.0;
/// Where the mark that a channel's settings open stands, left of where the plot begins.
pub const MORE_X: f32 = 52.0;
pub const MARK_W: f32 = 20.0;
/// The room at the left of a channel's name for its grip.
pub const GRIP_W: f32 = 12.0;
/// A lane lower than this has no marks on its label.
pub const MARKS_MIN_H: f32 = 14.0;

/// What of a channel's label is at x (`plot_l`: where the plot begins).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LabelPart {
    /// the eye that hides the lane
    Eye,
    /// the trigger's mark of its line
    Trigger,
    /// its grip, its name, its role
    Name,
}

/// The part of a channel's label at x, in a lane `h` high.
pub fn label_part(x: f32, plot_l: f32, h: f32) -> LabelPart {
    let right = plot_l - 4.0;
    if h < MARKS_MIN_H || x < right - MARK_W * 2.0 {
        LabelPart::Name
    } else if x >= right - MARK_W {
        LabelPart::Eye
    } else {
        LabelPart::Trigger
    }
}
pub const MINIMAP_H: f32 = 30.0;
pub const STRIP_H: f32 = 6.0;
pub const RULER_H: f32 = 22.0;
pub const SECT_H: f32 = 16.0;
/// a row of the tools' bands (limits' failures, pattern hits, delays out of line) and the three together
pub const BAND_ROW_H: f32 = 5.0;
pub const BANDS_H: f32 = BAND_ROW_H * 3.0 + 2.0;

/// Where the parts of a wave panel are (y from its top; the plot from `plot_l` to the right edge).
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Areas {
    pub w: f32,
    pub h: f32,
    pub plot_l: f32,
    /// where a channel's name ends on its label: its marks (the trigger's, the eye) are from there to the plot
    pub label_r: f32,
    /// where a bus's row's name ends: it has only its eye at its right
    pub row_r: f32,
    /// the overview's top and bottom (the strip below it to `strip_b`)
    pub mm_t: f32,
    pub mm_b: f32,
    pub strip_b: f32,
    pub ruler_t: f32,
    pub ruler_b: f32,
    /// the run's sections (as tall as 0 without a run)
    pub sect_t: f32,
    pub sect_b: f32,
    /// the tools' bands (as tall as 0 without any)
    pub band_t: f32,
    pub band_b: f32,
    pub lanes_top: f32,
    /// a picture to look at: no overview, no grips, eyes and other marks to press
    #[serde(skip)]
    pub bare: bool,
}

impl Areas {
    pub fn new(w: f32, h: f32, has_run: bool, has_bands: bool) -> Areas {
        let mm_b = MINIMAP_H - STRIP_H;
        let ruler_b = MINIMAP_H + RULER_H;
        let sect_b = ruler_b + if has_run { SECT_H } else { 0.0 };
        let band_b = sect_b + if has_bands { BANDS_H } else { 0.0 };
        Areas {
            w,
            h,
            plot_l: LABEL_W.min(w * 0.4),
            label_r: LABEL_W.min(w * 0.4) - 2.0 - MARKS_W,
            row_r: LABEL_W.min(w * 0.4) - 6.0 - MARK_W,
            mm_t: 0.0,
            mm_b,
            strip_b: MINIMAP_H,
            ruler_t: MINIMAP_H,
            ruler_b,
            sect_t: ruler_b,
            sect_b,
            band_t: sect_b,
            band_b,
            lanes_top: band_b + 2.0,
            bare: false,
        }
    }
    /// A picture's: the ruler at the top, the labels `label_w` wide, nothing to press.
    pub fn picture(w: f32, h: f32, label_w: f32, has_run: bool) -> Areas {
        let sect_b = RULER_H + if has_run { SECT_H } else { 0.0 };
        Areas {
            w,
            h,
            plot_l: label_w,
            label_r: label_w - 2.0,
            row_r: label_w - 2.0,
            mm_t: 0.0,
            mm_b: 0.0,
            strip_b: 0.0,
            ruler_t: 0.0,
            ruler_b: RULER_H,
            sect_t: RULER_H,
            sect_b,
            band_t: sect_b,
            band_b: sect_b,
            lanes_top: sect_b + 2.0,
            bare: true,
        }
    }
    pub fn plot_w(&self) -> f32 {
        (self.w - self.plot_l).max(10.0)
    }
    pub fn in_plot(&self, x: f32, y: f32) -> bool {
        x >= self.plot_l && y >= self.lanes_top
    }
    pub fn on_overview(&self, x: f32, y: f32) -> bool {
        y >= self.mm_t && y < self.ruler_t && x >= self.plot_l
    }
}

/// A text: where (its anchor), what (lines apart by "\n"), its colour code, its anchor (`align`: 0 left, 1 centre,
/// 2 right, plus 3 x 0 top / 1 middle / 2 bottom, plus `AFTER`: x from the previous text's right end), its font (px; below 0 monospace), its clip (0 the panel, 1 the
/// plot's lanes, 2 the labels, 3 a tip kept inside the panel, 4 the plot from the ruler down, 5 the labels up to a channel's marks, 6 the labels up to a row's eye;
/// in 2, 5 and 6 a text that does not fit is cut with "…"), the widest it may be
/// (0: any; wider is not drawn), its ground (a colour code: a box behind it).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Text(
    pub f32,
    pub f32,
    pub String,
    pub f32,
    pub u8,
    pub f32,
    pub u8,
    pub f32,
    pub Option<f32>,
);

pub const LEFT: u8 = 0;
pub const CENTER: u8 = 1;
pub const RIGHT: u8 = 2;
pub const TOP: u8 = 0;
pub const MIDDLE: u8 = 3;
pub const BOTTOM: u8 = 6;
/// x is from the right end of the text before it as drawn (the frontend measures it): a channel's tag after its
/// name
pub const AFTER: u8 = 9;

/// A frame's display list.
#[derive(Default)]
pub struct Paint {
    pub inst: Vec<f32>,
    pub texts: Vec<Text>,
    clip: [f32; 4],
}

impl Paint {
    fn new(w: f32, h: f32) -> Paint {
        Paint {
            inst: Vec::with_capacity(4096),
            texts: vec![],
            clip: [0.0, 0.0, w, h],
        }
    }
    fn with_clip<R>(&mut self, c: [f32; 4], f: impl FnOnce(&mut Paint) -> R) -> R {
        let old = self.clip;
        self.clip = [c[0].max(old[0]), c[1].max(old[1]), c[2].min(old[2]), c[3].min(old[3])];
        let r = f(self);
        self.clip = old;
        r
    }
    /// The number of shapes.
    pub fn shapes(&self) -> usize {
        self.inst.len() / 8
    }
    pub fn rect(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, color: f32, alpha: f32) {
        let [cx0, cy0, cx1, cy1] = self.clip;
        let (x0, x1, y0, y1) = (x0.max(cx0), x1.min(cx1), y0.max(cy0), y1.min(cy1));
        if x1 > x0 && y1 > y0 && alpha > 0.0 {
            self.inst.extend_from_slice(&[x0, y0, x1, y1, color, alpha, 0.0, 0.0]);
        }
    }
    #[allow(clippy::too_many_arguments)]
    pub fn seg(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, color: f32, alpha: f32, w: f32) {
        let [cx0, cy0, cx1, cy1] = self.clip;
        if x0.max(x1) < cx0 || x0.min(x1) > cx1 || y0.max(y1) < cy0 || y0.min(y1) > cy1 {
            return;
        }
        // cut at the clip's left and right (an analog line's points reach past the view)
        let (mut a, mut b) = ((x0, y0), (x1, y1));
        if a.0 > b.0 {
            std::mem::swap(&mut a, &mut b);
        }
        let at = |p: (f32, f32), q: (f32, f32), x: f32| (x, p.1 + (q.1 - p.1) * (x - p.0) / (q.0 - p.0));
        if a.0 < cx0 {
            a = at(a, b, cx0);
        }
        if b.0 > cx1 {
            b = at(a, b, cx1);
        }
        self.inst.extend_from_slice(&[a.0, a.1, b.0, b.1, color, alpha, 1.0, w]);
    }
    fn vline(&mut self, x: f32, y0: f32, y1: f32, color: f32, alpha: f32, w: f32) {
        self.rect(x - w / 2.0, y0, x + w / 2.0, y1, color, alpha);
    }
    /// A frame `w` thick inside the rectangle.
    #[allow(clippy::too_many_arguments)]
    fn outline(&mut self, x0: f32, y0: f32, x1: f32, y1: f32, color: f32, alpha: f32, w: f32) {
        self.rect(x0, y0, x1, y0 + w, color, alpha);
        self.rect(x0, y1 - w, x1, y1, color, alpha);
        self.rect(x0, y0 + w, x0 + w, y1 - w, color, alpha);
        self.rect(x1 - w, y0 + w, x1, y1 - w, color, alpha);
    }
    #[allow(clippy::too_many_arguments)]
    fn text(&mut self, x: f32, y: f32, t: impl Into<String>, color: f32, align: u8, font: f32, clip: u8) {
        self.texts
            .push(Text(x, y, t.into(), color, align, font, clip, 0.0, None));
    }
}

/// Where the bits read of lane `li` begin by the sender's clock (`reads::BitMarks::cells`): dashes down the lane.
fn bit_cells(p: &mut Paint, scene: &Scene, li: usize, left: f32, top: f32, bot: f32) {
    for x in crate::reads::cells_on(&scene.bits, li) {
        let x = (left + x).round();
        for (y0, y1) in crate::reads::cell_strokes(top + 1.0, bot - 1.0) {
            p.rect(x, y0, x + 1.0, y1, theme(pal::DIM), 0.7);
        }
    }
}

/// A line's shapes at x = left + seg.x, clipped to [cl, cr] (as the desktop app draws them: edges closer than 2 px
/// one solid block, a stretch of busy blocks its two level lines once).
#[allow(clippy::too_many_arguments)]
fn draw_segs(p: &mut Paint, segs: &[Seg], left: f32, cl: f32, cr: f32, y_hi: f32, y_lo: f32, c: f32, ca: f32) {
    let th = 1.5;
    let px = |x: f32| (left + x).clamp(cl, cr);
    let mut edges: Option<(f32, f32)> = None;
    let mut busy: Option<(f32, f32)> = None;
    let flush_edges = |p: &mut Paint, e: &mut Option<(f32, f32)>| {
        if let Some((a, b)) = e.take() {
            p.rect(a - 0.5, y_hi - th / 2.0, b + 0.6, y_lo + th / 2.0, c, ca);
        }
    };
    let flush_busy = |p: &mut Paint, s: &mut Option<(f32, f32)>| {
        if let Some((a, b)) = s.take() {
            p.rect(a, y_hi - th / 2.0, b, y_hi + th / 2.0, c, ca);
            p.rect(a, y_lo - th / 2.0, b, y_lo + th / 2.0, c, ca);
        }
    };
    for s in segs {
        match *s {
            Seg::Run { x0, x1, high } => {
                let (a, b) = (px(x0), px(x1).max(px(x0) + 0.5));
                if edges.is_some() && b - a < 2.0 {
                    continue;
                }
                flush_edges(p, &mut edges);
                flush_busy(p, &mut busy);
                let y = if high { y_hi } else { y_lo };
                p.rect(a, y - th / 2.0, b, y + th / 2.0, c, ca);
            }
            Seg::Edge { x } => {
                let x = px(x);
                if x > cl && x < cr {
                    flush_busy(p, &mut busy);
                    edges = match edges {
                        Some((a, b)) if x - b < 2.0 => Some((a, x)),
                        mut other => {
                            flush_edges(p, &mut other);
                            Some((x, x))
                        }
                    };
                }
            }
            Seg::Busy { x0, x1, density } => {
                flush_edges(p, &mut edges);
                let (a, b) = (px(x0), px(x1).max(px(x0) + 1.0));
                p.rect(a, y_hi, b, y_lo, c, ca * (0.30 + 0.65 * density));
                busy = match busy {
                    Some((sa, sb)) if a - sb < 0.5 => Some((sa, b.max(sb))),
                    mut other => {
                        flush_busy(p, &mut other);
                        Some((a, b))
                    }
                };
            }
            Seg::Unknown { x0, x1 } => {
                flush_edges(p, &mut edges);
                flush_busy(p, &mut busy);
                p.rect(px(x0), y_hi, px(x1), y_lo, theme(pal::UNREAD), 0.25);
            }
        }
    }
    flush_edges(p, &mut edges);
    flush_busy(p, &mut busy);
}

fn tr(s: &Session, key: &str) -> String {
    crate::text::tr(key, s.lang).to_string()
}

/// What a wave panel keeps of the pointer for drawing (the input's state, `crate::input`).
#[derive(Clone, Copy, Debug, Default)]
pub struct PointerView {
    /// over the panel, where
    pub at: Option<(f32, f32)>,
    /// a range being selected from this x of the plot
    pub select_from: Option<f32>,
    pub scroll_y: f32,
}

/// The frame of wave view `scene.view` over a panel `a.w` x `a.h`.
pub fn wave(s: &Session, scene: &Scene, a: &Areas, ptr: &PointerView) -> Paint {
    let mut p = Paint::new(a.w, a.h);
    let (w, plot_l) = (a.w, a.plot_l);
    let vp = scene.viewport;

    if !a.bare {
        overview(&mut p, s, scene, a, ptr);
    }

    // ---------------------------------------------------------------- ruler and grid
    for t in &scene.ruler {
        let x = plot_l + t.x;
        let h = if t.major { 7.0 } else { 3.0 };
        p.vline(x, a.ruler_b - h, a.ruler_b, theme(pal::DIM), 1.0, 1.0);
        if t.major {
            p.vline(x, a.lanes_top, a.h, theme(pal::GRID), 0.6, 1.0);
            p.text(
                x + 3.0,
                a.ruler_t + 2.0,
                t.label.clone(),
                theme(pal::DIM),
                LEFT + TOP,
                -10.5,
                4,
            );
        }
    }

    // ---------------------------------------------------------------- the run's sections
    if a.sect_b > a.sect_t {
        for sh in &scene.sections {
            let (x0, x1) = ((plot_l + sh.x0).max(plot_l), (plot_l + sh.x1).min(w));
            let x1 = x1.max(x0 + 2.0);
            let c = run_color(sh.status);
            p.rect(x0, a.sect_t + 1.0, x1, a.sect_b - 1.0, c, 0.35);
            p.outline(x0, a.sect_t + 1.0, x1, a.sect_b - 1.0, c, 1.0, 1.0);
            p.texts.push(Text(
                x0 + 3.0,
                (a.sect_t + a.sect_b) / 2.0,
                sh.path.clone(),
                theme(pal::TEXT),
                LEFT + MIDDLE,
                10.5,
                4,
                x1 - x0 - 4.0,
                None,
            ));
        }
        p.text(
            6.0,
            (a.sect_t + a.sect_b) / 2.0,
            tr(
                s,
                if s.sections_recorded() {
                    "panel.verdicts"
                } else {
                    "panel.run"
                },
            ),
            theme(pal::DIM),
            LEFT + MIDDLE,
            10.5,
            2,
        );
        // a section under the pointer: its path, status and checks
        if let Some((px, _)) = ptr.at.filter(|&(x, y)| y >= a.sect_t && y < a.sect_b && x >= plot_l)
            && let Some(sh) = scene.sections.iter().find(|sh| {
                let x = px - plot_l;
                x >= sh.x0 - 1.0 && x <= sh.x1.max(sh.x0 + 2.0) + 1.0
            })
        {
            p.texts.push(Text(
                px + 8.0,
                a.sect_b + 2.0,
                sh.tip(s.lang),
                theme(pal::TEXT),
                LEFT + TOP,
                11.0,
                3,
                0.0,
                Some(theme(pal::BG)),
            ));
        }
    }

    // ---------------------------------------------------------------- the tools' bands
    if a.band_b > a.band_t {
        for b in &scene.bands {
            let y0 = a.band_t + 1.0 + b.kind.row() as f32 * BAND_ROW_H;
            let (x0, x1) = ((plot_l + b.x0).max(plot_l), (plot_l + b.x1).min(w));
            let x1 = x1.max(x0 + 2.0);
            let c = match b.kind {
                BandKind::Limits => pal::FAIL,
                BandKind::Pattern => pal::CURSOR_A,
                BandKind::Delays if b.strong => pal::FAIL,
                BandKind::Delays => pal::OK + 2,
            };
            p.rect(
                x0,
                y0,
                x1,
                y0 + BAND_ROW_H - 1.0,
                theme(c),
                if b.current { 1.0 } else { 0.7 },
            );
            if b.current {
                p.outline(x0, y0, x1, y0 + BAND_ROW_H - 1.0, theme(pal::TEXT), 1.0, 1.0);
            }
        }
        p.text(
            6.0,
            (a.band_t + a.band_b) / 2.0,
            tr(s, "bands.title"),
            theme(pal::DIM),
            LEFT + MIDDLE,
            10.0,
            2,
        );
    }

    // ---------------------------------------------------------------- lanes
    lanes(&mut p, s, scene, a, ptr);

    // what the analysis found worth a look: a frame around the lanes and the stretch it is on, its words beside it
    let (ox, oy) = (plot_l, a.lanes_top - ptr.scroll_y);
    p.with_clip([plot_l, a.lanes_top, w, a.h], |p| {
        for f in &scene.findings {
            let c = found_color(f.level);
            let (x0, x1) = (ox + f.x0, ox + f.x1);
            // (one as wide as the view: its frame alone, the waveform's ground left as it is)
            let fill = f.x1.min(vp.width) - f.x0.max(0.0) < 0.9 * vp.width;
            for &(y0, y1) in &f.spans {
                let (y0, y1) = (oy + y0 + 1.0, oy + y1 - 1.0);
                if fill {
                    p.rect(x0, y0, x1, y1, c, if f.current { 0.2 } else { 0.1 });
                }
                p.outline(x0, y0, x1, y1, c, 1.0, if f.current { 2.5 } else { 1.5 });
            }
        }
    });
    for f in scene.findings.iter().filter(|f| !f.label.is_empty()) {
        p.texts.push(Text(
            ox + f.at.0,
            oy + f.at.1,
            f.label.clone(),
            found_color(f.level),
            LEFT + MIDDLE,
            crate::findings::TEXT_PX,
            1,
            0.0,
            Some(theme(pal::BG)),
        ));
    }

    // the selection being dragged
    if let (Some(x0), Some((px, _))) = (ptr.select_from, ptr.at) {
        let (l, r) = (plot_l + x0.min(px - plot_l), plot_l + x0.max(px - plot_l));
        p.with_clip([plot_l, a.lanes_top, w, a.h], |p| {
            p.rect(l, a.lanes_top, r, a.h, theme(pal::ACCENT), 0.15)
        });
    }
    p.vline(plot_l, a.lanes_top, a.h, theme(pal::GRID), 1.0, 1.0);

    // ---------------------------------------------------------------- selection, markers, trigger, cursors, pointer
    p.with_clip([plot_l, a.ruler_t, w, a.h], |p| {
        if let Some((x0, x1)) = scene.selection {
            p.rect(
                plot_l + x0,
                a.lanes_top,
                plot_l + x1.max(x0 + 1.0),
                a.h,
                theme(pal::ACCENT),
                0.10,
            );
        }
        // the item chosen: its time across the lanes, and its row framed where no box of it is drawn
        if let Some(ch) = &scene.chosen {
            let (x0, x1) = (plot_l + ch.x0, plot_l + ch.x1);
            p.rect(x0, a.lanes_top, x1, a.h, theme(pal::SEL), 0.10);
            p.vline(x0, a.lanes_top, a.h, theme(pal::SEL), 0.6, 1.0);
            p.vline(x1, a.lanes_top, a.h, theme(pal::SEL), 0.6, 1.0);
            p.with_clip([plot_l, a.lanes_top, w, a.h], |p| {
                for l in ch.lanes.iter().map(|&i| &scene.lanes[i]) {
                    let y = a.lanes_top - ptr.scroll_y + l.y;
                    let (y0, y1) = (y + 1.0, y + l.lane.height - 1.0);
                    p.outline(x0.max(plot_l - 4.0), y0, x1.min(w + 4.0), y1, theme(pal::SEL), 1.0, 2.0);
                }
            });
        }
        for m in &scene.markers {
            let (c, ca) = match m.color {
                Some(c) => (rgb(c), alpha_of(c)),
                None => (theme(pal::MARKER), 1.0),
            };
            let (x0, x1) = (plot_l + m.x0, plot_l + m.x1);
            let wide = x1 > x0 + 1.0;
            // on a channel: its frame there alone (a point: a line there), and its place on the ruler
            let foot = if m.spans.is_empty() { a.h } else { a.lanes_top };
            if wide {
                p.rect(x0, a.lanes_top, x1, foot, c, ca * 0.08);
                p.vline(x1, a.ruler_t, foot, c, ca * 0.7, 1.0);
            }
            p.vline(x0, a.ruler_t, foot, c, ca, 1.5);
            p.with_clip([plot_l, a.lanes_top, w, a.h], |p| {
                for &(y0, y1) in &m.spans {
                    let oy = a.lanes_top - ptr.scroll_y;
                    let (y0, y1) = (oy + y0 + 1.0, oy + y1 - 1.0);
                    if wide {
                        p.rect(x0, y0, x1, y1, c, ca * 0.12);
                        p.outline(x0, y0, x1, y1, c, ca, 1.5);
                    } else {
                        p.vline(x0, y0, y1, c, ca, 1.5);
                    }
                }
            });
            if m.label.is_empty() {
                continue;
            }
            p.texts.push(Text(
                plot_l + m.label_x + 1.0,
                a.ruler_t,
                m.label.clone(),
                rgb(Rgba::rgb(0, 0, 0)),
                LEFT + TOP,
                11.0,
                0,
                0.0,
                Some(c),
            ));
        }
        // the compared recording's markers: thin lines over the lanes in a colour of their own, their names at the
        // lanes' top (read only: never dragged)
        for m in &scene.ref_markers {
            let c = theme(pal::REF_MARKER);
            let (x0, x1) = (plot_l + m.x0, plot_l + m.x1);
            if x1 > x0 + 1.0 {
                p.rect(x0, a.lanes_top, x1, a.h, c, 0.06);
                p.vline(x1, a.lanes_top, a.h, c, 0.5, 1.0);
            }
            p.vline(x0, a.lanes_top, a.h, c, 0.8, 1.0);
            if m.label.is_empty() {
                continue;
            }
            p.texts.push(Text(
                plot_l + m.label_x + 1.0,
                a.lanes_top + 1.0,
                m.label.clone(),
                rgb(Rgba::rgb(0xff, 0xff, 0xff)),
                LEFT + TOP,
                10.5,
                0,
                0.0,
                Some(c),
            ));
        }
        // a ring capture running: what goes when it stops shaded, a line where what it keeps starts (the desktop
        // app's: the web has no capture yet)
        if let Some((x0, _)) = scene.ring_kept {
            let x = plot_l + x0.clamp(0.0, a.w - plot_l);
            if x > plot_l {
                p.rect(plot_l, a.lanes_top, x, a.h, theme(pal::DIM), 0.12);
            }
            if x0 >= 0.0 {
                p.vline(x, a.ruler_t, a.h, theme(pal::ACCENT), 1.0, 1.0);
                p.text(
                    x + 3.0,
                    a.lanes_top + 1.0,
                    crate::text::tr("live.ring_kept", s.lang),
                    theme(pal::ACCENT),
                    LEFT + TOP,
                    10.5,
                    0,
                );
            }
        }
        // the callouts: a box of text with an arrow to its tip, over the lanes
        let (ox, oy) = (plot_l, a.lanes_top - ptr.scroll_y);
        p.with_clip([plot_l, a.lanes_top, w, a.h], |p| {
            use crate::callouts::{LINE_PX, arrow_from, head};
            for c in &scene.callouts {
                let (col, ca) = match c.color {
                    Some(c) => (rgb(c), alpha_of(c)),
                    None => (theme(pal::ACCENT), 1.0),
                };
                // a range: a band on its line's lane (on the time axis: a strip along the lanes' top), its ends
                // marked
                if let Some((sx0, sx1)) = c.span {
                    let (ly, lh) = c.lane.unwrap_or((0.0, 6.0));
                    let (bx0, bx1, by0, by1) = (ox + sx0, ox + sx1.max(sx0 + 1.0), oy + ly, oy + ly + lh);
                    p.rect(bx0, by0, bx1, by1, col, ca * 0.18);
                    p.seg(bx0, by0, bx0, by1, col, ca, 1.5);
                    p.seg(bx1, by0, bx1, by1, col, ca, 1.5);
                }
                // another arrow's colour: its own, else the callout's
                let own = |m: &crate::scene::ArrowShape| match m.color {
                    Some(x) => (rgb(x), alpha_of(x)),
                    None => (col, ca),
                };
                // its other arrows' ranges, as its first's, each in its arrow's colour
                for m in &c.more {
                    if let Some((sx0, sx1)) = m.span {
                        let (mc, ma) = own(m);
                        let (ly, lh) = m.lane.unwrap_or((0.0, 6.0));
                        let (bx0, bx1, by0, by1) = (ox + sx0, ox + sx1.max(sx0 + 1.0), oy + ly, oy + ly + lh);
                        p.rect(bx0, by0, bx1, by1, mc, ma * 0.18);
                        p.seg(bx0, by0, bx0, by1, mc, ma, 1.5);
                        p.seg(bx1, by0, bx1, by1, mc, ma, 1.5);
                    }
                }
                // an arrow from the box to each tip
                for (t, (ac, aa)) in std::iter::once((c.tip, (col, ca))).chain(c.more.iter().map(|m| (m.tip, own(m)))) {
                    let tip = (ox + t.0, oy + t.1);
                    let f = arrow_from(c.bx, t);
                    p.seg(ox + f.0, oy + f.1, tip.0, tip.1, ac, aa, 1.5);
                    for h in head(f, t, 7.0) {
                        p.seg(tip.0, tip.1, ox + h.0, oy + h.1, ac, aa, 1.5);
                    }
                }
                let [x0, y0, x1, y1] = [ox + c.bx[0], oy + c.bx[1], ox + c.bx[2], oy + c.bx[3]];
                p.rect(x0, y0, x1, y1, theme(pal::BG), 0.92);
                p.outline(x0, y0, x1, y1, col, ca, 1.0);
                // the corner a drag makes it larger or smaller by
                if !a.bare {
                    p.seg(x1 - 7.0, y1 - 2.0, x1 - 2.0, y1 - 7.0, col, ca, 1.0);
                    p.seg(x1 - 4.0, y1 - 2.0, x1 - 2.0, y1 - 4.0, col, ca, 1.0);
                }
                // its text as wrapped to the box (`CalloutShape::lines`)
                for (i, l) in c.lines.iter().enumerate() {
                    p.text(
                        x0 + 5.0,
                        y0 + 3.0 + i as f32 * LINE_PX,
                        l,
                        theme(pal::TEXT),
                        LEFT + TOP,
                        -11.0,
                        1,
                    );
                }
            }
        });
        if let Some(x) = scene.trigger {
            let x = plot_l + x;
            p.vline(x, a.ruler_t, a.h, theme(pal::FAIL), 1.0, 1.0);
            p.text(x + 2.0, a.ruler_b, "T", theme(pal::FAIL), LEFT + BOTTOM, 11.0, 0);
        }
        for (c, x) in &scene.cursors {
            let k = *c as usize;
            let x = plot_l + x;
            let col = theme(pal::CURSOR_A + k);
            p.vline(x, a.ruler_t, a.h, col, 1.0, 1.5);
            p.text(
                x + 3.0,
                a.ruler_b - 1.0,
                if k == 0 { "A" } else { "B" },
                col,
                LEFT + BOTTOM,
                11.0,
                0,
            );
        }
        if let Some(m) = s.cursor_measure() {
            let (xa, xb) = (plot_l + vp.x_of(m.a as f64), plot_l + vp.x_of(m.b as f64));
            let yb = (a.ruler_t + a.ruler_b) / 2.0;
            p.rect(xa.min(xb), yb - 0.5, xa.max(xb), yb + 0.5, theme(pal::ACCENT), 1.0);
            let hz = s.doc.as_ref().map(|d| d.tick_hz).unwrap_or(1.0);
            let axis = s.axis();
            p.text(
                (xa + xb) / 2.0,
                yb,
                format!("Δ {} · {}", axis.duration(m.dt.abs() as f64), fmt_freq(m.freq(hz))),
                theme(pal::ACCENT),
                CENTER + BOTTOM,
                11.0,
                0,
            );
        }
    });
    if let Some(x) = scene.hover.filter(|_| ptr.at.is_some_and(|(x, y)| a.in_plot(x, y))) {
        let x = plot_l + x;
        p.with_clip([plot_l, a.ruler_t, w, a.h], |p| {
            p.vline(x, a.ruler_t, a.h, theme(pal::DIM), 0.6, 1.0)
        });
        // the time under the pointer: on a box of its own in the ruler's strip, never over the waves (its width
        // as a monospace font's of 10.5 px about writes it)
        if let Some((t, _)) = s.hover {
            let label = s.axis().label(t);
            let tw = label.chars().count() as f32 * TIME_CHAR_PX;
            let bx = plot_l + crate::scene::pointer_time_x(x - plot_l, tw + 4.0, w - plot_l);
            p.texts.push(Text(
                bx + 2.0,
                a.ruler_t + 1.0,
                label,
                theme(pal::TEXT),
                LEFT + TOP,
                -10.5,
                0,
                0.0,
                Some(theme(pal::BG)),
            ));
        }
        pointer_tip(&mut p, s, scene, a, a.lanes_top - ptr.scroll_y, ptr.at);
    }
    // a lane's name under the pointer: what is known of it (a channel's use, a layer's items: `lane_tip`; while the
    // channel's card is open there, that says it)
    if let Some((px, py)) = ptr
        .at
        .filter(|(x, y)| !s.screen.card && *x < plot_l && *y >= a.lanes_top)
    {
        let y0 = a.lanes_top - ptr.scroll_y;
        if let Some(tip) = scene
            .lanes
            .iter()
            .find(|l| py >= y0 + l.y && py < y0 + l.y + l.lane.height)
            .and_then(|l| s.lane_tip(&l.lane.kind))
        {
            p.texts.push(Text(
                px + 12.0,
                py + 14.0,
                tip,
                theme(pal::TEXT),
                LEFT + TOP,
                11.5,
                3,
                0.0,
                Some(theme(pal::BG)),
            ));
        }
    }
    if scene.summary_progress < 1.0 {
        p.text(
            w - 6.0,
            a.h - 4.0,
            format!("{} {:.0}%", tr(s, "job.summary"), scene.summary_progress * 100.0),
            theme(pal::DIM),
            RIGHT + BOTTOM,
            11.0,
            0,
        );
    }
    p
}

/// The overview above the ruler: the lines' activity, its marks and the views, the strip of parts, the recording's name.
fn overview(p: &mut Paint, s: &Session, scene: &Scene, a: &Areas, ptr: &PointerView) {
    let (w, plot_l) = (a.w, a.plot_l);
    p.rect(plot_l, a.mm_t, w, a.strip_b, theme(pal::LANE_ALT), 1.0);
    let mm_w = (w - plot_l).max(1.0);
    if let Some(o) = s.overview(mm_w as usize) {
        let h = a.mm_b - a.mm_t - 4.0;
        for (x, &dn) in o.density.iter().enumerate() {
            let xx = plot_l + x as f32;
            if o.unknown.get(x).copied().unwrap_or(false) {
                p.rect(xx, a.mm_t + 2.0, xx + 1.0, a.mm_b - 2.0, theme(pal::UNREAD), 0.3);
            }
            if dn > 0.0 {
                // (the busier, the taller and the brighter)
                p.rect(
                    xx,
                    a.mm_b - 2.0 - dn * h,
                    xx + 1.0,
                    a.mm_b - 2.0,
                    theme(pal::ANALOG),
                    0.3 + 0.6 * dn,
                );
            }
        }
        // the reference: its activity hanging from the top, a line along where it lies
        if let Some(r) = &o.reference {
            let half = (a.mm_b - a.mm_t - 4.0) / 2.0;
            for (x, &dn) in r.density.iter().enumerate() {
                let xx = plot_l + x as f32;
                if r.unknown.get(x).copied().unwrap_or(false) {
                    p.rect(xx, a.mm_t + 2.0, xx + 1.0, a.mm_t + 2.0 + half, theme(pal::UNREAD), 0.2);
                }
                if dn > 0.0 {
                    p.rect(
                        xx,
                        a.mm_t + 2.0,
                        xx + 1.0,
                        a.mm_t + 2.0 + dn * half,
                        theme(pal::ACCENT),
                        0.35,
                    );
                }
            }
            p.rect(
                plot_l + r.x0,
                a.mm_t,
                plot_l + r.x1,
                a.mm_t + 1.5,
                theme(pal::ACCENT),
                0.7,
            );
        }
        // a stretch's share of errors as tall as it is (at least a line): a few among many stay thin
        let tall = |share: f32, most: f32| (most * share.sqrt()).max(1.5);
        let mid = (a.mm_t + a.mm_b) / 2.0;
        for m in &o.marks {
            let (x0, x1) = (plot_l + m.x0, plot_l + m.x1.max(m.x0 + 1.5));
            let (y0, y1, c, al) = match m.kind {
                MarkKind::Error => (a.mm_t + 1.0, a.mm_t + 1.0 + tall(m.share, 6.0), pal::FAIL, 1.0),
                MarkKind::Warn => (a.mm_t + 1.0, a.mm_t + 1.0 + tall(m.share, 6.0), pal::OK + 2, 1.0),
                MarkKind::Unread => (a.mm_t + 7.0, a.mm_t + 7.0 + tall(m.share, 3.0), pal::ERROR, 0.8),
                MarkKind::Ng => (a.mm_t + 1.0, a.mm_b - 1.0, pal::FAIL, 0.35),
                MarkKind::Hit => (a.mm_b - 6.0, a.mm_b, pal::ACCENT, 1.0),
                MarkKind::Marker => (a.mm_t, a.mm_b, pal::MARKER, 0.8),
                MarkKind::Selection => (a.mm_t, a.mm_b, pal::ACCENT, 0.25),
                // a difference of the two: across the middle, where the two halves meet
                MarkKind::Difference => (mid - 4.0, mid + 4.0, pal::OK + 2, 1.0),
                // a hit of the pattern searched for: above the search's hits, in cursor A's colour (it goes there)
                MarkKind::Pattern => (a.mm_b - 12.0, a.mm_b - 6.0, pal::CURSOR_A, 1.0),
                // a failure of a measurement's limit: above the pattern's hits, in the colour of a failure
                MarkKind::Limit => (a.mm_b - 18.0, a.mm_b - 12.0, pal::FAIL, 1.0),
            };
            let x1 = if m.kind == MarkKind::Marker { x0 + 1.0 } else { x1 };
            p.rect(x0, y0, x1, y1, theme(c), al);
        }
        // a ring capture running: what goes when it stops shaded, a line where what it keeps starts (as on the
        // waveform)
        if let Some((x0, _)) = o.ring_kept {
            let x = plot_l + x0.clamp(0.0, mm_w);
            if x > plot_l {
                p.rect(plot_l, a.mm_t, x, a.mm_b, theme(pal::DIM), 0.12);
            }
            p.rect(x, a.mm_t, x + 1.0, a.mm_b, theme(pal::ACCENT), 1.0);
        }
    }
    if let Some(ps) = s.part_strip(mm_w) {
        let over = ptr.at.filter(|&(_, y)| y >= a.mm_b && y < a.strip_b);
        for sp in &ps.spans {
            let (x0, x1) = (plot_l + sp.x0, plot_l + sp.x1.max(sp.x0 + 1.0));
            let (c, al, tip) = match &sp.kind {
                SpanKind::Part { index, current } => (
                    if *current { pal::ANALOG } else { pal::DIM },
                    if *current { 1.0 } else { 0.6 },
                    format!("{} {index}", tr(s, "doc.part")),
                ),
                SpanKind::Gap => (pal::GRID, 1.0, tr(s, "doc.gap")),
                SpanKind::Loss { reason } => (pal::FAIL, 1.0, format!("{}: {reason}", tr(s, "doc.loss"))),
            };
            p.rect(x0, a.mm_b, x1 - 0.5, a.strip_b, theme(c), al);
            if let Some((px, _)) = over
                && px >= x0
                && px <= x1
            {
                p.texts.push(Text(
                    px + 6.0,
                    a.strip_b + 2.0,
                    tip,
                    theme(pal::TEXT),
                    LEFT + TOP,
                    11.0,
                    0,
                    0.0,
                    Some(theme(pal::BG)),
                ));
            }
        }
    }
    let fit = s.overview_fit(mm_w);
    for v in &s.views {
        let (x0, x1) = (plot_l + fit.x_of(v.vp.t0), plot_l + fit.x_of(v.vp.t1()));
        let (x0, x1) = (x0.max(plot_l), x1.max(x0 + 2.0).min(w));
        let mine = v.id == scene.view;
        p.rect(
            x0,
            a.mm_t,
            x1,
            a.mm_b,
            theme(pal::ACCENT),
            if mine { 0.18 } else { 0.06 },
        );
        p.outline(
            x0,
            a.mm_t,
            x1,
            a.mm_b,
            theme(pal::ACCENT),
            if mine { 1.0 } else { 0.4 },
            1.0,
        );
    }
    // a view narrowed: the overview is of the range only, and says so in words
    if let Some(text) = s.shown_text() {
        p.texts.push(Text(
            plot_l + 4.0,
            a.mm_t + 1.0,
            text,
            theme(pal::TEXT),
            LEFT + TOP,
            10.5,
            0,
            mm_w - 8.0,
            Some(theme(pal::LANE_ALT)),
        ));
    }
    if let Some(d) = &s.doc {
        p.texts.push(Text(
            6.0,
            a.strip_b / 2.0,
            d.title.clone(),
            theme(pal::TEXT),
            LEFT + MIDDLE,
            12.0,
            0,
            plot_l - 10.0,
            None,
        ));
    }
}

/// The channel a lane is of (its key).
pub fn channel_key<'a>(s: &'a Session, k: &LaneKind) -> Option<&'a String> {
    let d = s.doc.as_ref()?;
    match k {
        LaneKind::Digital(i) => d.lines.get(*i).map(|l| &l.name),
        LaneKind::Analog(i) => d.analog.get(*i).map(|l| &l.name),
        _ => None,
    }
}

/// Whether a lane is a channel picked (`Session::picked`).
fn is_picked(s: &Session, k: &LaneKind) -> bool {
    let Some(d) = s.doc.as_ref() else { return false };
    let name = match k {
        LaneKind::Digital(i) => d.lines.get(*i).map(|l| &l.name),
        LaneKind::Analog(i) => d.analog.get(*i).map(|l| &l.name),
        _ => None,
    };
    name.is_some_and(|n| s.picked.contains(n))
}

/// The lanes: labels, digital lines, analog, buses, annotations.
fn lanes(p: &mut Paint, s: &Session, scene: &Scene, a: &Areas, ptr: &PointerView) {
    // the channels whose card is open: their labels are shown pressed
    let card = if s.screen.card { s.chan_targets() } else { vec![] };
    let scroll_y = ptr.scroll_y;
    let (w, plot_l) = (a.w, a.plot_l);
    let base_y = a.lanes_top - scroll_y;
    let analysis = s.analysis();
    let label_clip = [0.0, a.lanes_top, plot_l - 2.0, a.h];
    let plot_clip = [plot_l, a.lanes_top, w, a.h];
    let lanes_clip = [0.0, a.lanes_top, w, a.h];
    // each channel's label marks (the trigger's, a warning in words: the core's, as the desktop app draws them)
    let marks = s.lane_marks(&s.chan_table());
    for (li, l) in scene.lanes.iter().enumerate() {
        let y0 = base_y + l.y;
        let h = l.lane.height;
        let (top, bot) = (y0, y0 + h);
        if bot < a.lanes_top || top > a.h {
            continue;
        }
        let cy = (top + bot) / 2.0;
        let (c, ca) = (rgb(l.lane.color), alpha_of(l.lane.color));
        p.with_clip(lanes_clip, |p| {
            if li % 2 == 1
                && matches!(
                    l.content,
                    LaneContent::Digital(_) | LaneContent::Analog { .. } | LaneContent::Bus(_)
                )
            {
                p.rect(0.0, top, w, bot, theme(pal::LANE_ALT), 1.0);
            }
        });
        // the label
        match (&l.lane.kind, &l.content) {
            (LaneKind::Ann { claim, .. }, _) => {
                let name = if l.lane.head {
                    l.lane.label.clone()
                } else {
                    format!("  {}", l.lane.label)
                };
                // a bus's row: its eye hides it (`Session::row_eye`); the bus's first row says how many are hidden,
                // a press there shows them (`row_more`), where a channel's label has its trigger's mark
                let eye = !a.bare && h >= MARKS_MIN_H && s.row_eye(&l.lane).is_some();
                let more = if eye { s.row_more(&l.lane).map(|m| m.0) } else { None };
                // (its name up to them, never under them)
                let clip = match (eye, &more) {
                    (_, Some(_)) => 5,
                    (true, None) => 6,
                    _ => 2,
                };
                p.text(14.0, cy, name, theme(pal::DIM), LEFT + MIDDLE, 11.0, clip);
                // (the speed its ends are set to, in the ink of a value: "UART 108300")
                if !l.lane.tag.is_empty() {
                    p.text(
                        4.0,
                        cy,
                        l.lane.tag.clone(),
                        theme(pal::TEXT),
                        AFTER + LEFT + MIDDLE,
                        11.0,
                        clip,
                    );
                }
                if l.lane.head
                    && let Some(cl) = analysis.and_then(|an| an.claims.get(*claim))
                {
                    let v = verdict(cl.verdict.status());
                    p.with_clip(label_clip, |p| p.rect(3.5, cy - 3.5, 10.5, cy + 3.5, v, 1.0));
                }
                if eye {
                    let right = plot_l - 4.0;
                    p.with_clip(label_clip, |p| {
                        let (ex, d) = (right - MARK_W / 2.0, theme(pal::DIM));
                        p.seg(ex - 6.0, cy, ex, cy - 3.6, d, 1.0, 1.2);
                        p.seg(ex, cy - 3.6, ex + 6.0, cy, d, 1.0, 1.2);
                        p.seg(ex - 6.0, cy, ex, cy + 3.6, d, 1.0, 1.2);
                        p.seg(ex, cy + 3.6, ex + 6.0, cy, d, 1.0, 1.2);
                        p.rect(ex - 1.5, cy - 1.5, ex + 1.5, cy + 1.5, d, 1.0);
                    });
                    if let Some(m) = more {
                        p.text(right - MARK_W * 2.0, cy, m, theme(pal::ACCENT), LEFT + MIDDLE, 11.0, 2);
                    }
                }
            }
            // the compared recording's annotations: its claim's verdict from its own analysis
            (LaneKind::RefAnn { claim, .. }, _) => {
                let name = if l.lane.head {
                    l.lane.label.clone()
                } else {
                    format!("  {}", l.lane.label)
                };
                p.text(14.0, cy, name, theme(pal::DIM), LEFT + MIDDLE, 11.0, 2);
                // (the speed its ends are set to, in the ink of a value: "UART 108300")
                if !l.lane.tag.is_empty() {
                    p.text(
                        4.0,
                        cy,
                        l.lane.tag.clone(),
                        theme(pal::TEXT),
                        AFTER + LEFT + MIDDLE,
                        11.0,
                        2,
                    );
                }
                if l.lane.head
                    && let Some(cl) = s.reference_analysis().and_then(|an| an.claims.get(*claim))
                {
                    let v = verdict(cl.verdict.status());
                    p.with_clip(label_clip, |p| p.rect(3.5, cy - 3.5, 10.5, cy + 3.5, v, 1.0));
                }
            }
            (LaneKind::Unread { .. } | LaneKind::RefUnread { .. }, _) => {}
            // the compared recording's header: a rule over its lanes, its title and alignment across the plot
            (LaneKind::RefHeader, _) => {
                p.with_clip(lanes_clip, |p| p.rect(0.0, top, w, top + 1.5, theme(pal::ACCENT), 1.0));
                p.text(
                    plot_l + 4.0,
                    cy,
                    l.lane.label.clone(),
                    theme(pal::ACCENT),
                    LEFT + MIDDLE,
                    12.0,
                    1,
                );
            }
            (LaneKind::Group(_), LaneContent::Group { collapsed }) => {
                let arrow = if *collapsed { "▷" } else { "▽" };
                p.text(
                    4.0,
                    cy,
                    format!("{arrow} {}", l.lane.label),
                    theme(pal::TEXT),
                    LEFT + MIDDLE,
                    12.0,
                    2,
                );
                p.with_clip(lanes_clip, |p| p.rect(0.0, bot - 1.0, w, bot, c, ca * 0.5));
            }
            _ => {
                p.with_clip(label_clip, |p| p.rect(3.0, top + 4.0, 6.0, bot - 4.0, c, ca));
                // a picked channel's name in the accent (Ctrl+click: picked; dragged with the others)
                let col = if is_picked(s, &l.lane.kind) {
                    pal::ACCENT
                } else if l.lane.thin {
                    // a hidden channel's thin lane: its name, dimmer
                    pal::DIM
                } else {
                    pal::TEXT
                };
                // a channel's: its grip before the name, its marks after it (docs/design.md §6)
                let mark = channel_key(s, &l.lane.kind)
                    .filter(|_| !a.bare)
                    .and_then(|k| marks.iter().find(|m| m.key == *k));
                if mark.is_none() {
                    p.text(10.0, cy, l.lane.label.clone(), theme(col), LEFT + MIDDLE, 12.5, 2);
                    if !l.lane.tag.is_empty() {
                        p.text(
                            4.0,
                            cy,
                            l.lane.tag.clone(),
                            theme(pal::DIM),
                            AFTER + LEFT + MIDDLE,
                            11.0,
                            2,
                        );
                    }
                }
                if let Some(mark) = mark {
                    // its name is pressed for its settings (the card at the label, `chancard`): shown under the
                    // pointer and while its card is open, and by a quiet mark that is always there (a touch screen
                    // has no pointer to rest)
                    let name_r = plot_l - 4.0 - if h >= MARKS_MIN_H { MARK_W * 2.0 } else { 0.0 };
                    let over = ptr
                        .at
                        .is_some_and(|(px, py)| px >= 10.0 + GRIP_W && px < name_r && py >= top && py < bot);
                    let open = card.contains(&mark.key);
                    p.with_clip(label_clip, |p| {
                        if over || open {
                            let a = if open { 0.16 } else { 0.10 };
                            p.rect(8.0 + GRIP_W, top + 1.0, name_r + 2.0, bot - 1.0, theme(pal::ACCENT), a);
                        }
                    });
                    if h >= MARKS_MIN_H {
                        let c = if over || open { pal::TEXT } else { pal::DIM };
                        p.text(plot_l - MORE_X, cy, "⋯", theme(c), CENTER + MIDDLE, 13.0, 2);
                    }
                    p.with_clip(label_clip, |p| {
                        for (dx, dy) in [(0.0, -4.0), (0.0, 0.0), (0.0, 4.0), (4.0, -4.0), (4.0, 0.0), (4.0, 4.0)] {
                            p.rect(10.0 + dx, cy + dy - 1.0, 12.0 + dx, cy + dy + 1.0, theme(pal::DIM), 0.7);
                        }
                    });
                    let x = 10.0 + GRIP_W;
                    // with a warning and room for two rows, the warning under the name; without the room, in the
                    // role's place
                    let two = mark.warn.is_some() && h >= 34.0;
                    let y = if two { cy - 7.0 } else { cy };
                    p.text(x, y, l.lane.label.clone(), theme(col), LEFT + MIDDLE, 12.5, 5);
                    // the roles the analysis gave its line, dimmer, after its name ("(I2C SCL)")
                    if !l.lane.tag.is_empty() && (two || mark.warn.is_none()) {
                        p.text(
                            4.0,
                            y,
                            l.lane.tag.clone(),
                            theme(pal::DIM),
                            AFTER + LEFT + MIDDLE,
                            11.0,
                            5,
                        );
                    }
                    if let Some(w) = &mark.warn {
                        if two {
                            p.text(x, cy + 8.0, w.clone(), theme(pal::OK + 2), LEFT + MIDDLE, 11.0, 5);
                        } else {
                            p.text(5.0, y, w.clone(), theme(pal::OK + 2), AFTER + LEFT + MIDDLE, 11.0, 5);
                        }
                    }
                    if h >= MARKS_MIN_H {
                        let right = plot_l - 4.0;
                        p.with_clip(label_clip, |p| {
                            // the eye: the lane made a thin one of its name (hidden); a thin lane's eye, drawn
                            // closed (the lid's line and its lashes), brings it back
                            let (ex, d) = (right - MARK_W / 2.0, theme(pal::DIM));
                            if mark.hidden {
                                p.seg(ex - 6.0, cy - 1.5, ex - 3.0, cy + 1.0, d, 1.0, 1.2);
                                p.seg(ex - 3.0, cy + 1.0, ex, cy + 2.0, d, 1.0, 1.2);
                                p.seg(ex, cy + 2.0, ex + 3.0, cy + 1.0, d, 1.0, 1.2);
                                p.seg(ex + 3.0, cy + 1.0, ex + 6.0, cy - 1.5, d, 1.0, 1.2);
                                p.seg(ex - 3.5, cy + 1.2, ex - 4.8, cy + 3.8, d, 1.0, 1.2);
                                p.seg(ex, cy + 2.2, ex, cy + 5.0, d, 1.0, 1.2);
                                p.seg(ex + 3.5, cy + 1.2, ex + 4.8, cy + 3.8, d, 1.0, 1.2);
                            } else {
                                p.seg(ex - 6.0, cy, ex, cy - 3.6, d, 1.0, 1.2);
                                p.seg(ex, cy - 3.6, ex + 6.0, cy, d, 1.0, 1.2);
                                p.seg(ex - 6.0, cy, ex, cy + 3.6, d, 1.0, 1.2);
                                p.seg(ex, cy + 3.6, ex + 6.0, cy, d, 1.0, 1.2);
                                p.rect(ex - 1.5, cy - 1.5, ex + 1.5, cy + 1.5, d, 1.0);
                            }
                            // the trigger's mark, where the device open has the line
                            if let Some(t) = mark.trigger {
                                let tx = right - MARK_W * 1.5;
                                let on = t != crate::capture::TrigMark::None;
                                // (a line with none set has no sign of it: its place under the pointer only)
                                let over = ptr.at.is_some_and(|(px, py)| px < plot_l && py >= top && py < bot);
                                if on {
                                    p.rect(tx - 9.0, cy - 9.0, tx + 9.0, cy + 9.0, theme(pal::OK + 2), 0.25);
                                }
                                if on || over {
                                    p.text(
                                        tx,
                                        cy,
                                        if on { mark.glyph } else { crate::chantable::TRIGGER_HINT },
                                        theme(if on { pal::OK + 2 } else { pal::DIM }),
                                        CENTER + MIDDLE,
                                        11.5,
                                        2,
                                    );
                                }
                            }
                        });
                    }
                }
            }
        }
        // the content
        p.with_clip(plot_clip, |p| match &l.content {
            LaneContent::Digital(segs) => {
                bit_cells(p, scene, li, plot_l, top, bot);
                draw_segs(p, segs, plot_l, plot_l, w, top + 4.0, bot - 4.0, c, ca);
                // where its glitch filter hid pulses: a strip along the lane's foot
                for &(_, x0, x1) in scene.hidden.iter().filter(|h| h.0 == li) {
                    p.rect(plot_l + x0, bot - 3.0, plot_l + x1, bot - 1.0, theme(pal::OK + 2), 0.9);
                }
                // where a reading took its bits on this clock: a small arrow at each instant (`reads`)
                for m in scene.reads.iter().filter(|m| m.lane == li) {
                    for k in &m.marks {
                        for (x0, y0, x1, y1) in crate::reads::arrow_rects(plot_l + k.x, cy, m.rise) {
                            p.rect(x0, y0, x1, y1, theme(pal::TEXT), 1.0);
                        }
                    }
                }
                // each bit read of this line, where it was read
                for b in scene.bits.iter().filter(|m| m.lane == li).flat_map(|m| &m.bits) {
                    let col = theme(if b.aside { pal::DIM } else { pal::TEXT });
                    let digit = if b.bit != 0 { "1" } else { "0" };
                    p.text(plot_l + b.x, cy, digit, col, CENTER + MIDDLE, 11.0, 0);
                }
            }
            LaneContent::Analog {
                view,
                min,
                max,
                unit,
                cuts,
            } => {
                let (lo, hi) = (*min, max.max(*min + 1e-6));
                // (values beyond a scale set are drawn at the lane's edge)
                let ymap =
                    |v: f32| (bot - 4.0 - crate::analog::place(v, lo, hi) * (h - 8.0)).clamp(top + 1.0, bot - 1.0);
                // its grid: a line a division, the division's size at the lane's top left
                let (step, lines) = crate::analog::grid(lo as f64, hi as f64, h - 8.0);
                for v in lines {
                    let y = ymap(v as f32);
                    p.rect(plot_l, y, w, y + 1.0, theme(pal::GRID), 0.5);
                }
                bit_cells(p, scene, li, plot_l, top, bot);
                // where the digital line made of it changes: dashes at its thresholds
                for &v in cuts.iter().filter(|v| lo <= **v && **v <= hi) {
                    let y = ymap(v);
                    let mut x = plot_l;
                    while x < w {
                        p.rect(x, y, (x + DASH).min(w), y + 1.0, theme(pal::DIM), 0.8);
                        x += 2.0 * DASH;
                    }
                }
                // (in a picture the trace would run through it, and the lane's range is said beside its name)
                if step > 0.0 && !a.bare {
                    p.texts.push(Text(
                        plot_l + 4.0,
                        top + 1.0,
                        crate::analog::per_div(step, unit),
                        theme(pal::DIM),
                        LEFT + TOP,
                        9.5,
                        4,
                        0.0,
                        None,
                    ));
                }
                match view {
                    AnalogView::Points(pts) => {
                        for run in crate::analog::runs(pts) {
                            for k in run.windows(2) {
                                let (a0, b0) = (k[0], k[1]);
                                p.seg(plot_l + a0.0, ymap(a0.1), plot_l + b0.0, ymap(b0.1), c, ca, 1.5);
                            }
                            // one alone between samples of no value: a dot
                            if let [(x, v)] = run {
                                let (x, y) = (plot_l + x, ymap(*v));
                                p.rect(x - 1.5, y - 1.5, x + 1.5, y + 1.5, c, ca);
                            }
                        }
                    }
                    AnalogView::Bands(bs) => {
                        // the ranges first, those of one height side by side as one; the means over them
                        let span = |b: &Option<crate::analog::Band>| b.map(|b| (ymap(b.max) - 0.5, ymap(b.min) + 0.5));
                        let mut x = 0;
                        for run in bs.chunk_by(|a, b| span(a) == span(b)) {
                            if let Some((y0, y1)) = span(&run[0]) {
                                let xx = plot_l + x as f32;
                                p.rect(xx, y0, xx + run.len() as f32, y1, c, ca * 0.45);
                            }
                            x += run.len();
                        }
                        let mut last: Option<(f32, f32)> = None;
                        for (x, b) in bs.iter().enumerate() {
                            let m = b.as_ref().map(|b| (plot_l + x as f32 + 0.5, ymap(b.mean)));
                            if let (Some(q), Some(m)) = (last, m) {
                                p.seg(q.0, q.1, m.0, m.1, c, ca, 1.0);
                            }
                            last = m;
                        }
                    }
                }
                p.texts.push(Text(
                    plot_l - 4.0,
                    bot - 2.0,
                    format!("{lo:.2}…{hi:.2} {unit}"),
                    theme(pal::DIM),
                    RIGHT + BOTTOM,
                    9.5,
                    2,
                    0.0,
                    None,
                ));
            }
            LaneContent::Bus(segs) => {
                let (y0, y1) = (top + 3.0, bot - 3.0);
                for (b, text) in segs {
                    let (x0, x1) = ((plot_l + b.x0).max(plot_l), (plot_l + b.x1).min(w));
                    match b.value {
                        Some(_) => {
                            p.rect(x0 + 1.0, y0, x1 - 1.0, y0 + 1.2, c, ca);
                            p.rect(x0 + 1.0, y1 - 1.2, x1 - 1.0, y1, c, ca);
                            p.rect(x0, y0, x0 + 1.2, y1, c, ca);
                            if let Some(t) = text {
                                p.texts.push(Text(
                                    (x0 + x1) / 2.0,
                                    cy,
                                    t.clone(),
                                    theme(pal::TEXT),
                                    CENTER + MIDDLE,
                                    -11.0,
                                    1,
                                    x1 - x0 - 2.0,
                                    None,
                                ));
                            }
                        }
                        None => p.rect(x0, y0, x1.max(x0 + 1.0), y1, c, ca * 0.6),
                    }
                }
            }
            LaneContent::Ann(boxes) => {
                let (y0, y1) = (top + 1.5, bot - 1.5);
                for b in boxes {
                    let (x0, x1) = ((plot_l + b.x0).max(plot_l), (plot_l + b.x1).min(w));
                    let fill = status(b.status);
                    if let Some(x) = b.at {
                        // an event at an instant: its mark, as the core gives it
                        for (m0, n0, m1, n1) in crate::scene::mark_rects(plot_l + x, y0, y1) {
                            if m1 > plot_l && m0 < w {
                                p.rect(m0.max(plot_l), n0, m1.min(w), n1, fill, 1.0);
                            }
                        }
                    } else if b.row.is_some() {
                        p.rect(x0, y0, x1, y1, fill, 1.0);
                        p.rect(x0, y0, x0 + 1.0, y1, theme(pal::TEXT), 0.35);
                    } else {
                        // a merge: drawn as read well, its bad items' share in their colours from the bottom, each
                        // as tall as its share (at least a line)
                        let x1 = x1.max(x0 + 1.0);
                        let (b0, b1) = (y0 + 3.0, y1 - 3.0);
                        let base = if b.tally.bad() == b.count {
                            fill
                        } else {
                            status(Status::Ok)
                        };
                        p.rect(x0, b0, x1, b1, base, 0.85);
                        let mut bottom = b1;
                        for (st, share) in b.tally.shares(b.count) {
                            let h = ((b1 - b0) * share).max(1.5).min(bottom - b0);
                            p.rect(x0, bottom - h, x1, bottom, status(st), 1.0);
                            bottom -= h;
                        }
                    }
                    if b.hit {
                        p.outline(x0, y0, x1, y1, theme(pal::ACCENT), 1.0, 2.0);
                    }
                    if b.selected {
                        p.outline(x0 - 1.0, y0 - 1.0, x1 + 1.0, y1 + 1.0, theme(pal::SEL), 1.0, 2.0);
                    }
                    if let Some(t) = &b.text {
                        let (t, col) = if b.row.is_none() {
                            (format!("×{t}"), pal::DIM)
                        } else {
                            (t.clone(), pal::TEXT)
                        };
                        let (t0, t1) = b.text_span();
                        let (t0, t1) = ((plot_l + t0).max(plot_l), (plot_l + t1).min(w));
                        p.texts.push(Text(
                            (t0 + t1) / 2.0,
                            cy,
                            t,
                            theme(col),
                            CENTER + MIDDLE,
                            -11.0,
                            1,
                            t1 - t0 - 2.0,
                            None,
                        ));
                    }
                }
            }
            LaneContent::Unread(spans) => {
                for (x0, x1) in spans {
                    let l = (plot_l + x0).max(plot_l);
                    p.rect(
                        l,
                        top + 1.0,
                        (plot_l + x1).min(w).max(plot_l + x0 + 1.0),
                        bot - 1.0,
                        theme(pal::ERROR),
                        0.8,
                    );
                }
                p.text(14.0, cy, tr(s, "flag.unread"), theme(pal::DIM), LEFT + MIDDLE, 8.5, 2);
            }
            LaneContent::Group { .. } => {}
            // a hidden channel's thin lane: a hairline where its waveform would be
            LaneContent::Thin => p.rect(plot_l, cy.round(), w, cy.round() + 1.0, c, ca * 0.3),
        });
    }
}

/// The pulse under the pointer, or the item under it, beside the pointer.
fn pointer_tip(p: &mut Paint, s: &Session, scene: &Scene, a: &Areas, lanes_y0: f32, at: Option<(f32, f32)>) {
    let Some((px, py)) = at else { return };
    let axis = s.axis();
    let hz = s.doc.as_ref().map(|d| d.tick_hz).unwrap_or(1.0);
    let lane = scene
        .lanes
        .iter()
        .find(|l| py >= lanes_y0 + l.y && py < lanes_y0 + l.y + l.lane.height);
    let mut text = None;
    let mut below = py + 14.0;
    if let Some(pu) = s.hover_pulse() {
        let mut t = format!("{} {}", if pu.level == 1 { "H" } else { "L" }, tr(s, "m.width"));
        if let Some(w) = pu.width() {
            t += &format!(" {}", axis.duration(w as f64));
        }
        if let Some(per) = pu.period() {
            t += &format!(
                "\n{} {} · {} · {} {:.1}%",
                tr(s, "m.period"),
                axis.duration(per as f64),
                fmt_freq(hz / per as f64),
                tr(s, "m.duty"),
                pu.duty().unwrap_or(0.0) * 100.0
            );
        }
        if let Some(l) = lane {
            below = lanes_y0 + l.y + l.lane.height + 2.0;
            if let (Some(t0), Some(t1)) = (pu.prev, pu.next) {
                let (xa, xb) = (
                    a.plot_l + scene.viewport.x_of(t0 as f64),
                    a.plot_l + scene.viewport.x_of(t1 as f64),
                );
                let yb = lanes_y0 + l.y + 2.0;
                p.with_clip([a.plot_l, a.lanes_top, a.w, a.h], |p| {
                    p.rect(xa, yb - 1.0, xb, yb + 1.0, theme(pal::ACCENT), 1.0)
                });
            }
        }
        text = Some(t);
    } else if let Some(LaneContent::Ann(boxes)) = lane.map(|l| &l.content) {
        let x = px - a.plot_l;
        // the main recording's item, or the reference's on the main one's time
        if let (Some(b), Some(kind)) = (crate::scene::ann_box_at(boxes, x), lane.map(|l| &l.lane.kind))
            && let Some(row) = b.row
        {
            text = s.item_tip(&b.lane_of(kind), row);
        }
    }
    // a mark where a bit was read, or the bit, under the pointer: what was read there, before the pulse's
    if let Some(li) = lane.and_then(|l| scene.lanes.iter().position(|o| std::ptr::eq(o, l)))
        && let Some(said) = crate::reads::said_at(scene, li, px - a.plot_l)
    {
        text = Some(match text {
            Some(t) => format!("{said}\n{t}"),
            None => said.to_string(),
        });
    }
    // in the frame of what was found worth a look: its words first
    if let Some(f) = crate::findings::at(&scene.findings, px - a.plot_l, py - lanes_y0) {
        text = Some(match text {
            Some(t) => format!("{}\n{t}", f.said),
            None => f.said.clone(),
        });
    }
    let Some(t) = text else { return };
    // placed by the frontend: right of the pointer, kept inside the panel (it measures the text)
    p.texts.push(Text(
        px + 12.0,
        below.min(a.h - 4.0),
        t,
        theme(pal::TEXT),
        LEFT + TOP,
        11.5,
        3,
        0.0,
        Some(theme(pal::BG)),
    ));
}
