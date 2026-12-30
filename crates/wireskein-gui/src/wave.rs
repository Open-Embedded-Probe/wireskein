//! A waveform view: the overview (activity, errors, NG, hits, markers, the views' windows; parts, gaps and losses
//! along the whole recording), the ruler, the test run's sections, then the session's lanes (digital lines as one
//! mesh, analog bands, bus values, annotation bands with their confidence, unread activity, group heads), the
//! markers, cursors, selection, trigger and the pointer's pulse. Every change is a command to the session; only
//! the drag's inertia, the lanes' scroll and what is being dragged are kept here.

use crate::app::{Ctx, P_MINIMAP, P_WAVE};
use crate::theme::{Pal, rgba};
use eframe::egui::{self, Align2, Color32, FontId, Mesh, Pos2, Rect, Sense, Shape, Stroke, pos2};
use std::sync::Arc;
use std::time::Instant;
use wireskein_view::Viewport;
use wireskein_view::analog::AnalogView;
use wireskein_view::ann::Status;
use wireskein_view::bands::{BandKind, BandShape};
use wireskein_view::callouts::CalloutId;
use wireskein_view::command::{Command, Cursor, UiAction, ViewId};
use wireskein_view::detail::Subject;
use wireskein_view::layout::{LaneKind, RowKey};
use wireskein_view::markers::MarkerId;
use wireskein_view::overview::{MarkKind, SpanKind};
use wireskein_view::scene::{CalloutPart, CalloutShape, LaneContent, Scene};
use wireskein_view::shapes::Seg;
use wireskein_view::time::TimeBase;
use wireskein_view::{Session, Tick};

pub const LABEL_W: f32 = 196.0;
/// The room at the right of a channel's label for the mark that its settings open, its trigger's mark and its eye.
const MARKS_W: f32 = 60.0;
/// The room at the left of a channel's name for its grip.
const GRIP_W: f32 = 12.0;
pub const MINIMAP_H: f32 = 34.0;
const STRIP_H: f32 = 6.0;
pub const RULER_H: f32 = 26.0;
const SECT_H: f32 = 19.0;
/// a row of the tools' bands (`bands`): limits' failures, pattern hits, delays out of line
const BAND_ROW_H: f32 = 5.0;
const BANDS_H: f32 = BAND_ROW_H * 3.0 + 2.0;
/// the pixels a marker or cursor is grabbed across
const GRAB_PX: f32 = 5.0;

/// What a view keeps of its own between frames (not the session's: input in progress and looks).
#[derive(Default)]
pub struct WaveUi {
    /// inertia after a drag, pixels a second
    vel: f32,
    drag_hist: Vec<(f64, f32)>,
    select_from: Option<(f32, bool)>,
    scroll_y: f32,
    grab: Option<Grab>,
    row_drag: Option<(RowKey, f32)>,
    /// an analog line's vertical scale dragged (Alt): its name and its scale's height in pixels
    analog_drag: Option<(String, f32)>,
    /// which other recording (`Session::other`) is moved in time by its header
    ref_drag: Option<usize>,
    on_minimap: bool,
    /// the callouts as last drawn (what the pointer takes), and the one dragged: its box, or its arrow's tip
    callouts: Vec<CalloutShape>,
    callout_drag: Option<(CalloutId, CalloutPart)>,
    /// a callout's text edited in place (a double click on its box): its id, the text typed, and whether its box is
    /// still to take the focus
    edit_callout: Option<(CalloutId, String, bool)>,
    /// the overview drawn, kept while its key holds
    overview: Option<OverviewDrawn>,
    /// a finger held still on the lanes past `HOLD_S`: a drag from there selects a range (`input`)
    touch_hold: bool,
}

/// How long a finger is held still on the lanes before a drag selects a range (seconds; egui's own long touch,
/// held on to 0.8 s, opens the menu).
pub const HOLD_S: f64 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Grab {
    Marker(MarkerId),
    Cursor(Cursor),
}
/// The overview as drawn: its key, its mesh, the strip's spans with their tips.
type OverviewDrawn = (OverviewKey, Arc<Mesh>, Vec<(f32, f32, String)>);

#[derive(Clone, Debug, PartialEq)]
struct OverviewKey {
    lines: (u64, u64),
    rect: [u32; 4],
    summary: u32,
    analysis: usize,
    hits: (usize, Option<usize>),
    markers: (usize, i64),
    selection: Option<(Tick, Tick)>,
    run: usize,
    /// the other recordings: each one's lines (`Document::lines_id`), summaries, offset and scale
    others: Vec<((u64, u64), u32, u64, u64)>,
    /// the differences found (their number + 1) and their tolerance
    differences: (usize, u64),
    /// the pattern's hits (their number + 1)
    pattern: u64,
    /// a ring capture's kept stretch's start
    ring: Option<i64>,
    dark: bool,
}

/// A text of a lane's label, its left middle at `at`, up to `end`: cut with "…" where there is no room for all of it
/// (nothing where not even two characters fit). Where it ends.
fn label_text(painter: &egui::Painter, at: egui::Pos2, text: &str, size: f32, c: Color32, end: f32) -> f32 {
    let font = FontId::proportional(crate::theme::px(size));
    let room = end - at.x;
    let mut g = painter.layout_no_wrap(text.to_string(), font.clone(), c);
    if g.size().x > room {
        if room < g.size().y * 1.5 {
            return at.x;
        }
        let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), font, c);
        job.wrap = egui::text::TextWrapping::truncate_at_width(room);
        g = painter.layout_job(job);
    }
    let w = g.size().x;
    painter.galley(at - egui::vec2(0.0, g.size().y / 2.0), g, c);
    at.x + w
}

fn rect_x(mesh: &mut Mesh, x0: f32, x1: f32, y0: f32, y1: f32, c: Color32) {
    if x1 > x0 && y1 > y0 {
        mesh.add_colored_rect(Rect::from_min_max(pos2(x0, y0), pos2(x1, y1)), c);
    }
}

/// Where the bits read of lane `li` begin by the sender's clock (`reads::BitMarks::cells`): dashes down the lane `r`.
fn bit_cells(mesh: &mut Mesh, scene: &wireskein_view::scene::Scene, li: usize, r: Rect, c: Color32) {
    for x in wireskein_view::reads::cells_on(&scene.bits, li) {
        let x = (r.left() + x).round();
        for (y0, y1) in wireskein_view::reads::cell_strokes(r.top() + 1.0, r.bottom() - 1.0) {
            rect_x(mesh, x, x + 1.0, y0, y1, c);
        }
    }
}

/// A line's shapes into the mesh at x = left + seg.x, clipped to [cl, cr] (as the prototype draws them: edges
/// closer than 2 px one solid block, a stretch of busy blocks its two level lines once).
#[allow(clippy::too_many_arguments)]
fn draw_segs(
    mesh: &mut Mesh,
    segs: &[Seg],
    left: f32,
    cl: f32,
    cr: f32,
    y_hi: f32,
    y_lo: f32,
    c: Color32,
    unk: Color32,
) {
    let th = 1.5;
    let px = |x: f32| (left + x).clamp(cl, cr);
    let mut edges: Option<(f32, f32, u32)> = None;
    let mut busy: Option<(f32, f32)> = None;
    let flush_edges = |mesh: &mut Mesh, e: &mut Option<(f32, f32, u32)>| {
        if let Some((a, b, _)) = e.take() {
            rect_x(mesh, a - 0.5, b + 0.6, y_hi - th / 2.0, y_lo + th / 2.0, c);
        }
    };
    let flush_busy = |mesh: &mut Mesh, s: &mut Option<(f32, f32)>| {
        if let Some((a, b)) = s.take() {
            rect_x(mesh, a, b, y_hi - th / 2.0, y_hi + th / 2.0, c);
            rect_x(mesh, a, b, y_lo - th / 2.0, y_lo + th / 2.0, c);
        }
    };
    for s in segs {
        match *s {
            Seg::Run { x0, x1, high } => {
                let (a, b) = (px(x0), px(x1).max(px(x0) + 0.5));
                if edges.is_some() && b - a < 2.0 {
                    continue;
                }
                flush_edges(mesh, &mut edges);
                flush_busy(mesh, &mut busy);
                let y = if high { y_hi } else { y_lo };
                rect_x(mesh, a, b, y - th / 2.0, y + th / 2.0, c);
            }
            Seg::Edge { x } => {
                let x = px(x);
                if x > cl && x < cr {
                    flush_busy(mesh, &mut busy);
                    edges = match edges {
                        Some((a, b, k)) if x - b < 2.0 => Some((a, x, k + 1)),
                        mut other => {
                            flush_edges(mesh, &mut other);
                            Some((x, x, 1))
                        }
                    };
                }
            }
            Seg::Busy { x0, x1, density } => {
                flush_edges(mesh, &mut edges);
                let (a, b) = (px(x0), px(x1).max(px(x0) + 1.0));
                rect_x(mesh, a, b, y_hi, y_lo, c.gamma_multiply(0.30 + 0.65 * density));
                busy = match busy {
                    Some((sa, sb)) if a - sb < 0.5 => Some((sa, b.max(sb))),
                    mut other => {
                        flush_busy(mesh, &mut other);
                        Some((a, b))
                    }
                };
            }
            Seg::Unknown { x0, x1 } => {
                flush_edges(mesh, &mut edges);
                flush_busy(mesh, &mut busy);
                rect_x(mesh, px(x0), px(x1), y_hi, y_lo, unk);
            }
        }
    }
    flush_edges(mesh, &mut edges);
    flush_busy(mesh, &mut busy);
}

fn overview_key(s: &Session, rect: Rect, dark: bool) -> Option<OverviewKey> {
    let d = s.doc.as_ref()?;
    let bits = |f: f32| f.to_bits();
    Some(OverviewKey {
        lines: d.lines_id(),
        rect: [
            bits(rect.left()),
            bits(rect.top()),
            bits(rect.width()),
            bits(rect.height()),
        ],
        summary: (d.summary_progress() * 4096.0) as u32,
        analysis: d.analysis.as_ref().map(|a| a as *const _ as usize).unwrap_or(0),
        hits: (s.search.count, s.search.cur),
        // (those drawn, and the range shown they and everything else are drawn within)
        markers: (
            d.markers.iter().filter(|m| s.marker_drawn(m)).count(),
            d.markers
                .iter()
                .filter(|m| s.marker_drawn(m))
                .map(|m| m.t ^ m.end.unwrap_or(0))
                .sum::<i64>()
                .wrapping_add(d.bounds().0.wrapping_mul(31))
                .wrapping_add(d.bounds().1),
        ),
        selection: s.selection,
        run: s.run.as_ref().map(|r| r.sections.len() + 1).unwrap_or(0),
        others: s
            .others()
            .map(|(_, r)| {
                (
                    r.doc.lines_id(),
                    (r.doc.summary_progress() * 4096.0) as u32,
                    r.offset.to_bits(),
                    r.scale.to_bits(),
                )
            })
            .collect(),
        differences: s
            .differences
            .as_ref()
            .map(|d| (d.items.len() + 1, d.tolerance.to_bits()))
            .unwrap_or((0, 0)),
        pattern: s.pattern.found.as_ref().map(|f| f.count + 1).unwrap_or(0),
        ring: s.ring_kept().map(|(a, _)| a),
        dark,
    })
}

