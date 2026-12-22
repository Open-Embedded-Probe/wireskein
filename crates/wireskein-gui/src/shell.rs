//! The window's structure: the bar on the left (Capture, Results, Channels, Find, Measure; Settings at its foot),
//! one side beside it, the waveform in the middle, the results list, the text and the tools opened under it, and the
//! details of what is chosen (a column at the right of a wide window, else at the right of what is under the
//! waveform). It is fixed: nothing moves by a drag that missed. With "Fixed arrangement" off (`Ui::fixed`) the same
//! panels are the dock's, dragged, split and put in windows as wanted; the bar on the left then brings them forward.
//!
//! `show_in` brings any panel forward wherever it belongs, `shown` says whether it is; what a tab's screen shows is
//! its [`Shell`] (a tab's own), how large the parts are is every tab's ([`Sizes`], kept in the settings).

use crate::app::{Ctx, Tab, Viewer};
use crate::look;
use eframe::egui::{self, Rect, RichText, Sense, Stroke, UiBuilder, pos2, vec2};
use egui_dock::{DockArea, DockState, NodeIndex, Style};
use serde::{Deserialize, Serialize};
use wireskein_view::Session;
use wireskein_view::command::Command;
use wireskein_view::text::tr;

/// An item of the bar on the left.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Side {
    Capture,
    #[default]
    Results,
    Channels,
    Find,
    Measure,
}

impl Side {
    pub const ALL: [Side; 5] = [Side::Capture, Side::Results, Side::Channels, Side::Find, Side::Measure];
    pub fn text_key(self) -> &'static str {
        match self {
            Side::Capture => "side.capture",
            Side::Results => "side.results",
            Side::Channels => "side.channels",
            Side::Find => "side.find",
            Side::Measure => "side.measure",
        }
    }
    /// The panel it shows.
    pub fn tab(self) -> Tab {
        match self {
            Side::Capture => Tab::Capture,
            Side::Results => Tab::Summary,
            Side::Channels => Tab::Channels,
            Side::Find => Tab::Search,
            Side::Measure => Tab::Tools,
        }
    }
}

/// Where a panel is in the fixed arrangement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// the waveform's
    Middle,
    /// what an item of the bar on the left shows
    Side(Side),
    /// in the side in place of what the item shows, with a way back
    Page(Side),
    /// under the waveform
    Under,
    /// the details of what is chosen
    Detail,
    Settings(crate::prefs::Page),
    /// a window over the rest, opened from the status line
    Jobs,
}

pub fn place(t: &Tab) -> Place {
    match t {
        Tab::Wave(_) => Place::Middle,
        Tab::Capture => Place::Side(Side::Capture),
        Tab::Summary | Tab::Buses => Place::Side(Side::Results),
        Tab::Channels => Place::Side(Side::Channels),
        Tab::Search => Place::Side(Side::Find),
        Tab::Tools => Place::Side(Side::Measure),
        Tab::Auto => Place::Page(Side::Capture),
        Tab::Decode | Tab::AnalysisSettings => Place::Page(Side::Results),
        Tab::Markers => Place::Page(Side::Find),
        Tab::Compare => Place::Page(Side::Measure),
        Tab::Measure | Tab::Recording | Tab::Detail => Place::Detail,
        Tab::Keys => Place::Settings(crate::prefs::Page::Keys),
        Tab::Perf => Place::Settings(crate::prefs::Page::Developer),
        Tab::Jobs => Place::Jobs,
        Tab::List(_)
        | Tab::Terminal(_)
        | Tab::Run
        | Tab::Stats
        | Tab::Periods
        | Tab::Pattern
        | Tab::Delays
        | Tab::Spectrum
        | Tab::Xy
        | Tab::Persist
        | Tab::Drafts => Place::Under,
    }
}

