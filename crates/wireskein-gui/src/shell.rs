//! The window's structure (docs/design.md §6): the ribbon above (`ribbon`: Capture, Channels, Analysis, Tools, View;
//! what the core's `wireskein_view::ribbon` says is in each), the line of results (`resultline`), the waveform, and
//! below it the lists (the results lists, the channels' table, the buses' table, the text, the tools opened), with
//! what is chosen at their right. No panes at the sides. It is fixed: nothing moves by a drag that missed. With
//! "Fixed arrangement" off (`Ui::fixed`) the same panels are the dock's, dragged, split and put in windows as
//! wanted.
//!
//! `show_in` brings any panel forward wherever it belongs, `shown` says whether it is. A panel that is no list
//! (the capture's every setting, "Add a bus", the search, the markers) drops below the band from its group, over
//! the waveform, until closed ([`Place::Drop`]). What a tab's screen shows is its [`Shell`] and its session's
//! `screen` (the ribbon's tab, the band folded, the lists folded: the core's, the same on the web); how large the
//! parts are is every tab's ([`Sizes`], kept in the settings).

use crate::app::{Ctx, Tab, Viewer};
use eframe::egui::{self, Rect, RichText, Sense, Stroke, UiBuilder, pos2, vec2};
use egui_dock::{DockArea, DockState, NodeIndex, Style};
use serde::{Deserialize, Serialize};
use wireskein_view::Session;
use wireskein_view::command::Command;
use wireskein_view::detail::Subject;
use wireskein_view::ribbon::{Bottom, RibbonTab, ScreenCmd};
use wireskein_view::text::tr;

/// An item of the bar on the left of the arrangement before this one: read from what was kept then
/// (`config::ShellKept`), and the names the free arrangement's side leaf was made of.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Side {
    Capture,
    #[default]
    Results,
    Channels,
    Find,
    Measure,
}

/// Where a panel is in the fixed arrangement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    /// the waveform's
    Middle,
    /// dropped below the band of a tab of the ribbon, from its group, until closed
    Drop(RibbonTab),
    /// among the lists under the waveform
    Under,
    /// what is chosen, at the right of the lists
    Detail,
    Settings(crate::prefs::Page),
    /// a window over the rest, opened from the status line
    Jobs,
}

/// Where a panel is (the core's `ribbon::place_of`, by the panel's name: the same on the web).
pub fn place(t: &Tab) -> Place {
    use wireskein_view::ribbon::Place as P;
    let name = match t {
        Tab::Wave(_) => "wave".to_string(),
        Tab::List(_) => "list".to_string(),
        t => t.api_name().unwrap_or_default(),
    };
    match wireskein_view::ribbon::place_of(&name) {
        P::Middle => Place::Middle,
        P::Drop(rt) => Place::Drop(rt),
        P::Under => Place::Under,
        P::Detail => Place::Detail,
        P::Settings("keys") => Place::Settings(crate::prefs::Page::Keys),
        P::Settings(_) => Place::Settings(crate::prefs::Page::Developer),
        P::Jobs => Place::Jobs,
    }
}

/// What a tab's screen shows in the fixed arrangement, beyond its session's `screen`.
#[derive(Clone, Debug, PartialEq)]
pub struct Shell {
    /// the settings shown in place of the rest
    pub settings: Option<crate::prefs::Page>,
    /// the panel in front under the waveform among several of a kind (None: the first list). The tools opened
    /// there are the session's (`Screen::tools`, `tools_open`): one closed stays closed until asked for again
    pub under: Option<Tab>,
    /// the session's list in front as last seen here (another: changed by a command, followed)
    pub bottom_seen: Bottom,
    /// the panel dropped below the band (`Place::Drop`)
    pub drop: Option<Tab>,
    /// where along the band the group it dropped from is
    pub drop_x: f32,
    /// what is chosen shown at the right of the lists (a result row, a marker, a range, a bus), and for the
    /// recording and a channel too (the pulse at the pointer, the cursors)
    pub detail_open: bool,
    pub detail_always: bool,
    pub jobs: bool,
    /// where the card of the channels chosen stands (the top of the first one's label, where the plot begins) and
    /// the panel it is kept in: said by the waveform as it draws its labels, taken by `screen`
    pub card_at: Option<(egui::Pos2, Rect)>,
    /// the band as it was drawn last: the room it had, what its groups took, and those folded (the tests': a
    /// group that does not fit folds, none is cut)
    pub band: BandFit,
}