/// The overview's mesh: activity as bars, its marks above and below, the strip of parts, gaps and losses under it.
fn overview_mesh(s: &Session, mm: Rect, strip: Rect, pal: &Pal) -> (Mesh, Vec<(f32, f32, String)>) {
    let mut mesh = Mesh::default();
    let mut tips = vec![];
    let w = mm.width().max(1.0);
    if let Some(o) = s.overview(w as usize) {
        let h = mm.height() - 4.0;
        for (x, &dn) in o.density.iter().enumerate() {
            let x = mm.left() + x as f32;
            if o.unknown.get((x - mm.left()) as usize).copied().unwrap_or(false) {
                rect_x(
                    &mut mesh,
                    x,
                    x + 1.0,
                    mm.top() + 2.0,
                    mm.bottom() - 2.0,
                    pal.unread.gamma_multiply(0.3),
                );
            }
            if dn > 0.0 {
                rect_x(
                    &mut mesh,
                    x,
                    x + 1.0,
                    mm.bottom() - 2.0 - dn * h,
                    mm.bottom() - 2.0,
                    // (the busier, the taller and the brighter)
                    pal.analog.gamma_multiply(0.3 + 0.6 * dn),
                );
            }
        }
        // the reference: its activity hanging from the top, a line along where it lies
        if let Some(r) = &o.reference {
            let half = (mm.height() - 4.0) / 2.0;
            for (x, &dn) in r.density.iter().enumerate() {
                let x = mm.left() + x as f32;
                if r.unknown.get((x - mm.left()) as usize).copied().unwrap_or(false) {
                    rect_x(
                        &mut mesh,
                        x,
                        x + 1.0,
                        mm.top() + 2.0,
                        mm.top() + 2.0 + half,
                        pal.unread.gamma_multiply(0.2),
                    );
                }
                if dn > 0.0 {
                    rect_x(
                        &mut mesh,
                        x,
                        x + 1.0,
                        mm.top() + 2.0,
                        mm.top() + 2.0 + dn * half,
                        pal.accent.gamma_multiply(0.35),
                    );
                }
            }
            rect_x(
                &mut mesh,
                mm.left() + r.x0,
                mm.left() + r.x1,
                mm.top(),
                mm.top() + 1.5,
                pal.accent.gamma_multiply(0.7),
            );
        }
        // a stretch's share of errors as tall as it is (at least a line): a few among many stay thin
        let tall = |share: f32, most: f32| (most * share.sqrt()).max(1.5);
        for m in &o.marks {
            let (a, b) = (mm.left() + m.x0, mm.left() + m.x1.max(m.x0 + 1.5));
            let (y0, y1, c) = match m.kind {
                MarkKind::Error => (mm.top() + 1.0, mm.top() + 1.0 + tall(m.share, 6.0), pal.fail),
                MarkKind::Warn => (mm.top() + 1.0, mm.top() + 1.0 + tall(m.share, 6.0), pal.warn),
                MarkKind::Unread => (
                    mm.top() + 7.0,
                    mm.top() + 7.0 + tall(m.share, 3.0),
                    pal.error.gamma_multiply(0.8),
                ),
                MarkKind::Ng => (mm.top() + 1.0, mm.bottom() - 1.0, pal.fail.gamma_multiply(0.35)),
                MarkKind::Hit => (mm.bottom() - 6.0, mm.bottom(), pal.accent),
                MarkKind::Marker => (mm.top(), mm.bottom(), pal.marker.gamma_multiply(0.8)),
                MarkKind::Selection => (mm.top(), mm.bottom(), pal.accent.gamma_multiply(0.25)),
                // a difference of the two: across the middle, where the two halves meet
                MarkKind::Difference => (mm.center().y - 4.0, mm.center().y + 4.0, pal.warn),
                // a hit of the pattern searched for: above the search's hits, in cursor A's colour (it goes there)
                MarkKind::Pattern => (mm.bottom() - 12.0, mm.bottom() - 6.0, pal.cursor[0]),
                // a failure of a measurement's limit: above the pattern's hits, in the colour of a failure
                MarkKind::Limit => (mm.bottom() - 18.0, mm.bottom() - 12.0, pal.fail),
            };
            let b = if m.kind == MarkKind::Marker { a + 1.0 } else { b };
            rect_x(&mut mesh, a, b, y0, y1, c);
        }
        // a ring capture running: what goes when it stops shaded, a line where what it keeps starts (as on the
        // waveform)
        if let Some((x0, _)) = o.ring_kept {
            let x = mm.left() + x0.clamp(0.0, w);
            if x > mm.left() {
                rect_x(
                    &mut mesh,
                    mm.left(),
                    x,
                    mm.top(),
                    mm.bottom(),
                    pal.dim.gamma_multiply(0.12),
                );
            }
            rect_x(&mut mesh, x, x + 1.0, mm.top(), mm.bottom(), pal.accent);
        }
    }
    if let Some(ps) = s.part_strip(strip.width()) {
        for sp in &ps.spans {
            let (a, b) = (strip.left() + sp.x0, strip.left() + sp.x1.max(sp.x0 + 1.0));
            let (c, tip) = match &sp.kind {
                SpanKind::Part { index, current } => (
                    if *current {
                        pal.analog
                    } else {
                        pal.dim.gamma_multiply(0.6)
                    },
                    format!("{} {index}", s.tr("doc.part")),
                ),
                SpanKind::Gap => (pal.grid, s.tr("doc.gap").to_string()),
                SpanKind::Loss { reason } => (pal.fail, format!("{}: {reason}", s.tr("doc.loss"))),
            };
            rect_x(&mut mesh, a, b - 0.5, strip.top(), strip.bottom(), c);
            tips.push((a, b, tip));
        }
    }
    (mesh, tips)
}

trait Tr {
    fn tr<'k>(&self, key: &'k str) -> &'k str;
}
impl Tr for Session {
    fn tr<'k>(&self, key: &'k str) -> &'k str {
        wireskein_view::text::tr(key, self.lang)
    }
}

/// The view's bar: fit, zoom, back, the lanes' height, the time base, linked and following, the scale (wrapped onto
/// a second row in a narrow panel, the waves keeping the panel's width).
fn bar(ui: &mut egui::Ui, cx: &mut Ctx, view: ViewId) {
    let s = &*cx.s;
    let Some(v) = s.view_by(view).cloned() else { return };
    let mut cmds = vec![];
    ui.horizontal_wrapped(|ui| {
        let tr = |k: &'static str| wireskein_view::text::tr(k, s.lang);
        let key = |id: &str| {
            s.keymap
                .keys_of(id)
                .first()
                .map(|k| {
                    format!(
                        "{} ({k})",
                        wireskein_view::command::info(id).map(|c| c.label(s.lang)).unwrap_or(id)
                    )
                })
                .unwrap_or_else(|| {
                    wireskein_view::command::info(id)
                        .map(|c| c.label(s.lang))
                        .unwrap_or(id)
                        .into()
                })
        };
        if ui.small_button("↔").on_hover_text(key("view.fit")).clicked() {
            cmds.push(Command::Fit);
        }
        // an oscilloscope's autoset (by the first analog line shown, else the first digital one)
        if s.doc
            .as_ref()
            .is_some_and(|d| !d.analog.is_empty() || !d.lines.is_empty())
            && ui.small_button("≈").on_hover_text(key("view.autoset")).clicked()
        {
            cmds.push(Command::FocusView(view));
            cmds.push(Command::Autoset);
        }
        if ui.small_button("−").on_hover_text(key("view.zoom_out")).clicked() {
            cmds.push(Command::ZoomOut);
        }
        if ui.small_button("+").on_hover_text(key("view.zoom_in")).clicked() {
            cmds.push(Command::ZoomIn);
        }
        if ui
            .add_enabled(!v.back.is_empty(), egui::Button::new("←").small())
            .on_hover_text(key("view.back"))
            .clicked()
        {
            cmds.push(Command::ViewBack);
        }
        ui.separator();
        // the lanes' height: lower, the scale now, taller, "Auto" (pressed while fitted to the view): the field is
        // there fitted or not, so the line does not change its width (`ribbon::lane_height_ui`, the band's too)
        ui.label(egui::RichText::new(tr("ui.lanes")).color(cx.u.pal.dim));
        cmds.extend(crate::ribbon::lane_height_ui(ui, s, "bar"));
        ui.separator();
        let tb = s.time_base;
        let name = |b: TimeBase| match b {
            TimeBase::Start => tr("tb.start").to_string(),
            TimeBase::Shown => tr("tb.shown").to_string(),
            TimeBase::Trigger => tr("tb.trigger").to_string(),
            TimeBase::Marker(id) => {
                let n = s
                    .doc
                    .as_ref()
                    .and_then(|d| d.markers.get(id))
                    .map(|m| m.name.clone())
                    .unwrap_or_default();
                format!("{} {n}", tr("tb.marker"))
            }
            TimeBase::Clock => tr("tb.clock").to_string(),
            TimeBase::Wall => tr("tb.wall").to_string(),
        };
        let r = egui::ComboBox::from_id_salt(("tb", view.0))
            .selected_text(name(tb))
            .width(140.0)
            .show_ui(ui, |ui| {
                let wall = s.doc.as_ref().is_some_and(|d| d.wall_ns().is_some());
                let trig = s.doc.as_ref().is_some_and(|d| d.part_info().trigger_tick.is_some());
                for (b, ok) in [
                    (TimeBase::Start, true),
                    (TimeBase::Shown, s.doc.as_ref().is_some_and(|d| d.shown.is_some())),
                    (TimeBase::Trigger, trig),
                    (TimeBase::Clock, true),
                    (TimeBase::Wall, wall),
                ] {
                    if ui.add_enabled(ok, egui::Button::selectable(tb == b, name(b))).clicked() {
                        cmds.push(Command::SetTimeBase(b));
                    }
                }
                if let Some(d) = &s.doc {
                    for m in d.markers.iter() {
                        let b = TimeBase::Marker(m.id);
                        if ui.selectable_label(tb == b, name(b)).clicked() {
                            cmds.push(Command::SetTimeBase(b));
                        }
                    }
                }
            });
        crate::panels::read_as(ui, &r.response, tr("a11y.time_base"));
        // (with more than one view)
        if s.views.len() > 1 {
            ui.separator();
            let mut linked = v.linked;
            if ui
                .checkbox(&mut linked, tr("ui.linked"))
                .on_hover_text(tr("ui.linked_tip"))
                .changed()
            {
                cmds.push(Command::LinkView { view, linked });
            }
            if ui.small_button("×").on_hover_text(tr("ui.close_view")).clicked() {
                cmds.push(Command::CloseView(view));
            }
        }
        ui.separator();
        crate::tools::span_field(ui, s, &mut cx.t.tools, view, &mut cmds);
        if s.doc.is_some() {
            let axis = s.axis();
            ui.label(
                egui::RichText::new(format!(
                    "{} / px · {}",
                    axis.duration(v.vp.tpp),
                    axis.duration(v.vp.span())
                ))
                .color(cx.u.pal.dim)
                .small(),
            );
            if let Some(dl) = axis.date_label(v.vp.t0) {
                ui.label(egui::RichText::new(dl).color(cx.u.pal.dim).small());
            }
        }
    });
    for c in cmds {
        cx.run(c);
    }
}