/// What a tab's screen shows in the fixed arrangement.
#[derive(Clone, Debug, PartialEq)]
pub struct Shell {
    pub side: Side,
    pub side_open: bool,
    /// a panel in the side in place of the item's own (`Place::Page`)
    pub page: Option<Tab>,
    /// the settings shown in place of the rest
    pub settings: Option<crate::prefs::Page>,
    /// the tools opened under the waveform, and the panel of those there in front (None: the first list)
    pub tools: Vec<Tab>,
    pub under: Option<Tab>,
    pub under_open: bool,
    pub detail_open: bool,
    pub jobs: bool,
}

impl Default for Shell {
    fn default() -> Self {
        Shell {
            side: Side::Results,
            side_open: false,
            page: None,
            settings: None,
            tools: vec![],
            under: None,
            under_open: true,
            detail_open: true,
            jobs: false,
        }
    }
}

/// How large the parts are, in points; what is under the waveform as shares of the height (a list's and a tool's of
/// their own: a table and its picture want more than a list).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sizes {
    pub side: f32,
    pub detail: f32,
    pub list: f32,
    pub tool: f32,
}

impl Default for Sizes {
    fn default() -> Self {
        Sizes {
            side: 334.0,
            detail: 300.0,
            list: 0.31,
            tool: 0.48,
        }
    }
}

pub const RAIL_W: f32 = 74.0;
/// The least the waveform keeps.
const WAVE_MIN: f32 = 260.0;
/// The details are a column of their own from this width of the window on.
pub const WIDE: f32 = 1500.0;
/// The head of what is under the waveform.
const HEAD_H: f32 = 32.0;

fn t<'k>(cx: &Ctx, k: &'k str) -> &'k str {
    tr(k, cx.s.lang)
}

/// A panel brought forward, where it belongs in the arrangement there is.
pub fn show_in(cx: &mut Ctx, dock: &mut DockState<Tab>, tab: Tab) {
    let sh = &mut cx.t.shell;
    if let Place::Settings(p) = place(&tab) {
        sh.settings = Some(p);
        return;
    }
    sh.settings = None;
    if !cx.u.fixed {
        return dock_show(dock, tab);
    }
    match place(&tab) {
        Place::Middle | Place::Settings(_) => {}
        Place::Side(s) => {
            (sh.side, sh.side_open, sh.page) = (s, true, None);
        }
        Place::Page(s) => {
            (sh.side, sh.side_open, sh.page) = (s, true, Some(tab));
        }
        Place::Under => {
            if !matches!(tab, Tab::List(_) | Tab::Terminal(_)) && !sh.tools.contains(&tab) {
                sh.tools.push(tab.clone());
            }
            sh.under = Some(tab);
            sh.under_open = true;
        }
        Place::Detail => {
            sh.detail_open = true;
            sh.under_open = true;
            if tab == Tab::Recording {
                cx.run(Command::Choose(wireskein_view::detail::Subject::Recording));
            }
        }
        Place::Jobs => sh.jobs = true,
    }
}

/// Whether a panel is one that can be seen now (in front in its place).
pub fn shown(s: &Session, sh: &Shell, fixed: bool, dock: &DockState<Tab>, tab: &Tab) -> bool {
    if let Place::Settings(p) = place(tab) {
        return sh.settings == Some(p);
    }
    if sh.settings.is_some() {
        return false;
    }
    if !fixed {
        return dock.iter_leaves().any(|(_, l)| l.tabs.get(l.active.0) == Some(tab));
    }
    match place(tab) {
        Place::Middle => matches!(tab, Tab::Wave(v) if s.views.iter().any(|x| x.id.0 == *v)),
        Place::Side(x) => sh.side_open && sh.side == x && sh.page.is_none(),
        Place::Page(_) => sh.side_open && sh.page.as_ref() == Some(tab),
        Place::Under => sh.under_open && under_front(s, sh, &[]).as_ref() == Some(tab),
        Place::Detail => sh.detail_open,
        Place::Jobs => sh.jobs,
        Place::Settings(_) => false,
    }
}

fn dock_show(dock: &mut DockState<Tab>, tab: Tab) {
    if let Some(i) = dock.find_tab(&tab) {
        let _ = dock.set_active_tab(i);
    } else {
        dock.push_to_focused_leaf(tab);
    }
}