/// How the band's groups fitted its room when it was drawn last.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct BandFit {
    pub room: f32,
    pub used: f32,
    pub groups: usize,
    pub folded: usize,
}

impl Default for Shell {
    fn default() -> Self {
        Shell {
            settings: None,
            under: None,
            bottom_seen: Bottom::Results,
            drop: None,
            drop_x: 0.0,
            detail_open: true,
            detail_always: false,
            jobs: false,
            card_at: None,
            band: BandFit::default(),
        }
    }
}

/// How large the parts are, in points; what is under the waveform as a share of the height - one share whatever is
/// in front there (a list, a table, a tool), so a tab opened or changed never moves the waveform: the height is the
/// one set by a drag of the edge, or the first, and what is in front scrolls inside it (a tool had a share of its
/// own, taller: every tool opened or left made the waveform jump; one kept by that version is read and let go).
/// `side`: the arrangement before this one's, kept for the free arrangement made from this one.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sizes {
    pub side: f32,
    pub detail: f32,
    pub list: f32,
}

impl Default for Sizes {
    fn default() -> Self {
        Sizes {
            side: 334.0,
            detail: 300.0,
            list: 0.31,
        }
    }
}

/// The least the waveform keeps.
const WAVE_MIN: f32 = 120.0;
/// The head of what is under the waveform.
const HEAD_H: f32 = 32.0;

fn t<'k>(cx: &Ctx, k: &'k str) -> &'k str {
    tr(k, cx.s.lang)
}

/// The list below a panel is, as the session names it (the core's `ribbon::bottom_of`).
pub fn bottom_of(tab: &Tab) -> Bottom {
    match tab {
        Tab::List(_) => Bottom::Results,
        t => wireskein_view::ribbon::bottom_of(&t.api_name().unwrap_or_default()),
    }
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
        Place::Drop(rt) => {
            // (a band folded is unfolded for it: nothing drops from a band that is not there)
            cx.s.screen.apply(ScreenCmd::Show(rt));
            sh.drop = Some(tab);
        }
        Place::Under => {
            // (a tool is opened by the session: `ScreenCmd::Bottom` of it)
            let b = bottom_of(&tab);
            sh.under = Some(tab);
            sh.bottom_seen = b.clone();
            cx.s.screen.apply(ScreenCmd::Bottom(b));
        }
        Place::Detail => {
            sh.detail_open = true;
            sh.detail_always = true;
            let _ = cx.s.apply(Command::Screen(ScreenCmd::ListsOpen(true)));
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
        Place::Drop(rt) => sh.drop.as_ref() == Some(tab) && s.screen.tab == rt && !s.screen.folded,
        Place::Under => s.lists_open() && under_front(s, sh, &[]).as_ref() == Some(tab),
        Place::Detail => sh.detail_open && s.lists_open() && detail_wanted(s, sh),
        Place::Jobs => sh.jobs,
        Place::Settings(_) => false,
    }
}

/// What is chosen is shown at the right of the lists: a result row, a marker, a range or a bus by itself; the
/// recording and a channel (whose settings are the ribbon's) only when asked for.
fn detail_wanted(s: &Session, sh: &Shell) -> bool {
    if s.doc.is_none() || !sh.detail_open {
        return false;
    }
    sh.detail_always || !matches!(s.subject(), Subject::Recording | Subject::Channel(_))
}

fn dock_show(dock: &mut DockState<Tab>, tab: Tab) {
    if let Some(i) = dock.find_tab(&tab) {
        let _ = dock.set_active_tab(i);
    } else {
        dock.push_to_focused_leaf(tab);
    }
}

/// The tools opened under the waveform (the session's `Screen::tools`), those this app has a panel for.
pub fn tools_open(s: &Session) -> Vec<Tab> {
    s.screen
        .tools
        .iter()
        .filter_map(|n| Tab::from_api_name(n))
        .filter(|t| {
            place(t) == Place::Under && !matches!(t, Tab::List(_) | Tab::Terminal(_) | Tab::Channels | Tab::Buses)
        })
        .collect()
}

/// The panels under the waveform: the lists (not those in windows of their own), the channels' and the buses'
/// tables, the terminals, the tools opened.
fn under_tabs(s: &Session, sh: &Shell, away: &[u32]) -> Vec<Tab> {
    let mut v: Vec<Tab> = s
        .lists
        .iter()
        .filter(|l| !away.contains(&l.id.0))
        .map(|l| Tab::List(l.id.0))
        .collect();
    // what was read first (the results, the text views opened beside them: one that is a list's own is drawn in
    // its list), then the two tables of settings, then the tools opened
    v.extend(
        s.terminals
            .iter()
            .filter(|t| t.of_list.is_none())
            .map(|t| Tab::Terminal(t.id.0)),
    );
    v.push(Tab::Channels);
    v.push(Tab::Buses);
    let _ = sh;
    v.extend(tools_open(s));
    v
}