/// A waveform view's panel.
pub fn show(ui: &mut egui::Ui, cx: &mut Ctx, view: ViewId) {
    let t_start = Instant::now();
    if cx.s.doc.is_none() {
        crate::panels::nothing_open(ui, cx);
        return;
    }
    bar(ui, cx, view);
    // (what is written on the names' column is in the window's own colours, `side`)
    let (pal, side) = (cx.u.pal.on_waveform(), cx.u.pal);
    let avail = ui.available_rect_before_wrap();
    let (resp, painter) = ui.allocate_painter(avail.size(), Sense::click_and_drag());
    let rect = resp.rect;
    cx.t.wave_rects.insert(view.0, rect);
    painter.rect_filled(rect, 0.0, pal.bg);
    let plot_l = rect.left() + LABEL_W;
    // the names' column: a part of what is around the waveform, which is the brightest of the light theme
    painter.rect_filled(
        Rect::from_min_max(rect.min, pos2(plot_l, rect.bottom())),
        0.0,
        side.side,
    );
    let plot_w = (rect.right() - plot_l).max(10.0);
    if cx.s.view_by(view).is_some_and(|v| (v.vp.width - plot_w).abs() > 0.5) {
        cx.run(Command::ResizeView { view, width: plot_w });
    }
    let has_run = !cx.s.run_sections().is_empty();
    let top = rect.top();
    let mm = Rect::from_min_max(pos2(plot_l, top), pos2(rect.right(), top + MINIMAP_H - STRIP_H));
    let strip = Rect::from_min_max(pos2(plot_l, mm.bottom()), pos2(rect.right(), top + MINIMAP_H));
    let ruler = Rect::from_min_max(
        pos2(plot_l, strip.bottom()),
        pos2(rect.right(), strip.bottom() + RULER_H),
    );
    let sect = Rect::from_min_max(
        pos2(plot_l, ruler.bottom()),
        pos2(rect.right(), ruler.bottom() + if has_run { SECT_H } else { 0.0 }),
    );
    let has_bands = cx.s.has_bands();
    let bands = Rect::from_min_max(
        pos2(plot_l, sect.bottom()),
        pos2(rect.right(), sect.bottom() + if has_bands { BANDS_H } else { 0.0 }),
    );
    let lanes_top = bands.bottom() + 2.0;
    let lanes_rect = Rect::from_min_max(pos2(rect.left(), lanes_top), rect.max);
    let plot = Rect::from_min_max(pos2(plot_l, lanes_top), rect.max);
    let mut st = cx.t.waves.remove(&view.0).unwrap_or_default();
    // the lanes as tall as the view leaves room for, while their height is not set by hand
    if cx.s.fit_lanes(view, plot.height()) {
        ui.ctx().request_repaint();
    }

    input(
        ui,
        cx,
        view,
        &resp,
        &mut st,
        Areas {
            plot_l,
            mm,
            ruler,
            sect,
            bands,
            plot,
            lanes_top,
        },
    );

    // ---------------------------------------------------------------- the scene
    let char_px = ui.fonts_mut(|f| f.glyph_width(&FontId::monospace(crate::theme::px(11.0)), '0'));
    let Some(scene) = cx.s.scene(view, char_px) else {
        cx.t.waves.insert(view.0, st);
        return;
    };
    let vp = scene.viewport;

    // ---------------------------------------------------------------- overview
    let t_mm = Instant::now();
    painter.rect_filled(mm.union(strip), 2.0, pal.lane_alt);
    let key = overview_key(cx.s, mm, pal.dark);
    if st.overview.as_ref().map(|o| &o.0) != key.as_ref() {
        let (mesh, tips) = overview_mesh(cx.s, mm, strip, &pal);
        st.overview = key.map(|k| (k, Arc::new(mesh), tips));
    }
    if let Some((_, mesh, tips)) = &st.overview {
        painter.add(Shape::Mesh(mesh.clone()));
        if let Some(p) = resp.hover_pos().filter(|p| strip.contains(*p))
            && let Some((_, _, t)) = tips.iter().find(|(a, b, _)| p.x >= *a && p.x <= *b)
        {
            painter.text(
                pos2(p.x + 6.0, strip.bottom() + 2.0),
                Align2::LEFT_TOP,
                t,
                FontId::proportional(crate::theme::px(11.0)),
                pal.text,
            );
        }
    }
    // what the overview shows, said under the pointer
    if resp.hover_pos().is_some_and(|p| mm.contains(p)) && !resp.dragged() {
        resp.clone().on_hover_text_at_pointer(cx.s.overview_tip());
    }
    let fit = cx.s.overview_fit(mm.width());
    for v in &cx.s.views {
        let (a, b) = (mm.left() + fit.x_of(v.vp.t0), mm.left() + fit.x_of(v.vp.t1()));
        let r = Rect::from_min_max(
            pos2(a.max(mm.left()), mm.top()),
            pos2(b.max(a + 2.0).min(mm.right()), mm.bottom()),
        );
        let mine = v.id == view;
        painter.rect_filled(r, 2.0, pal.accent.gamma_multiply(if mine { 0.18 } else { 0.06 }));
        painter.rect_stroke(
            r,
            2.0,
            Stroke::new(1.0, pal.accent.gamma_multiply(if mine { 1.0 } else { 0.4 })),
            egui::StrokeKind::Inside,
        );
    }
    // a view narrowed: the overview is of the range only, and says so in words
    if let Some(text) = cx.s.shown_text() {
        let font = FontId::proportional(crate::theme::px(10.5));
        let g = painter.layout_no_wrap(text, font, pal.text);
        let at = pos2(mm.left() + 4.0, mm.top() + 1.0);
        let back = Rect::from_min_size(at, g.size()).expand2(egui::vec2(3.0, 0.0));
        painter
            .with_clip_rect(mm)
            .rect_filled(back, 2.0, pal.lane_alt.gamma_multiply(0.85));
        painter.with_clip_rect(mm).galley(at, g, pal.text);
    }
    cx.u.perf.acc[P_MINIMAP] += t_mm.elapsed().as_secs_f64() * 1e3;
    let title = cx.s.doc.as_ref().map(|d| d.title.clone()).unwrap_or_default();
    painter
        .with_clip_rect(Rect::from_min_max(rect.min, pos2(plot_l - 4.0, top + MINIMAP_H)))
        .text(
            pos2(rect.left() + 6.0, top + MINIMAP_H / 2.0),
            Align2::LEFT_CENTER,
            title,
            FontId::proportional(crate::theme::px(12.0)),
            pal.text,
        );

    // ---------------------------------------------------------------- ruler and grid
    let rfont = FontId::monospace(crate::theme::px(10.5));
    for t in &scene.ruler {
        let x = plot_l + t.x;
        let h = if t.major { 7.0 } else { 3.0 };
        painter.line_segment(
            [pos2(x, ruler.bottom() - h), pos2(x, ruler.bottom())],
            Stroke::new(1.0, pal.dim),
        );
        if t.major {
            painter.line_segment(
                [pos2(x, lanes_top), pos2(x, rect.bottom())],
                Stroke::new(1.0, pal.grid.gamma_multiply(0.6)),
            );
            painter.text(
                pos2(x + 3.0, ruler.top() + 2.0),
                Align2::LEFT_TOP,
                &t.label,
                rfont.clone(),
                pal.dim,
            );
        }
    }

    // ---------------------------------------------------------------- the run's sections
    if has_run {
        let sp = painter.with_clip_rect(sect);
        for sh in &scene.sections {
            let (a, b) = ((plot_l + sh.x0).max(plot_l), (plot_l + sh.x1).min(rect.right()));
            let r = Rect::from_min_max(pos2(a, sect.top() + 1.0), pos2(b.max(a + 2.0), sect.bottom() - 1.0));
            let c = pal.run(sh.status);
            sp.rect_filled(r, 2.0, c.gamma_multiply(0.35));
            sp.rect_stroke(r, 2.0, Stroke::new(1.0, c), egui::StrokeKind::Inside);
            let g = sp.layout_no_wrap(sh.path.clone(), FontId::proportional(crate::theme::px(10.5)), pal.text);
            if g.size().x < r.width() - 4.0 {
                sp.galley(pos2(r.left() + 3.0, r.center().y - g.size().y / 2.0), g, pal.text);
            }
        }
        painter.text(
            pos2(rect.left() + 6.0, sect.center().y),
            Align2::LEFT_CENTER,
            cx.s.tr(if cx.s.sections_recorded() {
                "panel.verdicts"
            } else {
                "panel.run"
            }),
            FontId::proportional(crate::theme::px(10.5)),
            pal.dim,
        );
        // a section under the pointer: its path, status and checks
        if let Some(p) = resp.hover_pos().filter(|p| sect.contains(*p))
            && let Some(sh) = scene.sections.iter().find(|sh| {
                let x = p.x - plot_l;
                x >= sh.x0 - 1.0 && x <= sh.x1.max(sh.x0 + 2.0) + 1.0
            })
        {
            let g = painter.layout_no_wrap(
                sh.tip(cx.s.lang),
                FontId::proportional(crate::theme::px(11.0)),
                pal.text,
            );
            let x = (p.x + 8.0).min(rect.right() - g.size().x - 6.0).max(rect.left() + 2.0);
            let at = pos2(x, sect.bottom() + 2.0);
            painter.rect_filled(
                Rect::from_min_size(at, g.size()).expand(3.0),
                3.0,
                pal.bg.gamma_multiply(0.94),
            );
            painter.galley(at, g, pal.text);
        }
    }

    // ---------------------------------------------------------------- the tools' bands
    if has_bands {
        let bp = painter.with_clip_rect(bands);
        for b in &scene.bands {
            let y0 = bands.top() + 1.0 + b.kind.row() as f32 * BAND_ROW_H;
            let (a, z) = ((plot_l + b.x0).max(plot_l), (plot_l + b.x1).min(rect.right()));
            let r = Rect::from_min_max(pos2(a, y0), pos2(z.max(a + 2.0), y0 + BAND_ROW_H - 1.0));
            let c = match b.kind {
                BandKind::Limits => pal.fail,
                BandKind::Pattern => pal.cursor[0],
                BandKind::Delays if b.strong => pal.fail,
                BandKind::Delays => pal.warn,
            };
            bp.rect_filled(r, 1.0, c.gamma_multiply(if b.current { 1.0 } else { 0.7 }));
            if b.current {
                bp.rect_stroke(
                    r.expand(0.5),
                    1.0,
                    Stroke::new(1.0, pal.text),
                    egui::StrokeKind::Outside,
                );
            }
        }
        let lr = Rect::from_min_max(pos2(rect.left(), bands.top()), pos2(plot_l - 4.0, bands.bottom()));
        painter.text(
            pos2(rect.left() + 6.0, bands.center().y),
            Align2::LEFT_CENTER,
            cx.s.tr("bands.title"),
            FontId::proportional(crate::theme::px(10.0)),
            side.dim,
        );
        // the label's menu: each kind on or off
        let id = ui.scope_id().with(("bands-menu", view.0));
        let lresp = ui.interact(lr, id, Sense::click());
        let lresp = lresp.on_hover_text(cx.s.tr("bands.hint"));
        lresp.context_menu(|ui| {
            for k in BandKind::ALL {
                let mut on = cx.s.bands.get(k);
                if ui.checkbox(&mut on, cx.s.tr(k.text_key())).changed() {
                    cx.run(Command::SetBands { kind: k, on });
                }
            }
        });
        // a band under the pointer: what it stands for
        if let Some(p) = resp.hover_pos().filter(|p| bands.contains(*p))
            && let Some(b) = band_at(&scene.bands, bands, p.x - plot_l, p.y)
        {
            let what = if b.count > 1 {
                format!("{} ×{}", cx.s.tr(b.kind.text_key()), b.count)
            } else {
                cx.s.tr(b.kind.text_key()).to_string()
            };
            painter.text(
                pos2(p.x + 8.0, bands.bottom() + 2.0),
                Align2::LEFT_TOP,
                what,
                FontId::proportional(crate::theme::px(11.0)),
                pal.text,
            );
        }
    }

    // ---------------------------------------------------------------- lanes
    let t_lanes = Instant::now();
    let shapes = draw_lanes(&painter, cx, &scene, &st, rect, plot, lanes_rect, char_px);
    lane_marks(ui, cx, view, &scene, &st, rect, plot, lanes_rect);
    lanes_more(ui, cx, view, rect, plot, lanes_rect);
    let _ = t_lanes;

    // the selection being dragged
    if let (Some((x0, _)), Some(p)) = (st.select_from, resp.hover_pos()) {
        let (a, b) = (plot_l + x0.min(p.x - plot_l), plot_l + x0.max(p.x - plot_l));
        painter.with_clip_rect(plot).rect_filled(
            Rect::from_min_max(pos2(a, plot.top()), pos2(b, plot.bottom())),
            0.0,
            pal.accent.gamma_multiply(0.15),
        );
    }
    painter.line_segment(
        [pos2(plot_l, lanes_top), pos2(plot_l, rect.bottom())],
        Stroke::new(1.0, pal.grid),
    );

    // what the analysis found worth a look: a frame around the lanes and the stretch it is on, its words beside it
    {
        let lp = painter.with_clip_rect(Rect::from_min_max(pos2(plot_l, lanes_top), rect.max));
        let oy = lanes_top - st.scroll_y;
        let color = |l: Status| match l {
            Status::Error => pal.fail,
            Status::Warn => pal.accent,
            _ => pal.analog,
        };
        for f in &scene.findings {
            let c = color(f.level);
            // (one as wide as the view: its frame alone, the waveform's ground left as it is)
            let fill = f.x1.min(vp.width) - f.x0.max(0.0) < 0.9 * vp.width;
            for &(y0, y1) in &f.spans {
                let r = Rect::from_min_max(pos2(plot_l + f.x0, oy + y0 + 1.0), pos2(plot_l + f.x1, oy + y1 - 1.0));
                if fill {
                    lp.rect_filled(r, 0.0, c.gamma_multiply(if f.current { 0.2 } else { 0.1 }));
                }
                let w = if f.current { 2.5 } else { 1.5 };
                lp.rect_stroke(r, 0.0, Stroke::new(w, c), egui::StrokeKind::Inside);
            }
        }
        for f in scene.findings.iter().filter(|f| !f.label.is_empty()) {
            let font = FontId::proportional(crate::theme::px(wireskein_view::findings::TEXT_PX));
            let g = lp.layout_no_wrap(f.label.clone(), font, color(f.level));
            let at = pos2(plot_l + f.at.0, oy + f.at.1 - g.size().y / 2.0);
            lp.rect_filled(
                Rect::from_min_size(at, g.size()).expand2(egui::vec2(2.0, 0.0)),
                0.0,
                pal.bg,
            );
            lp.galley(at, g, pal.text);
        }
    }

    // ---------------------------------------------------------------- selection, markers, cursors, trigger, pointer
    let full = Rect::from_min_max(pos2(plot_l, ruler.top()), rect.max);
    let fp = painter.with_clip_rect(full);
    if let Some((a, b)) = scene.selection {
        fp.rect_filled(
            Rect::from_min_max(
                pos2(plot_l + a, lanes_top),
                pos2(plot_l + b.max(a + 1.0), rect.bottom()),
            ),
            0.0,
            pal.accent.gamma_multiply(0.10),
        );
    }
    // the item chosen: its time across the lanes, and its row framed where no box of it is drawn
    if let Some(ch) = &scene.chosen {
        let (a, b) = (plot_l + ch.x0, plot_l + ch.x1);
        let band = Rect::from_min_max(pos2(a, lanes_top), pos2(b, rect.bottom()));
        fp.rect_filled(band, 0.0, pal.sel.gamma_multiply(0.10));
        for x in [a, b] {
            fp.line_segment(
                [pos2(x, lanes_top), pos2(x, rect.bottom())],
                Stroke::new(1.0, pal.sel.gamma_multiply(0.6)),
            );
        }
        let lp = painter.with_clip_rect(Rect::from_min_max(pos2(plot_l, lanes_top), rect.max));
        for l in ch.lanes.iter().map(|&i| &scene.lanes[i]) {
            let y = lanes_top - st.scroll_y + l.y;
            let r = Rect::from_min_max(
                pos2(a.max(plot_l - 4.0), y + 1.0),
                pos2(b.min(rect.right() + 4.0), y + l.lane.height - 1.0),
            );
            lp.rect_stroke(r, 0.0, Stroke::new(2.0, pal.sel), egui::StrokeKind::Inside);
        }
    }
    for m in &scene.markers {
        let c = m.color.map(rgba).unwrap_or(pal.marker);
        let (a, b) = (plot_l + m.x0, plot_l + m.x1);
        let wide = b > a + 1.0;
        // on a channel: its frame there alone (a point: a line there), and its place on the ruler
        let foot = if m.spans.is_empty() { rect.bottom() } else { lanes_top };
        if wide {
            fp.rect_filled(
                Rect::from_min_max(pos2(a, lanes_top), pos2(b, foot)),
                0.0,
                c.gamma_multiply(0.08),
            );
            fp.line_segment(
                [pos2(b, ruler.top()), pos2(b, foot)],
                Stroke::new(1.0, c.gamma_multiply(0.7)),
            );
        }
        fp.line_segment([pos2(a, ruler.top()), pos2(a, foot)], Stroke::new(1.5, c));
        let lp = painter.with_clip_rect(Rect::from_min_max(pos2(plot_l, lanes_top), rect.max));
        for &(y0, y1) in &m.spans {
            let oy = lanes_top - st.scroll_y;
            let r = Rect::from_min_max(pos2(a, oy + y0 + 1.0), pos2(b, oy + y1 - 1.0));
            if wide {
                lp.rect_filled(r, 0.0, c.gamma_multiply(0.12));
                lp.rect_stroke(r, 0.0, Stroke::new(1.5, c), egui::StrokeKind::Inside);
            } else {
                lp.line_segment([r.left_top(), r.left_bottom()], Stroke::new(1.5, c));
            }
        }
        if m.label.is_empty() {
            continue;
        }
        let g = fp.layout_no_wrap(
            m.label.clone(),
            FontId::proportional(crate::theme::px(11.0)),
            Color32::BLACK,
        );
        let at = pos2(plot_l + m.label_x + 1.0, ruler.top());
        let r = Rect::from_min_size(at, g.size()).expand2(egui::vec2(2.0, 0.0));
        fp.rect_filled(r, 2.0, c);
        fp.galley(at, g, Color32::BLACK);
    }
    // the compared recording's markers: thin lines over the lanes in a colour of their own, their names at the
    // lanes' top (read only: never dragged)
    for m in &scene.ref_markers {
        let c = pal.ref_marker;
        let (a, b) = (plot_l + m.x0, plot_l + m.x1);
        if b > a + 1.0 {
            fp.rect_filled(
                Rect::from_min_max(pos2(a, lanes_top), pos2(b, rect.bottom())),
                0.0,
                c.gamma_multiply(0.06),
            );
            fp.line_segment(
                [pos2(b, lanes_top), pos2(b, rect.bottom())],
                Stroke::new(1.0, c.gamma_multiply(0.5)),
            );
        }
        fp.line_segment(
            [pos2(a, lanes_top), pos2(a, rect.bottom())],
            Stroke::new(1.0, c.gamma_multiply(0.8)),
        );
        if m.label.is_empty() {
            continue;
        }
        let g = fp.layout_no_wrap(
            m.label.clone(),
            FontId::proportional(crate::theme::px(10.5)),
            Color32::WHITE,
        );
        let at = pos2(plot_l + m.label_x + 1.0, lanes_top + 1.0);
        let r = Rect::from_min_size(at, g.size()).expand2(egui::vec2(2.0, 0.0));
        fp.rect_filled(r, 2.0, c);
        fp.galley(at, g, Color32::WHITE);
    }
    // a ring capture running: what goes when it stops shaded, a line where what it keeps starts
    if let Some((x0, _)) = scene.ring_kept {
        let x = plot_l + x0.clamp(0.0, rect.right() - plot_l);
        if x > plot_l {
            fp.rect_filled(
                Rect::from_min_max(pos2(plot_l, lanes_top), pos2(x, rect.bottom())),
                0.0,
                pal.dim.gamma_multiply(0.12),
            );
        }
        if x0 >= 0.0 {
            fp.line_segment(
                [pos2(x, ruler.top()), pos2(x, rect.bottom())],
                Stroke::new(1.0, pal.accent),
            );
            fp.text(
                pos2(x + 3.0, lanes_top + 1.0),
                Align2::LEFT_TOP,
                cx.s.tr("live.ring_kept"),
                FontId::proportional(crate::theme::px(10.5)),
                pal.accent,
            );
        }
    }
    // the callouts: a box of text with an arrow to its tip, over the lanes
    let cp = painter.with_clip_rect(plot);
    let o = pos2(plot_l, lanes_top - st.scroll_y);
    let at = |p: (f32, f32)| o + egui::vec2(p.0, p.1);
    for c in &scene.callouts {
        let col = c.color.map(rgba).unwrap_or(pal.accent);
        let stroke = Stroke::new(1.5, col);
        // a range: a band on its line's lane (on the time axis: a strip along the lanes' top), its ends marked
        if let Some((x0, x1)) = c.span {
            let (ly, lh) = c.lane.unwrap_or((0.0, 6.0));
            let band = Rect::from_min_max(at((x0, ly)), at((x1.max(x0 + 1.0), ly + lh)));
            cp.rect_filled(band, 0.0, col.gamma_multiply(0.18));
            cp.line_segment([band.left_top(), band.left_bottom()], stroke);
            cp.line_segment([band.right_top(), band.right_bottom()], stroke);
        }
        // its other arrows' ranges, as its first's, each in its arrow's colour
        for m in &c.more {
            if let Some((x0, x1)) = m.span {
                let mc = m.color.map(rgba).unwrap_or(col);
                let ms = Stroke::new(1.5, mc);
                let (ly, lh) = m.lane.unwrap_or((0.0, 6.0));
                let band = Rect::from_min_max(at((x0, ly)), at((x1.max(x0 + 1.0), ly + lh)));
                cp.rect_filled(band, 0.0, mc.gamma_multiply(0.18));
                cp.line_segment([band.left_top(), band.left_bottom()], ms);
                cp.line_segment([band.right_top(), band.right_bottom()], ms);
            }
        }
        // an arrow from the box to each tip (another arrow in its own colour, else the callout's)
        let tips =
            std::iter::once((c.tip, col)).chain(c.more.iter().map(|m| (m.tip, m.color.map(rgba).unwrap_or(col))));
        for (t, ac) in tips {
            let s = Stroke::new(1.5, ac);
            let from = wireskein_view::callouts::arrow_from(c.bx, t);
            cp.line_segment([at(from), at(t)], s);
            for h in wireskein_view::callouts::head(from, t, 7.0) {
                cp.line_segment([at(t), at(h)], s);
            }
        }
        let b = Rect::from_min_max(at((c.bx[0], c.bx[1])), at((c.bx[2], c.bx[3])));
        cp.rect_filled(b, 3.0, pal.bg.gamma_multiply(0.92));
        cp.rect_stroke(b, 3.0, Stroke::new(1.0, col), egui::StrokeKind::Inside);
        // the corner a drag makes it larger or smaller by
        let k = b.right_bottom();
        cp.line_segment(
            [k + egui::vec2(-7.0, -2.0), k + egui::vec2(-2.0, -7.0)],
            Stroke::new(1.0, col),
        );
        cp.line_segment(
            [k + egui::vec2(-4.0, -2.0), k + egui::vec2(-2.0, -4.0)],
            Stroke::new(1.0, col),
        );
        // its text as wrapped to the box (`CalloutShape::lines`)
        for (i, l) in c.lines.iter().enumerate() {
            cp.text(
                b.min + egui::vec2(5.0, 3.0 + i as f32 * wireskein_view::callouts::LINE_PX),
                Align2::LEFT_TOP,
                l,
                FontId::monospace(crate::theme::px(11.0)),
                pal.text,
            );
        }
    }
    st.callouts = scene.callouts.clone();
    // a callout's text edited in place, over its box: Ctrl+Enter or a click elsewhere keeps it, Escape lets it go
    if let Some((id, mut text, fresh)) = st.edit_callout.take()
        && let Some(c) = scene.callouts.iter().find(|c| c.id == id)
    {
        let b = Rect::from_min_max(at((c.bx[0], c.bx[1])), at((c.bx[2], c.bx[3])));
        let mut keep = None;
        let rows = text.lines().count().max(2);
        egui::Area::new(egui::Id::unique(("callout-edit", view.0)))
            .fixed_pos(b.min)
            .order(egui::Order::Foreground)
            .show(ui.ctx(), |ui| {
                let r = ui.add(
                    egui::TextEdit::multiline(&mut text)
                        .font(FontId::monospace(crate::theme::px(11.0)))
                        .desired_width((b.width() + 20.0).max(140.0))
                        .desired_rows(rows),
                );
                crate::panels::read_as(ui, &r, cx.s.tr("ui.callout_text"));
                if fresh {
                    r.request_focus();
                }
                let (esc, done) = ui.input(|i| {
                    (
                        i.key_pressed(egui::Key::Escape),
                        i.key_pressed(egui::Key::Enter) && i.modifiers.command,
                    )
                });
                if esc {
                    keep = Some(None);
                } else if done || (r.lost_focus() && !fresh) {
                    keep = Some(Some(text.trim_end_matches('\n').to_string()));
                }
            });
        match keep {
            None => st.edit_callout = Some((id, text, false)),
            Some(Some(t)) => {
                if cx
                    .s
                    .doc
                    .as_ref()
                    .and_then(|d| d.callouts.get(id))
                    .is_some_and(|c| c.text != t)
                {
                    cx.run(Command::SetCalloutText { id, text: t });
                }
            }
            Some(None) => {}
        }
    }
    if let Some(x) = scene.trigger {
        let x = plot_l + x;
        fp.line_segment(
            [pos2(x, ruler.top()), pos2(x, rect.bottom())],
            Stroke::new(1.0, pal.fail),
        );
        fp.text(
            pos2(x + 2.0, ruler.bottom()),
            Align2::LEFT_BOTTOM,
            "T",
            FontId::proportional(crate::theme::px(11.0)),
            pal.fail,
        );
    }
    for (c, x) in &scene.cursors {
        let k = *c as usize;
        let x = plot_l + x;
        fp.line_segment(
            [pos2(x, ruler.top()), pos2(x, rect.bottom())],
            Stroke::new(1.5, pal.cursor[k]),
        );
        fp.text(
            pos2(x + 3.0, ruler.bottom() - 1.0),
            Align2::LEFT_BOTTOM,
            if k == 0 { "A" } else { "B" },
            FontId::proportional(crate::theme::px(11.0)),
            pal.cursor[k],
        );
    }
    if let Some(m) = cx.s.cursor_measure() {
        let (xa, xb) = (plot_l + vp.x_of(m.a as f64), plot_l + vp.x_of(m.b as f64));
        let yb = ruler.center().y;
        fp.line_segment([pos2(xa, yb), pos2(xb, yb)], Stroke::new(1.0, pal.accent));
        let hz = cx.s.doc.as_ref().map(|d| d.tick_hz).unwrap_or(1.0);
        let axis = cx.s.axis();
        fp.text(
            pos2((xa + xb) / 2.0, yb),
            Align2::CENTER_BOTTOM,
            format!(
                "Δ {} · {}",
                axis.duration(m.dt.abs() as f64),
                wireskein_view::time::fmt_freq(m.freq(hz))
            ),
            FontId::proportional(crate::theme::px(11.0)),
            pal.accent,
        );
    }
    if let Some(x) = scene.hover.filter(|_| resp.hovered()) {
        let x = plot_l + x;
        fp.line_segment(
            [pos2(x, ruler.top()), pos2(x, rect.bottom())],
            Stroke::new(1.0, pal.dim.gamma_multiply(0.6)),
        );
        // the time under the pointer: on a box of its own in the ruler's strip, never over the waves
        if let Some((t, _)) = cx.s.hover {
            let g = fp.layout_no_wrap(
                cx.s.axis().label(t),
                FontId::monospace(crate::theme::px(10.5)),
                pal.text,
            );
            let bx = plot_l + wireskein_view::scene::pointer_time_x(x - plot_l, g.size().x + 4.0, plot_w);
            let r = Rect::from_min_size(pos2(bx, ruler.top() + 1.0), g.size() + egui::vec2(4.0, 0.0));
            fp.rect_filled(r, 2.0, pal.bg);
            fp.rect_stroke(r, 2.0, Stroke::new(1.0, pal.grid), egui::StrokeKind::Inside);
            fp.galley(pos2(bx + 2.0, ruler.top() + 1.0), g, pal.text);
        }
        pointer_tip(
            &painter,
            cx,
            &scene,
            rect,
            plot_l,
            lanes_top,
            lanes_top - st.scroll_y,
            resp.hover_pos(),
        );
    }
    // a lane's name under the pointer: what is known of it (a channel's use, a layer's items: `lane_tip`; while the
    // channel's card is open there, that says it)
    if let Some(p) = resp
        .hover_pos()
        .filter(|p| !cx.s.screen.card && p.x < plot_l && p.y >= lanes_top)
        && let Some((lane, _)) = cx.s.lane_at(p.y - lanes_top + st.scroll_y)
        && let Some(tip) = cx.s.lane_tip(&lane.kind)
    {
        tip_box(
            &painter,
            &pal,
            rect,
            pos2(p.x + 12.0, p.y + 14.0),
            Align2::LEFT_TOP,
            tip,
        );
    }
    if scene.summary_progress < 1.0 {
        painter.text(
            pos2(rect.right() - 6.0, rect.bottom() - 4.0),
            Align2::RIGHT_BOTTOM,
            format!("{} {:.0}%", cx.s.tr("job.summary"), scene.summary_progress * 100.0),
            FontId::proportional(crate::theme::px(11.0)),
            pal.dim,
        );
    }
    // a capture running with no sample yet: said in the waveform's middle, with the mark that moves
    if let Some(note) = cx.s.wave_note() {
        let font = FontId::proportional(crate::theme::px(13.0));
        let g = painter.layout(note, font, pal.text, (plot.width() - 80.0).max(120.0));
        let size = egui::vec2(g.size().x + 46.0, g.size().y + 20.0);
        let b = Rect::from_center_size(plot.center(), size);
        painter.rect(b, 8.0, pal.panel, Stroke::new(1.0, pal.line), egui::StrokeKind::Inside);
        egui::Spinner::new().paint_at(
            ui,
            Rect::from_center_size(pos2(b.left() + 18.0, b.center().y), egui::vec2(14.0, 14.0)),
        );
        painter.galley(pos2(b.left() + 34.0, b.top() + 10.0), g, pal.text);
        ui.ctx().request_repaint();
    }
    // the claim of an annotation band right-clicked: its acts head the menu; and the place of the click, for the
    // entries that mean "here"
    if resp.secondary_clicked()
        && let Some(p) = resp.interact_pointer_pos()
    {
        cx.t.menu_at = (p.y >= lanes_top)
            .then(|| cx.s.place_at(view, p.x - plot_l, p.y - lanes_top + st.scroll_y))
            .flatten();
        cx.t.menu_claim = if p.y >= lanes_top {
            cx.s.lane_at(p.y - lanes_top + st.scroll_y)
                .and_then(|(lane, _)| match lane.kind {
                    LaneKind::Ann { claim, .. } => Some(claim),
                    _ => None,
                })
        } else {
            None
        };
    }
    context_menu(&resp, cx, view);
    cx.t.waves.insert(view.0, st);
    cx.u.perf.wave(t_start.elapsed().as_secs_f32() * 1e3, shapes);
    cx.u.perf.drawn += 1;
    cx.u.perf.acc[P_WAVE] += t_start.elapsed().as_secs_f64() * 1e3;
}