/// The panels under the waveform: the lists (not those in windows of their own), the terminals, the tools opened.
fn under_tabs(s: &Session, sh: &Shell, away: &[u32]) -> Vec<Tab> {
    let mut v: Vec<Tab> = s
        .lists
        .iter()
        .filter(|l| !away.contains(&l.id.0))
        .map(|l| Tab::List(l.id.0))
        .collect();
    v.extend(s.terminals.iter().map(|t| Tab::Terminal(t.id.0)));
    v.extend(sh.tools.iter().cloned());
    v
}

fn under_front(s: &Session, sh: &Shell, away: &[u32]) -> Option<Tab> {
    let all = under_tabs(s, sh, away);
    sh.under
        .clone()
        .filter(|t| all.contains(t))
        .or_else(|| all.first().cloned())
}

/// The dock that shows what the fixed arrangement does: the side's panels in one leaf, the waveforms, what is under
/// them, the details.
pub fn to_dock(s: &Session, sh: &Shell, sizes: &Sizes, width: f32) -> DockState<Tab> {
    let mut waves = s.views.iter().map(|v| Tab::Wave(v.id.0));
    let mut d = DockState::new(vec![waves.next().unwrap_or(Tab::Wave(1))]);
    let w = (width - RAIL_W).max(600.0);
    let m = d.main_surface_mut();
    let [mid, _] = m.split_right(
        NodeIndex::root(),
        (1.0 - sizes.detail / w).clamp(0.5, 0.9),
        vec![Tab::Detail],
    );
    let mut side: Vec<Tab> = Side::ALL.iter().map(|x| x.tab()).collect();
    side.extend(sh.page.clone());
    let front = sh.page.clone().unwrap_or(sh.side.tab());
    let [mid, _] = m.split_left(mid, (sizes.side / (w - sizes.detail)).clamp(0.1, 0.5), side);
    let under = under_tabs(s, sh, &[]);
    let under_at = under_front(s, sh, &[]);
    let [mut mid, _] = m.split_below(mid, 1.0 - sizes.list.clamp(0.15, 0.7), under);
    let rest: Vec<Tab> = waves.collect();
    let n = rest.len();
    for (i, v) in rest.into_iter().enumerate() {
        let [_, b] = m.split_below(mid, 1.0 / (n + 1 - i) as f32, vec![v]);
        mid = b;
    }
    for t in [Some(front), under_at].into_iter().flatten() {
        if let Some(i) = d.find_tab(&t) {
            let _ = d.set_active_tab(i);
        }
    }
    d
}

/// A part of the screen drawn in its rectangle, on the frame's colour.
fn part<R>(
    ui: &mut egui::Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    r: Rect,
    f: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let mut child = ui.new_child(
        UiBuilder::new()
            .id_salt(egui::Id::unique(id))
            .max_rect(r)
            .layout(egui::Layout::top_down(egui::Align::Min)),
    );
    child.set_clip_rect(r.intersect(ui.clip_rect()));
    f(&mut child)
}

/// The edge between two parts, dragged to size them: how far this frame, along x or y.
fn edge(
    ui: &egui::Ui,
    id: impl std::hash::Hash + std::fmt::Debug,
    r: Rect,
    upright: bool,
    c: egui::Color32,
) -> (f32, bool) {
    let grab = if upright {
        r.expand2(vec2(3.0, 0.0))
    } else {
        r.expand2(vec2(0.0, 3.0))
    };
    let resp = ui.interact(grab, ui.scope_id().with(egui::Id::unique(id)), Sense::click_and_drag());
    let hot = resp.hovered() || resp.dragged();
    if hot {
        ui.ctx().set_cursor_icon(if upright {
            egui::CursorIcon::ResizeHorizontal
        } else {
            egui::CursorIcon::ResizeVertical
        });
    }
    let st = Stroke::new(
        if hot { 2.0 } else { 1.0 },
        if hot { ui.visuals().hyperlink_color } else { c },
    );
    if upright {
        ui.painter().vline(r.center().x, r.y_range(), st);
    } else {
        ui.painter().hline(r.x_range(), r.center().y, st);
    }
    let d = resp.drag_delta();
    (if upright { d.x } else { d.y }, resp.double_clicked())
}