fn under_front(s: &Session, sh: &Shell, away: &[u32]) -> Option<Tab> {
    let all = under_tabs(s, sh, away);
    // with nothing open the channels' table (the device's lines) is what there is to see
    let first = if s.doc.is_none() {
        Some(Tab::Channels)
    } else {
        all.first().cloned()
    };
    sh.under.clone().filter(|t| all.contains(t)).or(first)
}

/// The dock that shows what the fixed arrangement does: the panels that drop from the band in one leaf at the
/// left, the waveforms, what is under them, the details.
pub fn to_dock(s: &Session, sh: &Shell, sizes: &Sizes, width: f32) -> DockState<Tab> {
    let mut waves = s.views.iter().map(|v| Tab::Wave(v.id.0));
    let mut d = DockState::new(vec![waves.next().unwrap_or(Tab::Wave(1))]);
    let w = width.max(600.0);
    let m = d.main_surface_mut();
    let [mid, _] = m.split_right(
        NodeIndex::root(),
        (1.0 - sizes.detail / w).clamp(0.5, 0.9),
        vec![Tab::Detail],
    );
    let mut side = vec![Tab::Capture, Tab::Summary, Tab::Search, Tab::Tools];
    side.extend(sh.drop.clone().filter(|t| !side.contains(t)));
    let front = sh.drop.clone().unwrap_or(match s.screen.tab {
        RibbonTab::Capture => Tab::Capture,
        RibbonTab::Tools => Tab::Tools,
        _ => Tab::Summary,
    });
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
    if cx.t.shell.settings.is_some() {
        part(ui, ("settings", salt), full, |ui| crate::prefs::show(ui, cx));
    } else if cx.u.fixed {
        arranged(ui, cx, full, salt);
    } else {
        // the ribbon over the dock: every action is where it is in the fixed arrangement
        let (top, _) = crate::ribbon::show(ui, cx, full, salt);
        let rest = Rect::from_min_max(pos2(full.left(), top), full.max);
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
        // a panel the ribbon asked for: the dock's
        if let Some(t) = cx.t.shell.drop.take() {
            dock_show(dock, t);
        }
    }
    jobs_window(ui.ctx(), cx, salt);
    // the card of the channels chosen, at the label the waveform said (no waveform drawn: in the middle's corner)
    if cx.s.screen.card {
        let (at, bounds) =
            cx.t.shell
                .card_at
                .take()
                .unwrap_or((full.min + egui::vec2(210.0, 160.0), full));
        crate::chancard::show(ui.ctx(), cx, at, bounds, salt);
    } else {
        cx.t.shell.card_at = None;
    }
}