/// The lanes: labels, the digital lines' mesh, analog, buses, annotations; the number of shapes drawn.
#[allow(clippy::too_many_arguments)]
fn draw_lanes(
    painter: &egui::Painter,
    cx: &mut Ctx,
    scene: &Scene,
    st: &WaveUi,
    rect: Rect,
    plot: Rect,
    lanes_rect: Rect,
    char_px: f32,
) -> usize {
    let (pal, side) = (cx.u.pal.on_waveform(), cx.u.pal);
    let plot_l = plot.left();
    let lane_painter = painter.with_clip_rect(lanes_rect);
    let plot_painter = painter.with_clip_rect(plot);
    let label_painter = painter.with_clip_rect(Rect::from_min_max(lanes_rect.min, pos2(plot_l - 2.0, rect.bottom())));
    let mut mesh = Mesh::default();
    // the alternate lanes' backgrounds, under the labels (painted first: the lanes' mesh comes after the texts)
    let mut alt = Mesh::default();
    let alt_at = lane_painter.add(Shape::Noop);
    let mut texts: Vec<(Rect, String, Color32)> = vec![];
    let mut strokes: Vec<(Rect, Stroke)> = vec![];
    let font = FontId::monospace(crate::theme::px(11.0));
    let base_y = plot.top() - st.scroll_y;
    let mut n_shapes = 0;
    let s = &*cx.s;
    let analysis = s.analysis();
    let subject = s.subject();
    // what is to be looked at on a line, in words, in its label
    let warnings = s.line_warnings();
    for (li, l) in scene.lanes.iter().enumerate() {
        let y0 = base_y + l.y;
        let h = l.lane.height;
        let lr = Rect::from_min_max(pos2(rect.left(), y0), pos2(rect.right(), y0 + h));
        if lr.bottom() < plot.top() || lr.top() > rect.bottom() {
            continue;
        }
        let pr = Rect::from_min_max(pos2(plot_l, lr.top()), lr.max);
        let c = rgba(l.lane.color);
        if li % 2 == 1
            && matches!(
                l.content,
                LaneContent::Digital(_) | LaneContent::Analog { .. } | LaneContent::Bus(_)
            )
        {
            rect_x(&mut alt, pr.left(), pr.right(), pr.top(), pr.bottom(), pal.lane_alt);
        }
        // what is chosen (its details shown): the channel, or a bus's lanes
        let chosen = match (&subject, &l.lane.kind) {
            (Subject::Channel(k), kind) => matches!(row_key(s, kind), Some(RowKey::Channel(c)) if c == *k),
            (Subject::Bus(i), LaneKind::Ann { claim, .. }) => claim == i,
            _ => false,
        };
        if chosen {
            rect_x(&mut alt, lr.left(), plot_l - 2.0, lr.top(), lr.bottom(), pal.on);
            rect_x(
                &mut alt,
                plot_l,
                lr.right(),
                lr.top(),
                lr.bottom(),
                pal.on.gamma_multiply(0.35),
            );
        }
        // the label
        match (&l.lane.kind, &l.content) {
            (LaneKind::Ann { claim, .. }, _) => {
                // (its name up to its eye and to how many are hidden, `lane_marks`: never under them)
                let end = match s.row_eye(&l.lane).filter(|_| h >= 14.0) {
                    Some(_) if s.row_more(&l.lane).is_some() => plot_l - 2.0 - MARKS_W,
                    Some(_) => plot_l - 26.0,
                    None => plot_l - 2.0,
                };
                let name = if l.lane.head {
                    l.lane.label.clone()
                } else {
                    format!("  {}", l.lane.label)
                };
                let named = label_text(
                    &label_painter,
                    pos2(rect.left() + 14.0, lr.center().y),
                    &name,
                    11.0,
                    side.dim,
                    end,
                );
                // (the speed its ends are set to, in the ink of a value: "UART 108300")
                if !l.lane.tag.is_empty() {
                    let at = pos2(named + 4.0, lr.center().y);
                    label_text(&label_painter, at, &l.lane.tag, 11.0, side.text, end);
                }
                if l.lane.head
                    && let Some(cl) = analysis.and_then(|a| a.claims.get(*claim))
                {
                    label_painter.circle_filled(
                        pos2(rect.left() + 7.0, lr.center().y),
                        3.5,
                        pal.verdict(cl.verdict.status()),
                    );
                }
            }
            // the compared recording's annotations: its claim's verdict from its own analysis
            (LaneKind::RefAnn { of, claim, .. }, _) => {
                let end = plot_l - 2.0;
                let name = if l.lane.head {
                    l.lane.label.clone()
                } else {
                    format!("  {}", l.lane.label)
                };
                let named = label_text(
                    &label_painter,
                    pos2(rect.left() + 14.0, lr.center().y),
                    &name,
                    11.0,
                    side.dim,
                    end,
                );
                // (the speed its ends are set to, in the ink of a value: "UART 108300")
                if !l.lane.tag.is_empty() {
                    let at = pos2(named + 4.0, lr.center().y);
                    label_text(&label_painter, at, &l.lane.tag, 11.0, side.text, end);
                }
                if l.lane.head
                    && let Some(cl) = s.other(*of).and_then(|r| r.doc.analysis.as_ref()?.claims.get(*claim))
                {
                    label_painter.circle_filled(
                        pos2(rect.left() + 7.0, lr.center().y),
                        3.5,
                        pal.verdict(cl.verdict.status()),
                    );
                }
            }
            (LaneKind::Unread { .. } | LaneKind::RefUnread { .. }, _) => {}
            // the compared recording's header: a rule over its lanes, its title and alignment across the plot
            (LaneKind::RefHeader { .. }, _) => {
                rect_x(
                    &mut mesh,
                    rect.left(),
                    rect.right(),
                    lr.top(),
                    lr.top() + 1.5,
                    side.accent,
                );
                plot_painter.text(
                    pos2(plot_l + 4.0, lr.center().y),
                    Align2::LEFT_CENTER,
                    &l.lane.label,
                    FontId::proportional(crate::theme::px(12.0)),
                    side.accent,
                );
            }
            (LaneKind::Group(_), LaneContent::Group { collapsed }) => {
                let arrow = if *collapsed { "▷" } else { "▽" };
                label_painter.text(
                    pos2(rect.left() + 4.0, lr.center().y),
                    Align2::LEFT_CENTER,
                    format!("{arrow} {}", l.lane.label),
                    FontId::proportional(crate::theme::px(12.0)),
                    side.text,
                );
                rect_x(
                    &mut mesh,
                    rect.left(),
                    rect.right(),
                    lr.bottom() - 1.0,
                    lr.bottom(),
                    c.gamma_multiply(0.5),
                );
            }
            _ => {
                rect_x(
                    &mut mesh,
                    rect.left() + 3.0,
                    rect.left() + 6.0,
                    lr.top() + 4.0,
                    lr.bottom() - 4.0,
                    c,
                );
                let dragging = st
                    .row_drag
                    .as_ref()
                    .is_some_and(|(k, _)| row_key(s, &l.lane.kind).as_ref() == Some(k));
                // a channel's: its grip before the name, room for its marks after it
                let channel = match row_key(s, &l.lane.kind) {
                    Some(RowKey::Channel(k)) => Some(k),
                    _ => None,
                };
                let (end, x) = match &channel {
                    Some(_) => {
                        let grip = if dragging {
                            side.accent
                        } else {
                            side.dim.gamma_multiply(0.7)
                        };
                        for (dx, dy) in [(0.0, -4.0), (0.0, 0.0), (0.0, 4.0), (4.0, -4.0), (4.0, 0.0), (4.0, 4.0)] {
                            label_painter.circle_filled(pos2(rect.left() + 11.0 + dx, lr.center().y + dy), 1.0, grip);
                        }
                        (plot_l - 2.0 - MARKS_W, rect.left() + 10.0 + GRIP_W)
                    }
                    None => (plot_l - 2.0, rect.left() + 10.0),
                };
                let warn = channel
                    .as_ref()
                    .and_then(|k| warnings.iter().find(|(line, _)| line == k))
                    .map(|(_, w)| format!("⚠ {w}"));
                // with a warning and room for two rows, the warning under the name; without the room, in the
                // role's place
                let two = warn.is_some() && h >= 34.0;
                let y = if two { lr.center().y - 7.0 } else { lr.center().y };
                let ink = if dragging || picked(s, &l.lane.kind) {
                    side.accent
                } else if l.lane.thin {
                    // a hidden channel's thin lane: its name, dimmer
                    side.dim
                } else {
                    side.text
                };
                let named = label_text(&label_painter, pos2(x, y), &l.lane.label, 12.5, ink, end);
                // the roles the analysis gave its line, dimmer, after its name ("(I2C SCL)")
                if !l.lane.tag.is_empty() && (two || warn.is_none()) {
                    label_text(&label_painter, pos2(named + 4.0, y), &l.lane.tag, 11.0, side.dim, end);
                }
                if let Some(w) = warn {
                    let at = if two {
                        pos2(x, lr.center().y + 8.0)
                    } else {
                        pos2(named + 5.0, y)
                    };
                    label_text(&label_painter, at, &w, 11.0, side.alert, end);
                }
            }
        }
        // the content
        match &l.content {
            LaneContent::Digital(segs) => {
                n_shapes += segs.len();
                let (y_hi, y_lo) = (pr.top() + 4.0, pr.bottom() - 4.0);
                bit_cells(
                    &mut mesh,
                    scene,
                    li,
                    pr,
                    pal.dim.gamma_multiply(wireskein_view::reads::CELL_STRENGTH),
                );
                draw_segs(
                    &mut mesh,
                    segs,
                    plot_l,
                    plot_l,
                    rect.right(),
                    y_hi,
                    y_lo,
                    c,
                    pal.unread.gamma_multiply(0.25),
                );
                // where its glitch filter hid pulses: a strip along the lane's foot
                for &(_, x0, x1) in scene.hidden.iter().filter(|h| h.0 == li) {
                    rect_x(
                        &mut mesh,
                        plot_l + x0,
                        plot_l + x1,
                        pr.bottom() - 3.0,
                        pr.bottom() - 1.0,
                        pal.warn,
                    );
                }
                // where a reading took its bits on this clock: a small arrow at each instant (`reads`)
                for m in scene.reads.iter().filter(|m| m.lane == li) {
                    for k in &m.marks {
                        for (x0, y0, x1, y1) in wireskein_view::reads::arrow_rects(plot_l + k.x, pr.center().y, m.rise)
                        {
                            if x0 >= plot_l {
                                rect_x(&mut mesh, x0, x1, y0, y1, pal.text);
                            }
                        }
                    }
                }
                // each bit read of this line, where it was read
                for b in scene.bits.iter().filter(|m| m.lane == li).flat_map(|m| &m.bits) {
                    plot_painter.text(
                        pos2(plot_l + b.x, pr.center().y),
                        Align2::CENTER_CENTER,
                        b.letter,
                        FontId::proportional(crate::theme::px(11.0)),
                        if b.aside { pal.dim } else { pal.text },
                    );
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
                let ymap = |v: f32| {
                    (pr.bottom() - 4.0 - wireskein_view::analog::place(v, lo, hi) * (pr.height() - 8.0))
                        .clamp(pr.top() + 1.0, pr.bottom() - 1.0)
                };
                // its grid: a line a division, the division's size at the lane's top left
                let (step, lines) = wireskein_view::analog::grid(lo as f64, hi as f64, pr.height() - 8.0);
                for v in lines {
                    let y = ymap(v as f32);
                    rect_x(
                        &mut mesh,
                        plot_l,
                        rect.right(),
                        y,
                        y + 1.0,
                        pal.grid.gamma_multiply(0.5),
                    );
                }
                bit_cells(
                    &mut mesh,
                    scene,
                    li,
                    pr,
                    pal.dim.gamma_multiply(wireskein_view::reads::CELL_STRENGTH),
                );
                // where the digital line made of it changes: dashes at its thresholds
                for &v in cuts.iter().filter(|v| lo <= **v && **v <= hi) {
                    let y = ymap(v);
                    let mut x = plot_l;
                    while x < rect.right() {
                        let to = (x + wireskein_view::paint::DASH).min(rect.right());
                        rect_x(&mut mesh, x, to, y, y + 1.0, pal.dim.gamma_multiply(0.8));
                        x += 2.0 * wireskein_view::paint::DASH;
                    }
                }
                match view {
                    AnalogView::Points(pts) => {
                        for run in wireskein_view::analog::runs(pts) {
                            let ps: Vec<Pos2> = run.iter().map(|&(x, v)| pos2(plot_l + x, ymap(v))).collect();
                            n_shapes += ps.len();
                            match ps[..] {
                                // one alone between samples of no value: a dot
                                [at] => plot_painter.circle_filled(at, 1.5, c),
                                _ => plot_painter.add(Shape::line(ps, Stroke::new(1.5, c))),
                            };
                        }
                    }
                    AnalogView::Bands(bs) => {
                        let mut mean = vec![];
                        for (x, b) in bs.iter().enumerate() {
                            if let Some(b) = b {
                                let x = plot_l + x as f32;
                                rect_x(
                                    &mut mesh,
                                    x,
                                    x + 1.0,
                                    ymap(b.max) - 0.5,
                                    ymap(b.min) + 0.5,
                                    c.gamma_multiply(0.45),
                                );
                                mean.push(pos2(x + 0.5, ymap(b.mean)));
                            } else if !mean.is_empty() {
                                // no sample there, or none with a value: the line broken
                                plot_painter.add(Shape::line(std::mem::take(&mut mean), Stroke::new(1.0, c)));
                            }
                        }
                        n_shapes += bs.len();
                        plot_painter.add(Shape::line(std::mem::take(&mut mean), Stroke::new(1.0, c)));
                    }
                }
                label_painter.text(
                    pos2(plot_l - 4.0, lr.bottom() - 2.0),
                    Align2::RIGHT_BOTTOM,
                    wireskein_view::analog::scale_said((lo, hi), step, unit),
                    FontId::proportional(crate::theme::px(9.5)),
                    side.dim,
                );
            }
            LaneContent::Bus(segs) => {
                let (y0, y1) = (pr.top() + 3.0, pr.bottom() - 3.0);
                for (b, text) in segs {
                    let (a, e) = ((plot_l + b.x0).max(plot_l), (plot_l + b.x1).min(rect.right()));
                    n_shapes += 1;
                    match b.value {
                        Some(_) => {
                            rect_x(&mut mesh, a + 1.0, e - 1.0, y0, y0 + 1.2, c);
                            rect_x(&mut mesh, a + 1.0, e - 1.0, y1 - 1.2, y1, c);
                            rect_x(&mut mesh, a, a + 1.2, y0, y1, c);
                            if let Some(t) = text {
                                texts.push((Rect::from_min_max(pos2(a, y0), pos2(e, y1)), t.clone(), pal.text));
                            }
                        }
                        None => rect_x(&mut mesh, a, e.max(a + 1.0), y0, y1, c.gamma_multiply(0.6)),
                    }
                }
            }
            LaneContent::Ann(boxes) => {
                n_shapes += boxes.len();
                let (y0, y1) = (pr.top() + 1.5, pr.bottom() - 1.5);
                for b in boxes {
                    let (a, e) = ((plot_l + b.x0).max(plot_l), (plot_l + b.x1).min(rect.right()));
                    let fill = pal.status(b.status);
                    if let Some(x) = b.at {
                        // an event at an instant: its mark, as the core gives it
                        for (m0, n0, m1, n1) in wireskein_view::scene::mark_rects(plot_l + x, y0, y1) {
                            if m1 > plot_l && m0 < rect.right() {
                                rect_x(&mut mesh, m0.max(plot_l), m1.min(rect.right()), n0, n1, fill);
                            }
                        }
                    } else if b.row.is_some() {
                        rect_x(&mut mesh, a, e, y0, y1, fill);
                        rect_x(&mut mesh, a, a + 1.0, y0, y1, pal.text.gamma_multiply(0.35));
                    } else {
                        // a merge: drawn as read well, its bad items' share in their colours from the bottom,
                        // each as tall as its share (at least a line)
                        let e = e.max(a + 1.0);
                        let (b0, b1) = (y0 + 3.0, y1 - 3.0);
                        let base = if b.tally.bad() == b.count {
                            fill
                        } else {
                            pal.status(Status::Ok)
                        };
                        rect_x(&mut mesh, a, e, b0, b1, base.gamma_multiply(0.85));
                        let mut bottom = b1;
                        for (st, share) in b.tally.shares(b.count) {
                            let h = ((b1 - b0) * share).max(1.5).min(bottom - b0);
                            rect_x(&mut mesh, a, e, bottom - h, bottom, pal.status(st));
                            bottom -= h;
                        }
                    }
                    let r = Rect::from_min_max(pos2(a, y0), pos2(e, y1));
                    if b.hit {
                        strokes.push((r, Stroke::new(2.0, pal.accent)));
                    }
                    if b.selected {
                        strokes.push((r.expand(1.0), Stroke::new(2.0, pal.sel)));
                    }
                    if let Some(t) = &b.text {
                        let t = if b.row.is_none() { format!("×{t}") } else { t.clone() };
                        let (t0, t1) = b.text_span();
                        let r = Rect::from_min_max(
                            pos2((plot_l + t0).max(plot_l), y0),
                            pos2((plot_l + t1).min(rect.right()), y1),
                        );
                        texts.push((r, t, if b.row.is_some() { pal.text } else { pal.dim }));
                    }
                }
            }
            LaneContent::Unread(spans) => {
                for (a, b) in spans {
                    rect_x(
                        &mut mesh,
                        (plot_l + a).max(plot_l),
                        (plot_l + b).min(rect.right()).max(plot_l + a + 1.0),
                        pr.top() + 1.0,
                        pr.bottom() - 1.0,
                        pal.error.gamma_multiply(0.8),
                    );
                }
                label_painter.text(
                    pos2(rect.left() + 14.0, lr.center().y),
                    Align2::LEFT_CENTER,
                    s.tr("flag.unread"),
                    FontId::proportional(crate::theme::px(8.5)),
                    side.dim,
                );
            }
            LaneContent::Group { .. } => {}
            // a hidden channel's thin lane: a hairline where its waveform would be
            LaneContent::Thin => {
                let cy = pr.center().y.round();
                rect_x(&mut mesh, pr.left(), pr.right(), cy, cy + 1.0, c.gamma_multiply(0.3));
            }
        }
    }
    cx.u.perf.wave_vertices = mesh.vertices.len();
    lane_painter.set(alt_at, Shape::mesh(alt));
    lane_painter.add(Shape::mesh(mesh));
    for (r, s) in strokes {
        plot_painter.rect_stroke(r, 2.0, s, egui::StrokeKind::Inside);
    }
    let _ = char_px;
    // the texts under the plot's one clip; a text wider than its box is not drawn
    for (r, t, c) in texts {
        let g = plot_painter.layout_no_wrap(t, font.clone(), c);
        if g.size().x <= r.width() - 2.0 {
            plot_painter.galley(r.center() - g.size() / 2.0, g, c);
        }
    }
    n_shapes
}

/// What a channel's lane has at the right of its label: the trigger's mark on its line (pressed: the marks to choose
/// from; shown when the device open has the line) and the eye that hides it; its grip said under the pointer.
#[allow(clippy::too_many_arguments)]
fn lane_marks(
    ui: &mut egui::Ui,
    cx: &mut Ctx,
    view: ViewId,
    scene: &Scene,
    st: &WaveUi,
    rect: Rect,
    plot: Rect,
    lanes_rect: Rect,
) {
    use wireskein_view::capture::TrigMark;
    use wireskein_view::chantable::ChanEdit;
    use wireskein_view::plan::fill;
    let pal = cx.u.pal;
    let table = cx.s.chan_table();
    let clip = Rect::from_min_max(lanes_rect.min, pos2(plot.left() - 2.0, rect.bottom()));
    let painter = ui.painter().with_clip_rect(clip);
    let base_y = plot.top() - st.scroll_y;
    let mut edits: Vec<(String, ChanEdit)> = vec![];
    let right = plot.left() - 4.0;
    let card_keys = if cx.s.screen.card { cx.s.chan_targets() } else { vec![] };
    let card_of = card_keys.first().cloned();
    let mut row_cmds: Vec<Command> = vec![];
    for l in &scene.lanes {
        // a bus's row: its eye hides it (`Session::row_eye`); the bus's first row says how many are hidden and a
        // press there shows them (`row_more`), where a channel's label has its trigger's mark
        if let Some((said, cmd)) = cx.s.row_eye(&l.lane) {
            let (y0, h) = (base_y + l.y, l.lane.height);
            let cy = y0 + h / 2.0;
            if h < 14.0 || cy - 9.0 < lanes_rect.top() || cy + 9.0 > rect.bottom() {
                continue;
            }
            // (by the lane, not by what it says: two UARTs have a row of the same name each)
            let id = ui.scope_id().with(("row-mark", view, format!("{:?}", l.lane.kind)));
            let eye = Rect::from_center_size(pos2(right - 9.0, cy), egui::vec2(18.0, 18.0));
            let r = ui.interact(eye.intersect(clip), id.with("eye"), Sense::click());
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &said));
            let c = if r.hovered() { pal.text } else { pal.dim };
            if r.hovered() {
                painter.rect_filled(eye, 3.0, pal.lane_alt);
            }
            painter.add(egui::epaint::EllipseShape::stroke(
                eye.center(),
                egui::vec2(6.0, 3.6),
                Stroke::new(1.2, c),
            ));
            painter.circle_filled(eye.center(), 1.8, c);
            if r.on_hover_text(said).clicked() {
                row_cmds.push(cmd);
            }
            if let Some((text, said, cmd)) = cx.s.row_more(&l.lane) {
                let at = Rect::from_center_size(pos2(right - 31.0, cy), egui::vec2(24.0, 18.0));
                let r = ui.interact(at.intersect(clip), id.with("more"), Sense::click());
                r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &said));
                if r.hovered() {
                    painter.rect_filled(at, 3.0, pal.lane_alt);
                }
                painter.text(
                    at.center(),
                    Align2::CENTER_CENTER,
                    text,
                    FontId::proportional(crate::theme::px(11.0)),
                    pal.accent,
                );
                if r.on_hover_text(said).clicked() {
                    row_cmds.push(cmd);
                }
            }
            continue;
        }
        let Some(RowKey::Channel(key)) = row_key(cx.s, &l.lane.kind) else {
            continue;
        };
        let (y0, h) = (base_y + l.y, l.lane.height);
        let cy = y0 + h / 2.0;
        // where the card of the channels chosen stands: at the first one's label, where the plot begins (the
        // focused view's; a lane out of sight: the card is kept inside the panel)
        if card_of.as_deref() == Some(key.as_str()) && view == cx.s.focus {
            cx.t.shell.card_at = Some((
                pos2(plot.left() + 6.0, y0),
                Rect::from_min_max(lanes_rect.min, rect.max),
            ));
        }
        let id = ui.scope_id().with(("lane-mark", view, &key));
        // the name: a press chooses the channel and opens its card (the click is the panel's, `clicks`); that it
        // can be pressed is shown under the pointer, and by a quiet mark that is always there (a touch screen has
        // no pointer to rest)
        let name = Rect::from_min_max(
            pos2(rect.left() + 10.0 + GRIP_W, y0.max(lanes_rect.top())),
            pos2(right - if h < 14.0 { 0.0 } else { 40.0 }, (y0 + h).min(rect.bottom())),
        );
        if name.is_positive() {
            let r = ui.interact(name.intersect(clip), id.with("name"), Sense::hover());
            let said = fill(cx.s.tr("card.open"), &[("name", l.lane.label.clone())]);
            r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &said));
            let open = card_keys.contains(&key);
            if r.hovered() || open {
                painter.rect_filled(
                    name.expand2(egui::vec2(2.0, -1.0)),
                    3.0,
                    pal.accent.gamma_multiply(if open { 0.16 } else { 0.10 }),
                );
            }
            if h >= 14.0 {
                // (three dots drawn: the app's fonts have no glyph of them in a row at mid height)
                let colour = if r.hovered() || open {
                    pal.text
                } else {
                    pal.dim.gamma_multiply(0.75)
                };
                for k in [-1.0, 0.0, 1.0] {
                    painter.circle_filled(pos2(right - 48.0 + k * 4.0, cy), 1.1, colour);
                }
            }
            r.on_hover_cursor(egui::CursorIcon::PointingHand).on_hover_text(said);
        }
        if h < 14.0 || cy - 9.0 < lanes_rect.top() || cy + 9.0 > rect.bottom() {
            continue;
        }
        let row = table.rows.iter().find(|r| r.key == key);
        // the grip: what a drag there does
        let grip = Rect::from_min_max(
            pos2(rect.left() + 6.0, cy - 8.0),
            pos2(rect.left() + 10.0 + GRIP_W, cy + 8.0),
        );
        ui.interact(grip.intersect(clip), id.with("grip"), Sense::hover())
            .on_hover_text(cx.s.tr("ll.drag"));
        // the eye: the lane made a thin one of its name (hidden); a thin lane's eye, drawn closed, brings it back
        let thin = l.lane.thin;
        let eye = Rect::from_center_size(pos2(right - 9.0, cy), egui::vec2(18.0, 18.0));
        let r = ui.interact(eye.intersect(clip), id.with("eye"), Sense::click());
        let said = fill(
            cx.s.tr(if thin { "ll.show" } else { "ll.hide" }),
            &[("line", l.lane.label.clone())],
        );
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &said));
        let c = if r.hovered() { pal.text } else { pal.dim };
        if r.hovered() {
            painter.rect_filled(eye, 3.0, pal.lane_alt);
        }
        if thin {
            // closed: the lid's line and its lashes
            let (o, pen) = (eye.center(), Stroke::new(1.2, c));
            let lid = [(-6.0, -1.5), (-3.0, 1.0), (0.0, 2.0), (3.0, 1.0), (6.0, -1.5)];
            for w in lid.windows(2) {
                painter.line_segment([o + egui::vec2(w[0].0, w[0].1), o + egui::vec2(w[1].0, w[1].1)], pen);
            }
            for (x0, y0, x1, y1) in [(-3.5, 1.2, -4.8, 3.8), (0.0, 2.2, 0.0, 5.0), (3.5, 1.2, 4.8, 3.8)] {
                painter.line_segment([o + egui::vec2(x0, y0), o + egui::vec2(x1, y1)], pen);
            }
        } else {
            painter.add(egui::epaint::EllipseShape::stroke(
                eye.center(),
                egui::vec2(6.0, 3.6),
                Stroke::new(1.2, c),
            ));
            painter.circle_filled(eye.center(), 1.8, c);
        }
        if r.on_hover_text(said.clone()).clicked() {
            edits.push((key.clone(), ChanEdit::Shown(thin)));
        }
        // the trigger's mark, where the device open has the line
        let Some(row) = row else { continue };
        let on = row.trigger != TrigMark::None;
        if !table.trigger_shown(row) {
            continue;
        }
        let tr = Rect::from_center_size(pos2(right - 29.0, cy), egui::vec2(18.0, 18.0));
        let r = ui.interact(tr.intersect(clip), id.with("trig"), Sense::click());
        let said = fill(
            cx.s.tr("trig.mark"),
            &[
                ("line", l.lane.label.clone()),
                ("mark", cx.s.tr(row.trigger.text_key()).to_string()),
            ],
        );
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, &said));
        // a line with no trigger set has no sign of it: its place is shown under the pointer only (on its row),
        // and to the keyboard's focus
        let over_row = ui
            .input(|i| i.pointer.hover_pos())
            .is_some_and(|p| clip.contains(p) && p.y >= y0 && p.y < y0 + h);
        if on || over_row || r.hovered() || r.has_focus() {
            if r.hovered() || on {
                painter.rect_filled(
                    tr,
                    3.0,
                    if on {
                        pal.alert.gamma_multiply(0.25)
                    } else {
                        pal.lane_alt
                    },
                );
            }
            painter.text(
                tr.center(),
                Align2::CENTER_CENTER,
                if on {
                    row.trigger.glyph()
                } else {
                    wireskein_view::chantable::TRIGGER_HINT
                },
                FontId::proportional(crate::theme::px(11.5)),
                if on {
                    pal.alert
                } else if r.hovered() {
                    pal.text
                } else {
                    pal.dim.gamma_multiply(0.8)
                },
            );
        }
        let now = row.trigger;
        egui::Popup::menu(&r).show(|ui| {
            for m in &table.marks {
                let label = format!("{}  {}", m.glyph(), cx.s.tr(m.text_key()));
                if ui.selectable_label(now == *m, label).clicked() {
                    edits.push((key.clone(), ChanEdit::Trigger(*m)));
                    ui.close();
                }
            }
        });
        r.on_hover_text(said);
    }
    for c in row_cmds {
        cx.run(c);
    }
    for (key, edit) in edits {
        cx.run(Command::EditChannels { keys: vec![key], edit });
    }
}

