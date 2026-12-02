//! Several recordings open as tabs: a session each (the core's: its recording, views, lists, markers, compared
//! recording, jobs), with the dock's panels and what the frontend keeps for it. The tab in front is the app's own
//! `s` / `dock` / per-tab parts of `u`; the others are parked here and swapped in when chosen. Their jobs and
//! captures go on behind (tagged with the tab's key, so a result comes back to its own session). The keys, the
//! theme and the language are the app's: shared by every tab.
//!
//! A tab closes through the core's question about what is unsaved (`Command::Close`, then `Session::confirm`); the
//! window closes once every tab with something unsaved was asked.
//!
//! A tab can be drawn in a window of its own (`detach_tab`; egui's immediate viewport): it stays parked, and each
//! frame, after the main window, it is swapped in, drawn into its window from its own state (its dock, panels,
//! prompts, the question about what is unsaved) and swapped back. Its jobs and capture go on as every parked tab's.
//! Closing the window puts the tab back into the main one; its "Close" closes it there (asking first).

use crate::app::{App, Opening, Tab};
use eframe::egui::{self, RichText};
use egui_dock::DockState;
use wireskein_view::Session;
use wireskein_view::capture::CaptureCmd;
use wireskein_view::command::Command;
use wireskein_view::text::tr;

/// What the frontend keeps for a tab (the rest of `Ui` is the app's: the theme, the fonts, the recent files, the
/// palette, the prompts).
#[derive(Default)]
pub struct TabUi {
    pub search_text: String,
    pub note_text: String,
    pub rename: Option<(String, String)>,
    pub wave_rects: std::collections::HashMap<u32, egui::Rect>,
    pub waves: std::collections::HashMap<u32, crate::wave::WaveUi>,
    pub lists: std::collections::HashMap<u32, crate::list::ListUi>,
    pub hover_view: Option<u32>,
    pub png_view: Option<u32>,
    pub decode: crate::panels::DecodeForm,
    pub compare: crate::panels::CompareForm,
    pub capture: crate::capture::CaptureUi,
    pub tools: crate::tools::ToolsUi,
    pub terms: std::collections::HashMap<u32, crate::steer::TermUi>,
    pub menu_claim: Option<usize>,
    pub unsaved_path: Option<String>,
    pub after_confirm: Option<String>,
    pub disk_checked: Option<std::time::Instant>,
    pub disk_changed: bool,
    pub prompt: Option<crate::app::Prompt>,
    /// the command palette open over this tab (in its own window, there)
    pub palette: Option<(String, usize)>,
}

/// What a tab's own window asks of the main one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowAsk {
    /// put back into the main window
    Back,
    /// closed (in the main window, through the question about what is unsaved)
    Close,
}

/// A tab behind the one in front.
pub struct Parked {
    pub s: Session,
    pub dock: DockState<Tab>,
    pub opening: Opening,
    pub ui: TabUi,
}

/// A tab: its key (the tag of its jobs and captures), the name the user gave it, and, while it is behind, what it
/// holds.
pub struct TabSlot {
    pub key: u64,
    pub parked: Option<Box<Parked>>,
    /// shown in place of its recording's title (None: the recording's)
    pub name: Option<String>,
    /// drawn in a window of its own (never the one in front of the main window)
    pub window: bool,
}

/// A tab's name being typed (`App::renaming`): the tab's key and the text.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Renaming {
    pub key: u64,
    pub text: String,
    /// the field to take the keys on its first frame
    pub focus: bool,
}