/// The fixed arrangement: the ribbon, the line of results, the waveforms, what is under them.
fn arranged(ui: &mut egui::Ui, cx: &mut Ctx, area: Rect, salt: u64) {
    let pal = cx.u.pal;
    let open = cx.s.doc.is_some();
    let mut sizes = cx.u.sizes;
    // a list brought to the front by a command (the palette, the automation API): followed
    if cx.s.screen.bottom != cx.t.shell.bottom_seen {
        let b = cx.s.screen.bottom.clone();
        let all = under_tabs(cx.s, &cx.t.shell, &cx.t.os_lists);
        cx.t.shell.under = match &b {
            Bottom::Tool(name) => Tab::from_api_name(name).filter(|t| all.contains(t)),
            b => all.into_iter().find(|t| bottom_of(t) == *b),
        };
        cx.t.shell.bottom_seen = b;
    }
    // the line of results: at the right of the ribbon's tabs, or with too little room there a row of its own
    let (mut top, beside) = crate::ribbon::show(ui, cx, area, salt);
    let line = beside.unwrap_or(Rect::from_min_max(
        pos2(area.left(), top),
        pos2(area.right(), top + crate::resultline::HEIGHT),
    ));
    part(ui, ("result-line", salt), line, |ui| {
        crate::resultline::show(ui, cx, line)
    });
    if beside.is_none() {
        ui.painter()
            .hline(line.x_range(), line.bottom(), Stroke::new(1.0, pal.line));
        top = line.bottom() + 1.0;
    }
    let mid = Rect::from_min_max(pos2(area.left(), top), area.max);

    let away = cx.t.os_lists.clone();
    let front = under_front(cx.s, &cx.t.shell, &away);
    let mut waves = mid;
    {
        // one height whatever is in front (`Sizes`)
        let h = if cx.s.lists_open() {
            (mid.height() * sizes.list).clamp(110.0, (mid.height() - WAVE_MIN).max(110.0))
        } else {
            HEAD_H
        };
        let r = Rect::from_min_max(pos2(mid.left(), mid.bottom() - h), mid.max);
        waves.max.y = r.top() - 1.0;
        under(ui, cx, r, front, &mut sizes, salt);
        let line = Rect::from_min_max(pos2(mid.left(), waves.max.y), pos2(mid.right(), r.top()));
        if cx.s.lists_open() {
            let (d, reset) = edge(ui, ("under-edge", salt), line, false, pal.line);
            let def = Sizes::default();
            let to = ((h - d) / mid.height().max(1.0)).clamp(0.1, 0.85);
            let to = |def: f32| if reset { def } else { to };
            // (moved only by a drag: a window made smaller leaves the share as it was)
            if d != 0.0 || reset {
                sizes.list = to(def.list);
            }
        } else {
            ui.painter()
                .hline(line.x_range(), line.center().y, Stroke::new(1.0, pal.line));
        }
    }
    cx.u.sizes = sizes;

    // the waveforms, one under the other (with nothing open: the start)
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
            let r = r.shrink2(vec2(0.0, 2.0));
            ui.scope_builder(UiBuilder::new().max_rect(r), |ui| crate::wave::show(ui, cx, v));
        });
    }
    // a panel dropped below the band, over the waveform
    crate::ribbon::dropped(ui, cx, Rect::from_min_max(pos2(area.left(), top), area.max), salt);
}

/// A panel's name on the head of what is under the waveform.
fn under_name(cx: &Ctx, tab: &Tab, all: &[Tab]) -> String {
    let nth = |f: fn(&Tab) -> bool| all.iter().filter(|t| f(t)).position(|t| t == tab).unwrap_or(0) + 1;
    let many = |f: fn(&Tab) -> bool| all.iter().filter(|t| f(t)).count() > 1;
    let (key, f): (&str, fn(&Tab) -> bool) = match tab {
        Tab::List(_) => ("bottom.list", |t| matches!(t, Tab::List(_))),
        Tab::Terminal(_) => ("bottom.text", |t| matches!(t, Tab::Terminal(_))),
        Tab::Channels => return tr(Bottom::Channels.text_key(), cx.s.lang).to_string(),
        Tab::Buses => return tr(Bottom::Buses.text_key(), cx.s.lang).to_string(),
        t => return tr(t.text_key(), cx.s.lang).to_string(),
    };
    if many(f) {
        format!("{} {}", t(cx, key), nth(f))
    } else {
        t(cx, key).to_string()
    }
}