/// What of the lanes is out of sight (the core's `Session::lanes_more`): "▲ N more" and "▼ N more" above the labels'
/// column, beside the ruler, each scrolling a view's height when pressed, and a thin bar at the plot's right edge for where the view is among all its lanes.
fn lanes_more(ui: &mut egui::Ui, cx: &mut Ctx, view: ViewId, rect: Rect, plot: Rect, lanes_rect: Rect) {
    let room = plot.height();
    let m = cx.s.lanes_more(view, room);
    let pal = cx.u.pal;
    let painter = ui.painter().with_clip_rect(lanes_rect);
    if let Some((a, b)) = m.thumb {
        let track = Rect::from_min_max(
            pos2(rect.right() - 5.0, plot.top()),
            pos2(rect.right() - 1.0, plot.bottom()),
        );
        painter.rect_filled(track, 2.0, pal.line.gamma_multiply(0.5));
        let thumb = Rect::from_min_max(
            pos2(track.left(), track.top() + a * track.height()),
            pos2(
                track.right(),
                (track.top() + b * track.height()).max(track.top() + a * track.height() + 8.0),
            ),
        );
        painter.rect_filled(thumb, 2.0, pal.dim);
    }
    let font = FontId::proportional(crate::theme::px(11.0));
    let label_w = plot.left() - rect.left() - 2.0;
    // side by side beside the ruler, where the labels' column has no lane: over a lane's label they hid the name of
    // a line in full view. In words where both have room, else their marks and counts
    let sized = |a: &str, b: &str| {
        let of = |t: &str| (!t.is_empty()).then(|| painter.layout_no_wrap(t.to_string(), font.clone(), pal.text));
        let g = [of(a), of(b)];
        let w: f32 = g.iter().flatten().map(|g| g.size().x + 14.0).sum();
        (g, w + 4.0)
    };
    let (mut gs, mut w) = sized(&m.above_text, &m.below_text);
    if w > label_w {
        (gs, w) = sized(&m.above_short, &m.below_short);
    }
    let mut x = rect.left() + ((label_w - w) / 2.0).max(0.0);
    let over = ui.painter().with_clip_rect(rect);
    for (g, (said, up)) in gs.into_iter().zip([(&m.above_said, true), (&m.below_said, false)]) {
        let Some(g) = g else { continue };
        let size = egui::vec2(g.size().x + 14.0, 18.0);
        let y = (lanes_rect.top() - size.y - 2.0).max(rect.top());
        let at = Rect::from_min_size(pos2(x, y), size);
        x += size.x + 4.0;
        let id = ui.scope_id().with(("lanes-more", view, up));
        let r = ui.interact(at, id, Sense::click());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, said));
        let p = &over;
        p.rect_filled(at, 9.0, if r.hovered() { pal.on } else { pal.panel });
        p.rect_stroke(at, 9.0, Stroke::new(1.0, pal.line), egui::StrokeKind::Inside);
        p.galley(at.center() - g.size() / 2.0, g, pal.text);
        if r.on_hover_text(said.as_str()).clicked() {
            let dy = if up { -m.page } else { m.page };
            cx.run(Command::ScrollLanes { view, dy, room });
        }
    }
}