/// The per-tab parts of the app's `Ui` and a parked tab's swapped.
fn swap_ui(u: &mut crate::app::Ui, t: &mut TabUi) {
    use std::mem::swap;
    swap(&mut u.search_text, &mut t.search_text);
    swap(&mut u.note_text, &mut t.note_text);
    swap(&mut u.rename, &mut t.rename);
    swap(&mut u.wave_rects, &mut t.wave_rects);
    swap(&mut u.waves, &mut t.waves);
    swap(&mut u.lists, &mut t.lists);
    swap(&mut u.hover_view, &mut t.hover_view);
    swap(&mut u.png_view, &mut t.png_view);
    swap(&mut u.decode, &mut t.decode);
    swap(&mut u.compare, &mut t.compare);
    swap(&mut u.capture, &mut t.capture);
    swap(&mut u.tools, &mut t.tools);
    swap(&mut u.terms, &mut t.terms);
    swap(&mut u.menu_claim, &mut t.menu_claim);
    swap(&mut u.unsaved_path, &mut t.unsaved_path);
    swap(&mut u.after_confirm, &mut t.after_confirm);
    swap(&mut u.disk_checked, &mut t.disk_checked);
    swap(&mut u.disk_changed, &mut t.disk_changed);
    swap(&mut u.prompt, &mut t.prompt);
    swap(&mut u.palette, &mut t.palette);
}

/// A tab's title: its recording's (with a dot while something is unsaved), else none.
pub fn title(s: &Session) -> String {
    match &s.doc {
        Some(d) => {
            let dot = if s.unsaved().is_some() { " •" } else { "" };
            format!("{}{dot}", d.title)
        }
        None => tr("tab.empty", s.lang).to_string(),
    }
}

/// A tab's title with the name the user gave it (its recording's dot kept).
pub fn named_title(s: &Session, name: Option<&str>) -> String {
    match name {
        Some(n) => {
            let dot = if s.unsaved().is_some() { " •" } else { "" };
            format!("{n}{dot}")
        }
        None => title(s),
    }
}

impl App {
    /// The index of the tab in front.
    pub fn active_tab(&self) -> usize {
        self.tabs.iter().position(|t| t.parked.is_none()).unwrap_or(0)
    }
    pub fn active_key(&self) -> u64 {
        self.tabs[self.active_tab()].key
    }
    /// The session of tab i (the one in front or a parked one).
    pub fn tab_session(&self, i: usize) -> Option<&Session> {
        match &self.tabs.get(i)?.parked {
            None => Some(&self.s),
            Some(p) => Some(&p.s),
        }
    }
    /// Every tab's session with its key (the one in front first).
    pub fn sessions_mut(&mut self) -> Vec<(u64, &mut Session)> {
        let key = self.active_key();
        let mut all = vec![(key, &mut self.s)];
        for t in &mut self.tabs {
            if let Some(p) = t.parked.as_mut() {
                all.push((t.key, &mut p.s));
            }
        }
        all
    }

    /// Tab i brought to the front (the one in front parked); the shared settings (language, keys) carried over.
    pub fn switch_tab(&mut self, i: usize) {
        let a = self.active_tab();
        if i == a || i >= self.tabs.len() {
            return;
        }
        if self.tabs[i].parked.is_none() {
            return;
        }
        // the lists in windows of their own go back into the dock they came from
        for l in std::mem::take(&mut self.os_lists) {
            self.dock.push_to_focused_leaf(Tab::List(l));
        }
        let shared = self.shared_settings();
        self.swap_front(i);
        // a tab in a window of its own brought to the front comes back into the main window
        self.tabs[i].window = false;
        self.carry_settings(shared);
        self.u.perf.drawn = 0;
    }

    /// What every tab shares: the language, the keys, the snapping, the definitions directories.
    fn shared_settings(&self) -> Shared {
        Shared {
            lang: self.s.lang,
            keymap: self.s.keymap.clone(),
            snap: self.s.snap,
            defs: self.s.definitions.iter().map(|d| d.dir.clone()).collect(),
        }
    }

    /// Tab i's state swapped with the one in front's (nothing else done: `switch_tab` and `with_tab` do the rest).
    fn swap_front(&mut self, i: usize) {
        let a = self.active_tab();
        if i == a {
            return;
        }
        let Some(mut p) = self.tabs[i].parked.take() else {
            return;
        };
        std::mem::swap(&mut self.s, &mut p.s);
        std::mem::swap(&mut self.dock, &mut p.dock);
        std::mem::swap(&mut self.opening, &mut p.opening);
        swap_ui(&mut self.u, &mut p.ui);
        self.tabs[a].parked = Some(p);
    }