/// What is under the waveform: its head (each list and tool there, its × where it can go), the one in front, and
/// what is chosen at its right.
fn under(ui: &mut egui::Ui, cx: &mut Ctx, r: Rect, front: Option<Tab>, sizes: &mut Sizes, salt: u64) {
    let pal = cx.u.pal;
    let away = cx.t.os_lists.clone();
    let all = under_tabs(cx.s, &cx.t.shell, &away);
    let open = cx.s.lists_open();
    let detail = open && detail_wanted(cx.s, &cx.t.shell);
    let head = Rect::from_min_max(r.min, pos2(r.right(), r.top() + HEAD_H));
    let mut close: Option<Tab> = None;
    let has_doc = cx.s.doc.is_some();
    let n_picked = cx.s.picked.len();
    part(ui, ("under-head", salt), head, |ui| {
        ui.scope_builder(UiBuilder::new().max_rect(head.shrink2(vec2(8.0, 4.0))), |ui| {
            // the buttons at the right first: the panels' names take what is left, scrolled when there are many
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (mark, tip) = if open {
                    ("▼", "bottom.fold")
                } else {
                    ("▲", "bottom.unfold")
                };
                let r = ui.button(format!("{} {mark}", t(cx, tip)));
                crate::panels::read_as(ui, &r, t(cx, tip));
                if r.clicked() {
                    let _ = cx.s.apply(Command::Screen(ScreenCmd::ListsOpen(!open)));
                }
                if has_doc {
                    // named for what it shows, pressed while it is open
                    if ui
                        .add(egui::Button::selectable(detail, t(cx, "bottom.detail")))
                        .on_hover_text(t(cx, "bottom.detail_tip"))
                        .clicked()
                    {
                        cx.t.shell.detail_open = !detail;
                        cx.t.shell.detail_always = !detail;
                        if !detail {
                            let _ = cx.s.apply(Command::Screen(ScreenCmd::ListsOpen(true)));
                        }
                    }
                }
                ui.add_space(6.0);
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    egui::ScrollArea::horizontal()
                        .id_salt("under-tabs")
                        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                        .show(ui, |ui| {
                            for tab in &all {
                                let b = bottom_of(tab);
                                // (the tables of settings: after a divider, quieter than what is looked at)
                                if *tab == Tab::Channels {
                                    let (r, _) = ui.allocate_exact_size(egui::vec2(17.0, 16.0), Sense::hover());
                                    let line = Stroke::new(1.0, pal.dim.gamma_multiply(0.7));
                                    ui.painter().vline(r.center().x, r.y_range(), line);
                                }
                                let on = open && front.as_ref() == Some(tab);
                                let mut name = under_name(cx, tab, &all);
                                if *tab == Tab::Channels && n_picked > 0 {
                                    name = format!("{name}  {n_picked}");
                                }
                                let can = has_doc || !matches!(tab, Tab::List(_) | Tab::Buses);
                                let name = if b.settings() {
                                    RichText::new(name).small()
                                } else {
                                    RichText::new(name)
                                };
                                let r = ui.add_enabled(can, egui::Button::selectable(on, name));
                                let tip = b.tip_key();
                                let r = if tip.is_empty() {
                                    r
                                } else {
                                    r.on_hover_text(t(cx, tip)).on_disabled_hover_text(t(cx, tip))
                                };
                                if r.clicked() {
                                    cx.t.shell.under = Some(tab.clone());
                                    cx.t.shell.bottom_seen = b.clone();
                                    cx.s.screen.apply(ScreenCmd::Bottom(b));
                                }
                                let goes = match tab {
                                    Tab::List(_) => cx.s.lists.len() > 1,
                                    Tab::Channels | Tab::Buses => false,
                                    _ => true,
                                };
                                if goes && ui.small_button("×").on_hover_text(t(cx, "settings.close")).clicked() {
                                    close = Some(tab.clone());
                                }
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
            // (closed in the session: the results come to the front where it was in front)
            if let Some(name) = tab.api_name() {
                cx.run(Command::Screen(ScreenCmd::CloseTool(name)));
            }
        }
        None => {}
    }
    let Some(tab) = front.filter(|_| open) else { return };
    ui.painter().hline(
        r.x_range(),
        head.bottom(),
        Stroke::new(1.0, pal.line.gamma_multiply(0.6)),
    );
    let mut left = Rect::from_min_max(pos2(r.left(), head.bottom() + 1.0), r.max);
    if detail {
        let w = sizes.detail.clamp(230.0, (r.width() * 0.5).clamp(230.0, 640.0));
        let d = Rect::from_min_max(pos2(left.right() - w, left.top()), left.max);
        part(ui, ("detail", salt), d, |ui| {
            padded(ui, "detail-scroll", |ui| crate::detail::show(ui, cx))
        });
        left.max.x = d.left() - 1.0;
        let line = Rect::from_min_max(pos2(left.right(), left.top()), pos2(d.left(), left.bottom()));
        let (dx, reset) = edge(ui, ("detail-edge", salt), line, true, pal.line);
        sizes.detail = if reset { Sizes::default().detail } else { w - dx };
    }
    let mut body = left.shrink2(vec2(10.0, 2.0));
    // the one in front has nothing to show: what it is for and how it gets its rows, in one quiet line
    let help = cx.s.bottom_help(&bottom_of(&tab));
    if !help.is_empty() {
        let line = Rect::from_min_max(body.min, pos2(body.right(), body.top() + 20.0));
        part(ui, ("under-help", salt), line, |ui| {
            ui.scope_builder(UiBuilder::new().max_rect(line), |ui| {
                ui.add(egui::Label::new(RichText::new(&help).color(pal.dim).small()).truncate());
            });
        });
        body.min.y = line.bottom() + 2.0;
    }
    part(ui, ("under", salt, format!("{tab:?}")), body, |ui| {
        if matches!(tab, Tab::List(_) | Tab::Terminal(_) | Tab::Channels | Tab::Buses) {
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
        .anchor(egui::Align2::LEFT_BOTTOM, [8.0, -34.0])
        .show(ctx, |ui| crate::app::panel_ui(ui, cx, &Tab::Jobs));
    if !open {
        cx.t.shell.jobs = false;
    }
}