fn row_key(s: &Session, k: &LaneKind) -> Option<RowKey> {
    let d = s.doc.as_ref()?;
    match k {
        LaneKind::Digital(i) => Some(RowKey::Channel(d.lines.get(*i)?.name.clone())),
        LaneKind::Analog(i) => Some(RowKey::Channel(d.analog.get(*i)?.name.clone())),
        LaneKind::Bus(id) => Some(RowKey::Bus(*id)),
        _ => None,
    }
}

/// What the pointer is on, on the waveform itself (`pointed`).
#[allow(clippy::too_many_arguments)]
fn pointer_tip(
    painter: &egui::Painter,
    cx: &Ctx,
    scene: &Scene,
    rect: Rect,
    plot_l: f32,
    lanes_top: f32,
    lanes_y0: f32,
    hover: Option<Pos2>,
) {
    let pal = cx.u.pal.on_waveform();
    let Some(o) = hover.and_then(|p| wireskein_view::pointed::at(cx.s, scene, p.x - plot_l, p.y - lanes_y0)) else {
        return;
    };
    let at = |x: f32, y: f32| pos2(plot_l + x, lanes_y0 + y);
    let fp = painter.with_clip_rect(Rect::from_min_max(pos2(plot_l, lanes_top), rect.max));
    for &(x0, y0, x1, y1, share) in &o.shades {
        let r = Rect::from_min_max(at(x0, y0), at(x1, y1));
        fp.rect_filled(r, 0.0, pal.accent.gamma_multiply(share));
    }
    if let Some((x0, y0, x1, y1)) = o.frame {
        let r = Rect::from_min_max(at(x0, y0), at(x1, y1));
        fp.rect_stroke(r, 0.0, Stroke::new(1.5, pal.accent), egui::StrokeKind::Inside);
    }
    for &(x0, y0, x1, y1) in &o.lines {
        fp.line_segment([at(x0, y0), at(x1, y1)], Stroke::new(1.3, pal.accent));
    }
    if let Some((x, y)) = o.dot {
        fp.circle(at(x, y), 3.5, pal.accent, Stroke::new(1.5, pal.bg));
    }
    for w in o.words {
        let align = match (w.left, w.middle) {
            (true, false) => Align2::LEFT_TOP,
            (true, true) => Align2::LEFT_CENTER,
            (false, false) => Align2::CENTER_TOP,
            (false, true) => Align2::CENTER_CENTER,
        };
        let to = pos2(plot_l + w.x, w.y_in(lanes_y0, rect.bottom()));
        tip_box(painter, &pal, rect, to, align, w.text);
    }
}