    /// `f` done with tab i in front for the while (its own state: a picture of it, its own window), then the tab in
    /// front put back.
    pub fn with_tab<R>(&mut self, i: usize, f: impl FnOnce(&mut App) -> R) -> R {
        let a = self.active_tab();
        if i == a || i >= self.tabs.len() {
            return f(self);
        }
        let shared = self.shared_settings();
        self.swap_front(i);
        self.carry_settings(shared);
        let r = f(self);
        self.swap_front(a);
        r
    }

    /// The settings every tab shares carried into the session in front.
    fn carry_settings(&mut self, sh: Shared) {
        let Shared {
            lang,
            keymap,
            snap,
            defs,
        } = sh;
        if self.s.lang != lang {
            let _ = self.s.apply(Command::SetLang(lang));
        }
        if self.s.keymap != keymap {
            let _ = self.s.apply(Command::SetKeymap(keymap));
        }
        if self.s.snap != snap {
            let _ = self.s.apply(Command::SetSnap(snap));
        }
        // the definitions directories are the app's too (the analysis settings)
        if self
            .s
            .definitions
            .iter()
            .map(|d| d.dir.as_str())
            .ne(defs.iter().map(|d| d.as_str()))
        {
            let _ = self.s.apply(Command::SetDefinitions(defs));
        }
    }

    /// A session as the app makes its first: the shared settings, the capture's presets and form, the devices.
    pub(crate) fn fresh_session(&self) -> Session {
        let mut s = Session::new();
        let _ = s.apply(Command::SetLang(self.s.lang));
        let _ = s.apply(Command::SetKeymap(self.s.keymap.clone()));
        let _ = s.apply(Command::SetSnap(self.s.snap));
        if !self.s.definitions.is_empty() {
            let dirs = self.s.definitions.iter().map(|d| d.dir.clone()).collect();
            let _ = s.apply(Command::SetDefinitions(dirs));
        }
        s.ask_unsaved = true;
        s.capture.owner = self.s.capture.owner.clone();
        let _ = s.apply(Command::Capture(CaptureCmd::SetPresets(
            self.config.capture_presets.clone(),
        )));
        if let Some(f) = &self.config.capture_form {
            let _ = s.apply(Command::Capture(CaptureCmd::Set(f.clone())));
        }
        s.set_capture_registry(if self.demo_devices {
            // a test never lists or opens a real probe
            wireskein_capture::Registry::new().with(Box::new(wireskein_capture::demo::Demo))
        } else {
            wireskein_sources::builtin()
        });
        s
    }

    /// A new empty tab after the one in front, brought to the front; its panels laid out as the one before.
    pub fn new_tab(&mut self) {
        let mut s = self.fresh_session();
        let mut dock = self.dock.clone();
        crate::app::adopt(&mut dock, &mut s);
        let key = self.next_tab;
        self.next_tab += 1;
        let at = self.active_tab() + 1;
        self.tabs.insert(
            at,
            TabSlot {
                key,
                name: None,
                window: false,
                parked: Some(Box::new(Parked {
                    s,
                    dock,
                    opening: Opening::default(),
                    ui: TabUi::default(),
                })),
            },
        );
        self.switch_tab(at);
    }

    /// Tab i closed: its recording let go through the core's question when something is unsaved (the tab goes once
    /// it is answered save or discard; cancelled, it stays). The last tab stays, empty.
    pub fn close_tab(&mut self, i: usize) {
        if i >= self.tabs.len() {
            return;
        }
        self.switch_tab(i);
        let key = self.active_key();
        if self.s.doc.is_some() || self.s.run.is_some() {
            self.keep_channels();
            self.closing_tab = Some(key);
            let _ = self.s.apply(Command::Close);
        } else {
            self.closing_tab = Some(key);
        }
        self.closing_step();
    }