/// A side's content: room around it, scrolled.
fn padded<R>(ui: &mut egui::Ui, salt: &str, f: impl FnOnce(&mut egui::Ui) -> R) {
    egui::ScrollArea::vertical()
        .id_salt(salt)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            egui::Frame::NONE
                .inner_margin(egui::Margin {
                    left: 14,
                    right: 14,
                    top: 10,
                    bottom: 16,
                })
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.set_max_width(ui.available_width());
                    f(ui)
                });
        });
}

/// The whole of a tab's screen between its bars, in the window's middle. `salt`: the ids' own part (a tab in a
/// window of its own: its key; the main window: 0).
pub fn screen(ui: &mut egui::Ui, cx: &mut Ctx, dock: &mut DockState<Tab>, salt: u64) {
    let full = ui.available_rect_before_wrap();
    let pal = cx.u.pal;
    ui.painter().rect_filled(full, 0.0, pal.panel);
    let rail = Rect::from_min_max(full.min, pos2(full.left() + RAIL_W, full.bottom()));
    part(ui, ("rail", salt), rail, |ui| self::rail(ui, cx, dock));
    ui.painter()
        .vline(rail.right(), rail.y_range(), Stroke::new(1.0, pal.line));
    let rest = Rect::from_min_max(pos2(rail.right() + 1.0, full.top()), full.max);
    if cx.t.shell.settings.is_some() {
        part(ui, ("settings", salt), rest, |ui| crate::prefs::show(ui, cx));
    } else if cx.u.fixed {
        arranged(ui, cx, rest, full.width(), salt);
    } else {
        let mut added = vec![];
        part(ui, ("free", salt), rest, |ui| {
            let mut v = Viewer {
                cx: cx.lend(),
                added: &mut added,
                salt,
            };
            let mut area = DockArea::new(dock);
            if salt != 0 {
                area = area.id(egui::Id::unique(("tab-window-dock", salt)));
            }
            area.style(Style::from_egui(ui.style().as_ref()))
                .show_add_buttons(true)
                .show_leaf_collapse_buttons(false)
                .show_inside(ui, &mut v);
        });
        for t in added {
            show_in(cx, dock, t);
        }
    }
    jobs_window(ui.ctx(), cx, salt);
}

/// The bar on the left. In the fixed arrangement the item shown pressed again folds its side away.
fn rail(ui: &mut egui::Ui, cx: &mut Ctx, dock: &mut DockState<Tab>) {
    let pal = cx.u.pal;
    let fixed = cx.u.fixed;
    ui.spacing_mut().item_spacing.y = 3.0;
    let r = ui.max_rect().shrink2(vec2(5.0, 6.0));
    ui.scope_builder(UiBuilder::new().max_rect(r), |ui| {
        for side in Side::ALL {
            let on = shown(cx.s, &cx.t.shell, fixed, dock, &side.tab())
                || fixed && cx.t.shell.settings.is_none() && cx.t.shell.side_open && cx.t.shell.side == side;
            if look::rail_button(ui, &pal, Some(side), t(cx, side.text_key()), on).clicked() {
                if on && fixed && cx.t.shell.page.is_none() {
                    cx.t.shell.side_open = false;
                } else {
                    show_in(cx, dock, side.tab());
                }
            }
        }
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            let on = cx.t.shell.settings.is_some();
            let r = look::rail_button(ui, &pal, None, t(cx, "side.settings"), on);
            if r.on_hover_text("Ctrl+,").clicked() {
                cx.t.shell.settings = (!on).then_some(cx.u.settings_page);
            }
        });
    });
}