/// A tip's text on a box of its own at `at` (its place in it: `align`), kept inside the panel's `rect`.
fn tip_box(painter: &egui::Painter, pal: &crate::theme::Pal, rect: Rect, at: Pos2, align: Align2, text: String) {
    let g = painter.layout_no_wrap(text, FontId::proportional(crate::theme::px(11.5)), pal.text);
    let at = align.anchor_size(at, g.size()).min;
    let at = pos2(
        at.x.min(rect.right() - g.size().x - 6.0).max(rect.left() + 4.0),
        at.y.min(rect.bottom() - g.size().y - 4.0),
    );
    let r = Rect::from_min_size(at, g.size()).expand(3.0);
    painter.rect_filled(r, 3.0, pal.bg.gamma_multiply(0.94));
    painter.rect_stroke(r, 3.0, Stroke::new(1.0, pal.grid), egui::StrokeKind::Inside);
    painter.galley(at, g, pal.text);
}

struct Areas {
    plot_l: f32,
    mm: Rect,
    ruler: Rect,
    sect: Rect,
    bands: Rect,
    plot: Rect,
    lanes_top: f32,
}

/// The band under the pointer (x in the plot's pixels, y on the screen) in the bands' strip.
fn band_at(bands: &[BandShape], strip: Rect, x: f32, y: f32) -> Option<&BandShape> {
    let row = ((y - strip.top() - 1.0) / BAND_ROW_H).floor();
    bands
        .iter()
        .find(|b| b.kind.row() as f32 == row && x >= b.x0 - 2.0 && x <= b.x1 + 2.0)
}

/// The other recording (`Session::other`) whose header the pointer is on, which moves it when dragged.
fn on_ref_header(cx: &Ctx, p: Pos2, a: &Areas, scroll_y: f32) -> Option<usize> {
    let at = cx.s.lane_at(p.y - a.lanes_top + scroll_y);
    match at?.0.kind {
        LaneKind::RefHeader { of } if p.x >= a.plot_l && p.y >= a.lanes_top => Some(of),
        _ => None,
    }
}