    /// A tab being closed: gone once its question is answered and its recording let go; kept when cancelled.
    pub(crate) fn closing_step(&mut self) {
        let Some(key) = self.closing_tab else { return };
        if self.active_key() != key {
            // another tab came to the front meanwhile: not closed
            self.closing_tab = None;
            return;
        }
        if self.s.confirm().is_some() {
            return;
        }
        self.closing_tab = None;
        if self.s.doc.is_some() {
            return;
        }
        let _ = self.s.apply(Command::CloseRun);
        let _ = self.s.apply(Command::CloseReference);
        if self.tabs.len() < 2 {
            return;
        }
        let a = self.active_tab();
        let next = if a + 1 < self.tabs.len() { a + 1 } else { a - 1 };
        self.switch_tab(next);
        if let Some(mut p) = self.tabs.remove(a).parked {
            // its jobs stopped (those on a thread are dropped when they come back: no tab has their key)
            let _ = p.s.apply(Command::CancelAllJobs);
        }
    }

    /// The window closing: every tab with something unsaved asked in turn (brought to the front); closed once all
    /// were answered, kept when one was cancelled.
    pub(crate) fn quit_step(&mut self, ctx: &egui::Context) {
        let Some(mut left) = self.quitting.take() else { return };
        if self.s.confirm().is_some() {
            self.quitting = Some(left);
            return;
        }
        let key = self.active_key();
        if self.quit_asked == Some(key) {
            self.quit_asked = None;
            if !self.s.take_quit() {
                // cancelled: the app stays
                return;
            }
            left.retain(|k| *k != key);
        }
        while let Some(&k) = left.first() {
            let Some(i) = self.tabs.iter().position(|t| t.key == k) else {
                left.remove(0);
                continue;
            };
            if self.tab_session(i).is_none_or(|s| s.unsaved().is_none()) {
                left.remove(0);
                continue;
            }
            self.switch_tab(i);
            let _ = self.s.apply(Command::Quit);
            self.quit_asked = Some(k);
            self.quitting = Some(left);
            return;
        }
        self.closing_app = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    /// The window closing (or the session told to quit): every tab asked about what it has unsaved first.
    pub(crate) fn begin_quit(&mut self) {
        self.quitting = Some(self.tabs.iter().map(|t| t.key).collect());
    }

    /// Whether any tab has something unsaved.
    pub fn any_unsaved(&self) -> bool {
        (0..self.tabs.len()).any(|i| self.tab_session(i).is_some_and(|s| s.unsaved().is_some()))
    }

    /// The channel layout of every tab's recording kept for the next time (on exit).
    pub(crate) fn keep_every_tab_channels(&mut self) {
        self.keep_channels();
        let mut layouts = vec![];
        for t in &self.tabs {
            if let Some(p) = &t.parked
                && let Some(d) = &p.s.doc
                && let wireskein_view::document::Source::Path(path) = &d.source
                && let Ok(v) = serde_json::to_value(&p.s.layout)
            {
                layouts.push((path.to_string_lossy().to_string(), v));
            }
        }
        for (p, v) in layouts {
            self.config.keep_channels(&p, v);
        }
    }

    /// Tab `from` moved to place `to` (the others closing up); the tab in front stays in front.
    pub fn move_tab(&mut self, from: usize, to: usize) {
        if from >= self.tabs.len() || to >= self.tabs.len() || from == to {
            return;
        }
        let t = self.tabs.remove(from);
        self.tabs.insert(to, t);
    }

    /// Tab i named (None or empty: its recording's title again); the name kept in the settings with the
    /// recording's path, so the tab is named so when it is opened again.
    pub fn rename_tab(&mut self, i: usize, name: Option<String>) {
        let Some(t) = self.tabs.get_mut(i) else { return };
        t.name = name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
        let name = t.name.clone();
        if let Some(p) = self
            .tab_session(i)
            .and_then(|s| s.doc.as_ref())
            .and_then(|d| match &d.source {
                wireskein_view::document::Source::Path(p) => Some(p.to_string_lossy().to_string()),
                _ => None,
            })
        {
            self.config.keep_tab_name(&p, name.as_deref());
            self.config_dirty = true;
        }
    }

    /// Tab i's title as the tab bar shows it.
    pub fn tab_title(&self, i: usize) -> String {
        match self.tab_session(i) {
            Some(s) => named_title(s, self.tabs[i].name.as_deref()),
            None => String::new(),
        }
    }

    /// The tab in front's name to be typed (`UiAction::RenameTab`, a double click on it).
    pub fn begin_rename(&mut self, i: usize) {
        let Some(t) = self.tabs.get(i) else { return };
        let text = t
            .name
            .clone()
            .or_else(|| {
                self.tab_session(i)
                    .and_then(|s| s.doc.as_ref().map(|d| d.title.clone()))
            })
            .unwrap_or_default();
        self.renaming = Some(Renaming {
            key: t.key,
            text,
            focus: true,
        });
    }

    /// The tab bar: a tab for each recording (its title or the name given, a dot while something is unsaved), ×
    /// to close, + for a new one; a tab dragged along the bar moves there, a double click renames it.
    pub(crate) fn tab_bar(&mut self, ui: &mut egui::Ui) {
        let lang = self.s.lang;
        let a = self.active_tab();
        let mut go: Option<usize> = None;
        let mut close: Option<usize> = None;
        let mut new = false;
        let mut rename: Option<usize> = None;
        let mut renamed: Option<(usize, Option<String>)> = None;
        let mut drop_from: Option<(usize, f32)> = None;
        let mut detach: Option<(usize, bool)> = None;
        let mut raise: Option<u64> = None;
        let mut rects: Vec<egui::Rect> = vec![];
        let dragging = self.tab_drag;
        egui::ScrollArea::horizontal().id_salt("tab-bar").show(ui, |ui| {
            ui.horizontal(|ui| {
                for i in 0..self.tabs.len() {
                    let Some(s) = self.tab_session(i) else { continue };
                    let busy = s.busy();
                    let shown = named_title(s, self.tabs[i].name.as_deref());
                    let hover = match &s.doc {
                        Some(d) => format!("{} · {}", d.title, tr("tab.drag_hint", lang)),
                        None => tr("tab.drag_hint", lang).to_string(),
                    };
                    let key = self.tabs[i].key;
                    if let Some(rn) = self.renaming.as_mut().filter(|r| r.key == key) {
                        let r = ui.add(
                            egui::TextEdit::singleline(&mut rn.text)
                                .desired_width(160.0)
                                .hint_text(tr("tab.name", lang)),
                        );
                        if std::mem::take(&mut rn.focus) {
                            r.request_focus();
                        }
                        rects.push(r.rect);
                        if r.lost_focus() {
                            let esc = ui.input(|k| k.key_pressed(egui::Key::Escape));
                            renamed = Some((i, (!esc).then(|| rn.text.clone())));
                        }
                        ui.separator();
                        continue;
                    }
                    let windowed = self.tabs[i].window;
                    let mut text = RichText::new(if windowed { format!("» {shown}") } else { shown });
                    let hover = if windowed {
                        format!("{hover} · {}", tr("tab.in_window", lang))
                    } else {
                        hover
                    };
                    if i == a {
                        text = text.strong();
                    }
                    let r = ui
                        .add(egui::Button::selectable(i == a, text).sense(egui::Sense::click_and_drag()))
                        .on_hover_text(hover);
                    rects.push(r.rect);
                    if r.clicked() {
                        if windowed {
                            raise = Some(key);
                        } else {
                            go = Some(i);
                        }
                    }
                    if r.double_clicked() {
                        rename = Some(i);
                    }
                    if r.middle_clicked() {
                        close = Some(i);
                    }
                    if r.drag_started() {
                        self.tab_drag = Some(i);
                    }
                    if r.drag_stopped()
                        && let Some(from) = self.tab_drag.take()
                        && let Some(p) = ui.ctx().pointer_interact_pos()
                    {
                        drop_from = Some((from, p.x));
                    }
                    r.context_menu(|ui| {
                        if ui.button(tr("tab.rename", lang)).clicked() {
                            rename = Some(i);
                            ui.close();
                        }
                        let k = if windowed { "tab.attach" } else { "tab.detach" };
                        if ui.button(tr(k, lang)).clicked() {
                            detach = Some((i, !windowed));
                            ui.close();
                        }
                        if ui.button(tr("tab.close", lang)).clicked() {
                            close = Some(i);
                            ui.close();
                        }
                    });
                    if busy {
                        ui.spinner();
                    }
                    if ui.small_button("×").on_hover_text(tr("tab.close", lang)).clicked() {
                        close = Some(i);
                    }
                    ui.separator();
                }
                if ui.small_button("+").on_hover_text(tr("tab.new", lang)).clicked() {
                    new = true;
                }
            });
            // where a tab dragged would go: a bar between two tabs
            if let (Some(_), Some(p)) = (dragging, ui.ctx().pointer_interact_pos())
                && !rects.is_empty()
            {
                let k = drop_index(&rects.iter().map(|r| r.center().x).collect::<Vec<_>>(), p.x);
                let x = if k < rects.len() {
                    rects[k].left() - 2.0
                } else {
                    rects[rects.len() - 1].right() + 2.0
                };
                let y = rects[0].y_range();
                ui.painter()
                    .vline(x, y, egui::Stroke::new(2.0, ui.visuals().selection.bg_fill));
            }
        });
        // a tab dropped: where it goes among all the tabs drawn
        let drop_at = drop_from.map(|(from, x)| {
            (
                from,
                drop_index(&rects.iter().map(|r| r.center().x).collect::<Vec<_>>(), x),
            )
        });
        if let Some((from, to)) = drop_at {
            // the place among the others once it is taken out
            let to = if to > from { to - 1 } else { to };
            self.move_tab(from, to.min(self.tabs.len().saturating_sub(1)));
        }
        if let Some((i, name)) = renamed {
            self.renaming = None;
            if let Some(n) = name {
                self.rename_tab(i, Some(n));
            }
        }
        if let Some(i) = rename {
            self.begin_rename(i);
        }
        if let Some(i) = go {
            self.switch_tab(i);
        }
        if let Some(k) = raise {
            ui.ctx()
                .send_viewport_cmd_to(window_id(k), egui::ViewportCommand::Focus);
        }
        match detach {
            Some((i, true)) => self.detach_tab(i),
            Some((i, false)) => self.attach_tab(i),
            None => {}
        }
        if let Some(i) = close {
            self.close_tab(i);
        }
        if new {
            self.new_tab();
        }
    }
}

/// What every tab shares (`shared_settings`).
struct Shared {
    lang: wireskein_view::Lang,
    keymap: wireskein_view::Keymap,
    snap: bool,
    defs: Vec<String>,
}

/// The window of the tab with this key.
pub fn window_id(key: u64) -> egui::ViewportId {
    egui::ViewportId::from_hash_of(("tab-window", key))
}

impl App {
    /// Tab i in a window of its own. When it is the one in front, another tab of the main window comes to the
    /// front (a new empty one when there is none).
    pub fn detach_tab(&mut self, i: usize) {
        if i >= self.tabs.len() || self.tabs[i].window {
            return;
        }
        if i == self.active_tab() {
            let key = self.tabs[i].key;
            match (0..self.tabs.len()).find(|&j| j != i && !self.tabs[j].window) {
                Some(j) => self.switch_tab(j),
                None => self.new_tab(),
            }
            if let Some(t) = self.tabs.iter_mut().find(|t| t.key == key) {
                t.window = true;
            }
            return;
        }
        self.tabs[i].window = true;
    }