/// The fixed arrangement: the side, the waveforms, what is under them, the details.
fn arranged(ui: &mut egui::Ui, cx: &mut Ctx, area: Rect, window_w: f32, salt: u64) {
    let pal = cx.u.pal;
    // with nothing open only the start screen (and the side, once asked for)
    let open = cx.s.doc.is_some();
    let mut sizes = cx.u.sizes;
    let wide = window_w >= WIDE;
    let mut x0 = area.left();
    let mut x1 = area.right();

    if cx.t.shell.side_open {
        let w = sizes.side.clamp(240.0, (area.width() - WAVE_MIN).clamp(240.0, 760.0));
        let r = Rect::from_min_max(area.min, pos2(x0 + w, area.bottom()));
        part(ui, ("side", salt), r, |ui| side(ui, cx));
        x0 = r.right() + 1.0;
        let line = Rect::from_min_max(pos2(r.right(), r.top()), pos2(x0, r.bottom()));
        let (d, reset) = edge(ui, ("side-edge", salt), line, true, pal.line);
        sizes.side = if reset { Sizes::default().side } else { w + d };
    }
    let column = wide && open && cx.t.shell.detail_open;
    if column {
        let w = sizes.detail.clamp(230.0, (x1 - x0 - WAVE_MIN).clamp(230.0, 640.0));
        let r = Rect::from_min_max(pos2(x1 - w, area.top()), area.max);
        part(ui, ("detail", salt), r, |ui| {
            padded(ui, "detail-scroll", |ui| crate::detail::show(ui, cx))
        });
        x1 = r.left() - 1.0;
        let line = Rect::from_min_max(pos2(x1, r.top()), pos2(r.left(), r.bottom()));
        let (d, reset) = edge(ui, ("detail-edge", salt), line, true, pal.line);
        sizes.detail = if reset { Sizes::default().detail } else { w - d };
    }

    let mid = Rect::from_min_max(pos2(x0, area.top()), pos2(x1, area.bottom()));
    let away = cx.t.os_lists.clone();
    let front = under_front(cx.s, &cx.t.shell, &away);
    let mut waves = mid;
    // (with nothing open, a tool asked for all the same: a definition written before there is a recording)
    if open || !cx.t.shell.tools.is_empty() {
        let tool = matches!(&front, Some(t) if !matches!(t, Tab::List(_) | Tab::Terminal(_)));
        let share = if tool { sizes.tool } else { sizes.list };
        let h = if cx.t.shell.under_open {
            (mid.height() * share).clamp(110.0, (mid.height() - 160.0).max(110.0))
        } else {
            HEAD_H
        };
        let r = Rect::from_min_max(pos2(mid.left(), mid.bottom() - h), mid.max);
        waves.max.y = r.top() - 1.0;
        under(ui, cx, r, front, !wide, &mut sizes, salt);
        let line = Rect::from_min_max(pos2(mid.left(), waves.max.y), pos2(mid.right(), r.top()));
        if cx.t.shell.under_open {
            let (d, reset) = edge(ui, ("under-edge", salt), line, false, pal.line);
            let def = Sizes::default();
            let to = ((h - d) / mid.height().max(1.0)).clamp(0.1, 0.85);
            let to = |def: f32| if reset { def } else { to };
            // (moved only by a drag: a window made smaller leaves the share as it was)
            if d != 0.0 || reset {
                if tool {
                    sizes.tool = to(def.tool);
                } else {
                    sizes.list = to(def.list);
                }
            }
        } else {
            ui.painter()
                .hline(line.x_range(), line.center().y, Stroke::new(1.0, pal.line));
        }
    }
    cx.u.sizes = sizes;

    // the waveforms, one under the other
    let views: Vec<_> = cx.s.views.iter().map(|v| v.id).collect();
    let n = if open { views.len() } else { 1 };
    let h = waves.height() / n.max(1) as f32;
    for (i, v) in views.into_iter().take(n).enumerate() {
        let top = waves.top() + h * i as f32;
        let r = Rect::from_min_max(
            pos2(waves.left(), top + if i > 0 { 1.0 } else { 0.0 }),
            pos2(waves.right(), top + h),
        );
        if i > 0 {
            ui.painter().hline(r.x_range(), top, Stroke::new(1.0, pal.line));
        }
        part(ui, ("wave", salt, v.0), r, |ui| {
            let r = r.shrink2(vec2(6.0, 3.0));
            ui.scope_builder(UiBuilder::new().max_rect(r), |ui| crate::wave::show(ui, cx, v));
        });
    }
}