/// The pointer, the wheel and drags as commands (before the scene is asked for, so it shows them at once).
fn input(ui: &egui::Ui, cx: &mut Ctx, view: ViewId, resp: &egui::Response, st: &mut WaveUi, a: Areas) {
    let Some(vp) = cx.s.view_by(view).map(|v| v.vp) else {
        return;
    };
    let n = cx.s.doc.as_ref().map(|d| d.n_ticks).unwrap_or(1);
    let hover = resp.hover_pos();
    let pressed = ui.input(|i| i.pointer.any_pressed());
    if (pressed && hover.is_some() || resp.dragged()) && cx.s.focus != view {
        cx.run(Command::FocusView(view));
    }
    let shift = ui.input(|i| i.modifiers.shift);
    let alt = ui.input(|i| i.modifiers.alt);
    let dt = ui.input(|i| i.stable_dt).min(0.1);
    let in_plot = |p: Pos2| p.x >= a.plot_l && p.y >= a.lanes_top;

    // the pointer over the lanes: its tick and line
    match hover.filter(|p| in_plot(*p)) {
        Some(p) => {
            let t = vp.t_of(p.x - a.plot_l);
            // over the main recording's lanes or the compared one's (`HoverReference`)
            let cmd = cx.s.hover_at(t, p.y - a.lanes_top + st.scroll_y);
            let same = match &cmd {
                Command::Hover { line, .. } => cx.s.hover == Some((t, *line)) && cx.s.hover_ref.is_none(),
                Command::HoverReference { line, .. } => {
                    cx.s.hover == Some((t, None)) && (cx.s.hover_of, cx.s.hover_ref) == (0, *line)
                }
                Command::HoverBeside { of, line, .. } => {
                    cx.s.hover == Some((t, None)) && (cx.s.hover_of, cx.s.hover_ref) == (*of, *line)
                }
                _ => false,
            };
            if !same {
                cx.run(cmd);
            }
            cx.t.hover_view = Some(view.0);
        }
        None => {
            if cx.t.hover_view == Some(view.0) {
                cx.t.hover_view = None;
                cx.run(Command::HoverEnd);
            }
        }
    }

    // the wheel
    if let Some(p) = hover {
        let (sd, zd) = ui.input(|i| (i.smooth_scroll_delta, i.zoom_delta()));
        let analog = (alt && in_plot(p))
            .then(|| cx.s.analog_at(p.y - a.lanes_top + st.scroll_y))
            .flatten();
        if p.x < a.plot_l && p.y >= a.lanes_top {
            if sd.y != 0.0 {
                cx.run(Command::ScrollLanes {
                    view,
                    dy: -sd.y,
                    room: a.plot.height(),
                });
            }
        } else if let Some((key, at, _)) = analog {
            // Alt and the wheel on an analog lane: its vertical scale about the value under the pointer
            let wheel = sd.y + sd.x;
            if wheel != 0.0 {
                let zoom = (wheel as f64 * 0.003).exp();
                cx.run(Command::ScaleAnalog {
                    key,
                    zoom,
                    at,
                    pan: 0.0,
                });
            }
        } else {
            // two fingers on a touch screen (egui's zoom_delta is their pinch): zoomed about the point between them
            // and moved with them; the first finger's drag does not pan as well (below)
            let pinch = ui.input(|i| i.multi_touch());
            let f = (sd.y as f64 * 0.003).exp() * zd as f64;
            if f != 1.0 {
                let x = if let Some(m) = &pinch {
                    m.center_pos.x - a.plot_l
                } else if p.y < a.ruler.top() {
                    vp.width / 2.0
                } else {
                    p.x - a.plot_l
                };
                cx.run(Command::ZoomAt { x, factor: f });
                st.vel = 0.0;
            }
            if sd.x != 0.0 {
                cx.run(Command::Pan { px: -sd.x });
            }
            if let Some(m) = &pinch
                && m.translation_delta.x != 0.0
            {
                cx.run(Command::Pan {
                    px: -m.translation_delta.x,
                });
            }
            // their middle moved up or down: the lanes scrolled with it (the pinch zooms the time only)
            if let Some(m) = &pinch
                && m.translation_delta.y != 0.0
            {
                cx.run(Command::ScrollLanes {
                    view,
                    dy: -m.translation_delta.y,
                    room: a.plot.height(),
                });
            }
        }
    }
    // the lanes' scroll as the core keeps it (`Command::ScrollLanes`), within them as drawn
    st.scroll_y = cx.s.lanes_scroll(view, a.plot.height());

    if st.ref_drag.is_some()
        || (!resp.dragged() && hover.is_some_and(|p| on_ref_header(cx, p, &a, st.scroll_y).is_some()))
    {
        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
        if st.ref_drag.is_none() {
            resp.clone().on_hover_text(cx.s.tr("ref.drag"));
        }
    }

    // drags
    let press = ui.input(|i| i.pointer.press_origin());
    let secondary = resp.drag_started_by(egui::PointerButton::Secondary);
    // one finger held still half a second on the lanes, then dragged: a range selected from where it was pressed
    // (the view not zoomed to it), as the web app's; held on still, egui's long touch opens the menu (a secondary
    // click, its claim taken below). A finger that moved first pans as before.
    let (touch, down, now, started) = ui.input(|i| {
        (
            i.any_touches(),
            i.pointer.primary_down(),
            i.time,
            i.pointer.press_start_time(),
        )
    });
    if !(touch && down) {
        if !resp.dragged() {
            st.touch_hold = false;
        }
    } else if !st.touch_hold && !resp.dragged() && press.is_some_and(in_plot) {
        match started {
            Some(s) if now - s >= HOLD_S => st.touch_hold = true,
            Some(s) => ui
                .ctx()
                .request_repaint_after(std::time::Duration::from_secs_f64((HOLD_S - (now - s)).max(0.01))),
            None => {}
        }
    }
    if resp.drag_started() {
        st.on_minimap = press.is_some_and(|p| a.mm.top() <= p.y && p.y < a.ruler.top() && p.x >= a.plot_l);
        st.grab = None;
        st.row_drag = None;
        st.analog_drag = None;
        st.ref_drag = None;
        st.callout_drag = None;
        // a callout under the pointer: its box moved, or its arrow pointed elsewhere
        let on_callout = press.filter(|p| in_plot(*p)).and_then(|p| {
            wireskein_view::scene::callout_at(&st.callouts, p.x - a.plot_l, p.y - a.lanes_top + st.scroll_y)
        });
        if let Some(c) = on_callout {
            st.callout_drag = Some(c);
        } else if let Some(p) = press {
            if alt
                && in_plot(p)
                && let Some((key, _, h)) = cx.s.analog_at(p.y - a.lanes_top + st.scroll_y)
            {
                // Alt and a drag on an analog lane: its vertical scale moved
                st.analog_drag = Some((key, h));
            } else if p.x < a.plot_l && p.y >= a.lanes_top {
                // a row's label: reordered by dragging
                if let Some((lane, _)) = cx.s.lane_at(p.y - a.lanes_top + st.scroll_y)
                    && let Some(k) = row_key(cx.s, &lane.kind)
                {
                    st.row_drag = Some((k, p.y));
                }
            } else if (a.ruler.top()..a.ruler.bottom()).contains(&p.y) {
                st.grab = grab_at(cx, &vp, p.x - a.plot_l);
            } else if !secondary && !shift && in_plot(p) && on_ref_header(cx, p, &a, st.scroll_y).is_some() {
                st.ref_drag = on_ref_header(cx, p, &a, st.scroll_y);
            } else if !st.on_minimap && in_plot(p) && (secondary || shift || st.touch_hold) {
                st.select_from = Some((p.x - a.plot_l, secondary));
            }
        }
    }
    if resp.dragged()
        && let Some(p) = resp.interact_pointer_pos()
    {
        if st.on_minimap {
            let t = cx.s.overview_fit(a.mm.width()).t_of(p.x - a.plot_l);
            cx.run(Command::CenterOn { t });
        } else if let Some((id, part)) = st.callout_drag {
            let d = resp.drag_delta();
            match part {
                CalloutPart::Box => {
                    if d != egui::Vec2::ZERO
                        && let Some(c) = cx.s.doc.as_ref().and_then(|doc| doc.callouts.get(id))
                    {
                        let (dx, dy) = (c.dx + d.x, c.dy + d.y);
                        cx.run(Command::MoveCallout { id, dx, dy });
                    }
                }
                CalloutPart::Tip => {
                    let now = st.callouts.iter().find(|c| c.id == id).cloned();
                    if let Some(now) = now
                        && let Some(cmds) =
                            cx.s.point_callout(view, &now, (p.x - a.plot_l, p.y - a.lanes_top + st.scroll_y))
                    {
                        for c in cmds {
                            cx.run(c);
                        }
                    }
                }
                CalloutPart::More(k) => {
                    let now = st.callouts.iter().find(|c| c.id == id).cloned();
                    if let Some(now) = now
                        && let Some(cmds) =
                            cx.s.point_callout_arrow(view, &now, k, (p.x - a.plot_l, p.y - a.lanes_top + st.scroll_y))
                    {
                        for c in cmds {
                            cx.run(c);
                        }
                    }
                }
                CalloutPart::Corner => {
                    let now = st.callouts.iter().find(|c| c.id == id).cloned();
                    if let Some(now) = now {
                        let at = (p.x - a.plot_l, p.y - a.lanes_top + st.scroll_y);
                        for c in wireskein_view::scene::resize_callout(&now, at) {
                            cx.run(c);
                        }
                    }
                }
            }
        } else if let Some((key, h)) = &st.analog_drag {
            let d = resp.drag_delta().y;
            if d != 0.0 {
                cx.run(Command::ScaleAnalog {
                    key: key.clone(),
                    zoom: 1.0,
                    at: 0.5,
                    pan: (-d / h) as f64,
                });
            }
        } else if let Some(of) = st.ref_drag {
            let d = resp.drag_delta().x;
            if let (true, Some(doc)) = (d != 0.0, &cx.s.doc) {
                let seconds = (vp.t_of(d) - vp.t_of(0.0)) / doc.tick_hz;
                cx.run(match of {
                    0 => Command::ShiftReference { seconds },
                    of => Command::ShiftBeside { of, seconds },
                });
            }
        } else if let Some(g) = st.grab {
            let t = vp.t_of(p.x - a.plot_l).round() as Tick;
            match g {
                Grab::Marker(id) => cx.run(Command::MoveMarker { id, t }),
                Grab::Cursor(which) => cx.run(Command::SetCursor { which, t }),
            };
        } else if st.row_drag.is_none()
            && st.select_from.is_none()
            && st.callout_drag.is_none()
            && press.is_some_and(in_plot)
        {
            // (two fingers down: the pinch moves the view, above)
            let d = if ui.input(|i| i.multi_touch()).is_some() {
                0.0
            } else {
                resp.drag_delta().x
            };
            if d != 0.0 {
                cx.run(Command::Pan { px: -d });
            }
            st.vel = 0.0;
            st.drag_hist.push((ui.input(|i| i.time), d));
            if st.drag_hist.len() > 6 {
                st.drag_hist.remove(0);
            }
        }
    }
    if resp.drag_stopped() {
        // a marker, a callout or an analog lane's scale let go: its moves one edit, the next drag another
        if matches!(st.grab, Some(Grab::Marker(_))) || st.analog_drag.is_some() || st.callout_drag.is_some() {
            cx.run(Command::EndDrag);
        }
        let end = resp.interact_pointer_pos();
        if let (Some((x0, zoom)), Some(p)) = (st.select_from.take(), end) {
            let x1 = p.x - a.plot_l;
            if (x1 - x0).abs() > 3.0 {
                let (t0, t1) = (vp.t_of(x0.min(x1)).round() as Tick, vp.t_of(x0.max(x1)).round() as Tick);
                // (an end near a marker is put on it)
                cx.run(Command::DragRange { t0, t1 });
                if zoom {
                    cx.run(Command::ZoomToRange);
                }
            }
        } else if let (Some((k, _)), Some(p)) = (st.row_drag.take(), end) {
            // the row dropped where the pointer is: before the row under it (its upper half) or after it, with the
            // other picked lines when it is one
            if let Some(c) = cx.s.rows_dropped(&k, p.y - a.lanes_top + st.scroll_y) {
                cx.run(c);
            }
        } else if st.analog_drag.take().is_some() || st.callout_drag.take().is_some() {
        } else if st.grab.is_none() && !st.on_minimap && st.drag_hist.len() >= 2 {
            let (t0, _) = st.drag_hist[0];
            let (t1, _) = *st.drag_hist.last().unwrap_or(&(t0, 0.0));
            let sum: f32 = st.drag_hist.iter().skip(1).map(|x| x.1).sum();
            if t1 > t0 {
                st.vel = -sum / (t1 - t0) as f32;
            }
        }
        st.drag_hist.clear();
        st.grab = None;
        st.ref_drag = None;
        st.on_minimap = false;
        st.touch_hold = false;
    }
    if st.vel != 0.0 && !resp.dragged() {
        cx.run(Command::Pan { px: st.vel * dt });
        st.vel *= (-dt * 4.0).exp();
        if st.vel.abs() < 20.0 {
            st.vel = 0.0;
        }
        ui.ctx().request_repaint();
    }

    // clicks
    if resp.clicked() || resp.double_clicked() {
        let Some(p) = resp.interact_pointer_pos() else { return };
        if a.mm.top() <= p.y && p.y < a.ruler.top() && p.x >= a.plot_l {
            let t = cx.s.overview_fit(a.mm.width()).t_of(p.x - a.plot_l);
            cx.run(Command::CenterOn { t });
        } else if (a.sect.top()..a.sect.bottom()).contains(&p.y) && p.x >= a.plot_l {
            let x = p.x - a.plot_l;
            let hit = cx.s.run_sections().into_iter().find_map(|(i, s)| {
                let (t0, t1) = s.window.unwrap_or((0, n));
                (vp.x_of(t0 as f64) <= x && x <= vp.x_of(t1 as f64)).then_some(i)
            });
            if let Some(i) = hit {
                cx.run(Command::ShowSection(i));
            }
        } else if (a.bands.top()..a.bands.bottom()).contains(&p.y) && p.x >= a.plot_l {
            let shown = cx.s.bands_in(&vp);
            if let Some(b) = band_at(&shown, a.bands, p.x - a.plot_l, p.y) {
                let c = b.command();
                cx.run(c);
            }
        } else if p.x < a.plot_l && p.y >= a.lanes_top {
            let lane = cx.s.lane_at(p.y - a.lanes_top + st.scroll_y).map(|l| l.0);
            let (ctrl, shift) = ui.input(|i| (i.modifiers.command, i.modifiers.shift));
            if let Some(RowKey::Channel(k)) = lane.as_ref().and_then(|l| row_key(cx.s, &l.kind)) {
                // a channel's name pressed: chosen, and its card opened at the label (Ctrl: one more beside those
                // chosen, or let go; Shift: all from the one chosen last to this one) - the core's `label_press`
                for c in cx.s.label_press(&k, ctrl, shift) {
                    cx.run(c);
                }
            } else if let Some(lane) = &lane
                && let LaneKind::Group(id) = lane.kind
            {
                let collapsed = cx.s.layout.groups.iter().any(|g| g.id == id && g.collapsed);
                cx.run(Command::CollapseGroup {
                    id,
                    collapsed: !collapsed,
                });
            } else if let Some(lane) = lane {
                // a bus's name clicked: chosen, its details shown
                if let LaneKind::Ann { claim, .. } = &lane.kind {
                    // (pressed again: let go)
                    let now = Subject::Bus(*claim);
                    let on = cx.s.subject() == now;
                    cx.run(Command::Choose(if on { Subject::Recording } else { now }));
                }
            }
        } else if in_plot(p)
            && resp.double_clicked()
            && let Some((id, CalloutPart::Box)) =
                wireskein_view::scene::callout_at(&st.callouts, p.x - a.plot_l, p.y - a.lanes_top + st.scroll_y)
        {
            let text =
                cx.s.doc
                    .as_ref()
                    .and_then(|d| d.callouts.get(id))
                    .map(|c| c.text.clone());
            st.edit_callout = text.map(|t| (id, t, true));
        } else if in_plot(p) {
            let t = vp.t_of(p.x - a.plot_l);
            // (the item as the lane is drawn: of an I2C bus's one row its word, START / STOP or transaction)
            if let Some((lane, _)) = cx.s.lane_at(p.y - a.lanes_top + st.scroll_y)
                && let Some(item) = cx.s.ann_hit(&lane.kind, t as Tick, &vp)
                && let Some(l) = cx.s.analysis().and_then(|an| an.layer(item.claim, item.layer))
            {
                let (it, instant) = (*l.track.item(item.row), l.track.instant());
                cx.run(Command::SelectItem { item, from: None });
                // (an event at an instant has no width to show)
                if resp.double_clicked() && !instant {
                    let w = (it.e - it.s).max(1) as f64;
                    cx.run(Command::ShowRange {
                        t0: it.s as f64 - w * 0.25,
                        t1: it.e as f64 + w * 0.25,
                    });
                }
            }
        }
    }
}

/// The marker or cursor within `GRAB_PX` of x on the ruler.
fn grab_at(cx: &Ctx, vp: &Viewport, x: f32) -> Option<Grab> {
    for (k, c) in [Cursor::A, Cursor::B].into_iter().enumerate() {
        if let Some(t) = cx.s.cursors[k]
            && (vp.x_of(t as f64) - x).abs() <= GRAB_PX
        {
            return Some(Grab::Cursor(c));
        }
    }
    let d = cx.s.doc.as_ref()?;
    d.markers
        .iter()
        .find(|m| (vp.x_of(m.t as f64) - x).abs() <= GRAB_PX)
        .map(|m| Grab::Marker(m.id))
}

/// Where a row dropped at y (of the lanes) goes in the layout's order.
/// Whether a lane is a channel picked with others (`Session::picked`; one alone is the one chosen).
fn picked(s: &Session, k: &LaneKind) -> bool {
    s.picked.len() > 1 && matches!(row_key(s, k), Some(RowKey::Channel(c)) if s.picked.contains(&c))
}

fn context_menu(resp: &egui::Response, cx: &mut Ctx, view: ViewId) {
    let s = &*cx.s;
    // the core's entries, made for the place the menu was opened at (`wavemenu`)
    let items: Vec<(String, &'static str, Option<Command>)> = s
        .wave_menu(cx.t.menu_at)
        .items
        .into_iter()
        .map(|it| {
            let label = match &it.keys {
                Some(k) => format!("{}  ({k})", it.label),
                None => it.label,
            };
            (label, it.id, it.cmd)
        })
        .collect();
    let lang = s.lang;
    let claim =
        cx.t.menu_claim
            .and_then(|i| Some((i, s.analysis()?.claims.get(i)?.title())));
    let mut act = None;
    let mut picked: Option<Command> = None;
    resp.context_menu(|ui| {
        if let Some((i, title)) = &claim
            && let Some(a) = crate::steer::claim_menu(ui, lang, title)
        {
            act = Some((*i, a));
        }
        for (l, _, c) in &items {
            if ui.add_enabled(c.is_some(), egui::Button::new(l)).clicked() {
                picked = c.clone();
                ui.close();
            }
        }
    });
    if let Some(c) = picked {
        if cx.s.focus != view {
            cx.run(Command::FocusView(view));
        }
        if let Command::Ui(UiAction::ExportPng) = c {
            cx.t.png_view = Some(view.0);
        }
        cx.run(c);
    }
    if let Some((i, a)) = act {
        crate::steer::act(cx, i, a);
    }
}