    /// Tab i back into the main window (behind the one in front).
    pub fn attach_tab(&mut self, i: usize) {
        if let Some(t) = self.tabs.get_mut(i) {
            t.window = false;
        }
    }

    /// The next (or the one before) of the tabs in the main window brought to the front.
    pub(crate) fn step_tab(&mut self, forward: bool) {
        let n = self.tabs.len();
        let a = self.active_tab();
        for k in 1..n {
            let i = if forward { (a + k) % n } else { (a + n - k) % n };
            if !self.tabs[i].window {
                return self.switch_tab(i);
            }
        }
    }

    /// The tabs in windows of their own drawn, each from its own state; what their windows asked done after.
    pub(crate) fn tab_windows(&mut self, ctx: &egui::Context) {
        let keys: Vec<u64> = self.tabs.iter().filter(|t| t.window).map(|t| t.key).collect();
        for key in keys {
            let Some(i) = self.tabs.iter().position(|t| t.key == key) else {
                continue;
            };
            let back = self.with_tab(i, |app| app.tab_window(ctx, key));
            if back {
                self.tab_window_asks.push((key, WindowAsk::Back));
            }
        }
        for (key, ask) in std::mem::take(&mut self.tab_window_asks) {
            let Some(i) = self.tabs.iter().position(|t| t.key == key) else {
                continue;
            };
            match ask {
                WindowAsk::Back => self.attach_tab(i),
                WindowAsk::Close => self.close_tab(i),
            }
        }
    }