/// The side's content: its title, or the way back from a page, and the panel.
fn side(ui: &mut egui::Ui, cx: &mut Ctx) {
    let side = cx.t.shell.side;
    let page = cx.t.shell.page.clone();
    let tab = page.clone().unwrap_or(side.tab());
    padded(ui, &format!("side-{tab:?}"), |ui| {
        if page.is_some() {
            let back = format!("‹ {}", t(cx, side.text_key()));
            if ui.link(back).on_hover_text(t(cx, "side.back")).clicked() {
                cx.t.shell.page = None;
            }
            look::title(ui, t(cx, tab.text_key()));
            ui.add_space(4.0);
        }
        crate::app::panel_ui(ui, cx, &tab);
    });
}

/// A panel's name on the head of what is under the waveform.
fn under_name(cx: &Ctx, tab: &Tab, all: &[Tab]) -> String {
    let nth = |f: fn(&Tab) -> bool| all.iter().filter(|t| f(t)).position(|t| t == tab).unwrap_or(0) + 1;
    let many = |f: fn(&Tab) -> bool| all.iter().filter(|t| f(t)).count() > 1;
    let (key, f): (&str, fn(&Tab) -> bool) = match tab {
        Tab::List(_) => ("bottom.list", |t| matches!(t, Tab::List(_))),
        Tab::Terminal(_) => ("bottom.text", |t| matches!(t, Tab::Terminal(_))),
        t => return tr(t.text_key(), cx.s.lang).to_string(),
    };
    if many(f) {
        format!("{} {}", t(cx, key), nth(f))
    } else {
        t(cx, key).to_string()
    }
}