    /// The tab in front (swapped in for it) drawn in its own window: a bar (its title, back, close), its panels'
    /// dock, the status line, its prompts and question, the keys. True when the window was closed (put back).
    fn tab_window(&mut self, ctx: &egui::Context, key: u64) -> bool {
        let lang = self.s.lang;
        let i = self.active_tab();
        let title = format!("WireSkein — {}", self.tab_title(i));
        let builder = egui::ViewportBuilder::default()
            .with_title(title.clone())
            .with_inner_size([1200.0, 800.0]);
        ctx.show_viewport_immediate(window_id(key), builder, |ui, class| {
            let wctx = ui.ctx().clone();
            self.in_window = Some(key);
            let mut back = false;
            let mut close = false;
            egui::Panel::top(egui::Id::unique(("tab-window-bar", key))).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.strong(&title);
                    if self.s.busy() {
                        ui.spinner();
                    }
                    if ui.button(tr("tab.attach", lang)).clicked() {
                        back = true;
                    }
                    if ui.button(tr("tab.close", lang)).clicked() {
                        close = true;
                    }
                    ui.label(RichText::new(tr("tab.window_hint", lang)).small());
                });
            });
            egui::Panel::bottom(egui::Id::unique(("tab-window-status", key))).show(ui, |ui| self.status_bar(ui));
            let mut added: Vec<Tab> = vec![];
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
                let mut v = crate::app::Viewer {
                    cx: crate::app::Ctx {
                        s: &mut self.s,
                        u: &mut self.u,
                    },
                    added: &mut added,
                    salt: key,
                };
                egui_dock::DockArea::new(&mut self.dock)
                    .id(egui::Id::unique(("tab-window-dock", key)))
                    .style(egui_dock::Style::from_egui(ui.style().as_ref()))
                    .show_add_buttons(true)
                    .show_leaf_collapse_buttons(false)
                    .show_inside(ui, &mut v);
            });
            for t in added {
                self.show_tab(t);
            }
            // keys: its own window's (embedded in the main one, the main window's keys are its)
            if class != egui::ViewportClass::EmbeddedWindow {
                self.keys(ui);
            }
            crate::panels::windows(&wctx, &mut self.ctx());
            self.prompts(&wctx);
            self.unsaved(&wctx);
            self.actions(&wctx);
            for t in std::mem::take(&mut self.u.tabs_wanted) {
                self.show_tab(t);
            }
            self.in_window = None;
            if close {
                self.tab_window_asks.push((key, WindowAsk::Close));
            }
            back || ui.input(|i| i.viewport().close_requested())
        })
    }
}

/// Where a tab dropped at x goes: before the first tab whose middle is right of x (the end past them all).
pub fn drop_index(middles: &[f32], x: f32) -> usize {
    middles.iter().position(|&m| x < m).unwrap_or(middles.len())
}