/// What is under the waveform: its head (each panel there, its × where it can go), the panel in front, and in a
/// narrower window the details at its right.
fn under(ui: &mut egui::Ui, cx: &mut Ctx, r: Rect, front: Option<Tab>, detail: bool, sizes: &mut Sizes, salt: u64) {
    let pal = cx.u.pal;
    let away = cx.t.os_lists.clone();
    let all = under_tabs(cx.s, &cx.t.shell, &away);
    let detail = detail && cx.t.shell.detail_open && cx.t.shell.under_open;
    let mut left = r;
    if detail {
        let w = sizes.detail.clamp(230.0, (r.width() * 0.5).clamp(230.0, 640.0));
        let d = Rect::from_min_max(pos2(r.right() - w, r.top()), r.max);
        part(ui, ("detail", salt), d, |ui| {
            padded(ui, "detail-scroll", |ui| crate::detail::show(ui, cx))
        });
        left.max.x = d.left() - 1.0;
        let line = Rect::from_min_max(pos2(left.right(), r.top()), pos2(d.left(), r.bottom()));
        let (dx, reset) = edge(ui, ("detail-edge", salt), line, true, pal.line);
        sizes.detail = if reset { Sizes::default().detail } else { w - dx };
    }
    let head = Rect::from_min_max(left.min, pos2(left.right(), left.top() + HEAD_H));
    let open = cx.t.shell.under_open;
    let mut close: Option<Tab> = None;
    part(ui, ("under-head", salt), head, |ui| {
        ui.scope_builder(UiBuilder::new().max_rect(head.shrink2(vec2(8.0, 4.0))), |ui| {
            // the buttons at the right first: the panels' names take what is left, scrolled when there are many
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (mark, tip) = if open {
                    ("▼", "bottom.hide")
                } else {
                    ("▲", "bottom.show")
                };
                if ui.small_button(mark).on_hover_text(t(cx, tip)).clicked() {
                    cx.t.shell.under_open = !open;
                }
                let on = cx.t.shell.detail_open;
                let tip = if on { "detail.close" } else { "detail.open" };
                if ui
                    .add(egui::Button::selectable(on, t(cx, "panel.detail")))
                    .on_hover_text(t(cx, tip))
                    .clicked()
                {
                    cx.t.shell.detail_open = !on;
                    if !on {
                        cx.t.shell.under_open = true;
                    }
                }
                ui.add_space(6.0);
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    egui::ScrollArea::horizontal()
                        .id_salt("under-tabs")
                        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                        .show(ui, |ui| {
                            for tab in &all {
                                let on = open && front.as_ref() == Some(tab);
                                let name = under_name(cx, tab, &all);
                                if ui.add(egui::Button::selectable(on, name)).clicked() {
                                    cx.t.shell.under = Some(tab.clone());
                                    cx.t.shell.under_open = true;
                                }
                                let goes = match tab {
                                    Tab::List(_) => cx.s.lists.len() > 1,
                                    _ => true,
                                };
                                if goes && ui.small_button("×").on_hover_text(t(cx, "settings.close")).clicked() {
                                    close = Some(tab.clone());
                                }
                            }
                            // the text on a bus: a terminal made at the first click
                            if cx.s.terminals.is_empty()
                                && ui.add(egui::Button::selectable(false, t(cx, "bottom.text"))).clicked()
                            {
                                crate::steer::add_terminal(cx, None);
                            }
                        });
                });
            });
        });
    });
    // (one closed is not drawn again this frame: a tool drawn goes on working)
    let front = front.filter(|t| close.as_ref() != Some(t));
    match close {
        Some(Tab::List(l)) => {
            cx.run(Command::CloseList(wireskein_view::list::ListId(l)));
        }
        Some(Tab::Terminal(x)) => {
            cx.run(Command::CloseTerminal(wireskein_view::terminal::TermId(x)));
        }
        Some(tab) => {
            closed(cx, &tab);
            cx.t.shell.tools.retain(|t| *t != tab);
        }
        None => {}
    }
    let Some(tab) = front.filter(|_| open) else { return };
    let body = Rect::from_min_max(pos2(left.left(), head.bottom()), left.max).shrink2(vec2(10.0, 2.0));
    ui.painter().hline(
        left.x_range(),
        head.bottom(),
        Stroke::new(1.0, pal.line.gamma_multiply(0.6)),
    );
    part(ui, ("under", salt, format!("{tab:?}")), body, |ui| {
        if matches!(tab, Tab::List(_) | Tab::Terminal(_)) {
            crate::app::panel_ui(ui, cx, &tab);
        } else {
            egui::ScrollArea::vertical()
                .id_salt("tool")
                .auto_shrink([false, false])
                .show(ui, |ui| crate::app::panel_ui(ui, cx, &tab));
        }
    });
}

/// What a panel closed leaves off (the measurements follow the view only while their panel is there).
pub(crate) fn closed(cx: &mut Ctx, tab: &Tab) {
    if *tab == Tab::Stats {
        cx.run(Command::Measure(wireskein_view::stats::MeasureCmd::On(false)));
    }
}

/// The background work, in a window over the rest (the status line opens it).
fn jobs_window(ctx: &egui::Context, cx: &mut Ctx, salt: u64) {
    if !cx.t.shell.jobs {
        return;
    }
    let mut open = true;
    egui::Window::new(RichText::new(t(cx, "panel.jobs")).size(15.0))
        .id(egui::Id::unique(("jobs-window", salt)))
        .open(&mut open)
        .collapsible(false)
        .default_width(420.0)
        .max_height(360.0)
        .vscroll(true)
        .anchor(egui::Align2::LEFT_BOTTOM, [RAIL_W + 8.0, -34.0])
        .show(ctx, |ui| crate::app::panel_ui(ui, cx, &Tab::Jobs));
    if !open {
        cx.t.shell.jobs = false;
    }
}
