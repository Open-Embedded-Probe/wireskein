//! Several recordings open as tabs: a session each (the core's: its recording, views, lists, markers, compared
//! recording, jobs), with the dock's panels and what the frontend keeps for it. The tab in front is the app's own
//! `s` / `dock` / per-tab parts of `u`; the others are parked here and swapped in when chosen. Their jobs and
//! captures go on behind (tagged with the tab's key, so a result comes back to its own session). The keys, the
//! theme and the language are the app's: shared by every tab.
//!
//! A tab closes through the core's question about what is unsaved (`Command::Close`, then `Session::confirm`); the
//! window closes once every tab with something unsaved was asked.
//!
//! Tabs can be drawn in windows of their own (`detach_tab`; egui's immediate viewports), several to a window with a
//! tab bar of its own: such a tab stays parked, and each frame, after the main window, the one shown in each window
//! is drawn into its window from its own parts (`tab_parts`: its session and `TabUi`, with the app's `Ui`, a panel's
//! `Ctx` for any tab): its status line, dock, panels, keys, lists in windows of the OS's, prompt and question about
//! what is unsaved; it is swapped in for the while only to do what was chosen there (a file opened or saved, the
//! question answered, the frontend's actions). What every tab shares is carried into it and, changed there, back
//! into the one in front. Their notices are taken each frame, said with their names. Everything the frontend
//! keeps for one tab is in its `TabUi` (the app's `t` for the one in front). Their jobs and capture go on as every
//! parked tab's. While a tab is dragged, every bar it would go into marks where. A tab dragged from any tab bar and
//! dropped on another window goes into it (into the main one from a window's), dropped outside every window it
//! gets a window of its own there. Closing a window puts its tabs back into the main one; its "Close" closes the tab
//! shown there (asking first). Where the last window of tabs was and how large is kept in the settings.

use crate::app::{App, Opening, Tab};
use eframe::egui::{self, RichText};
use egui_dock::DockState;
use wireskein_view::Session;
use wireskein_view::capture::CaptureCmd;
use wireskein_view::command::Command;
use wireskein_view::text::tr;

/// What the frontend keeps for a tab: its fields being typed, its views' and lists' state, its prompts and palette,
/// its lists in windows of the OS's (`Ui` keeps what every tab shares: the theme, the fonts, the recent files, the
/// status line, the keys being bound).
#[derive(Default)]
pub struct TabUi {
    /// text to put on the clipboard at the next frame
    pub copy: Option<String>,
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
    /// where on the waveform the menu was opened (`Session::place_at`): its entries that mean "here" are made
    /// with it (`Session::wave_menu`), wherever the pointer is when one is chosen
    pub menu_at: Option<wireskein_view::wavemenu::At>,
    pub unsaved_path: Option<String>,
    /// its question answered "save", and the recording being written (`App::writes`): only "cancel" is taken
    pub saving: bool,
    pub after_confirm: Option<String>,
    /// commands that read a long file into it, done once it is read (`App::take_fetched`)
    pub to_read: Vec<(wireskein_view::command::Command, std::path::PathBuf, usize)>,
    pub disk_checked: Option<std::time::Instant>,
    pub disk_changed: bool,
    pub prompt: Option<crate::app::Prompt>,
    /// why what was last asked to open in it did not (a line for each file), on its start screen until another is
    pub not_opened: Option<String>,
    /// the command palette open over this tab (in its own window, there)
    pub palette: Option<(String, usize)>,
    /// the search field to take the keys
    pub focus_search: bool,
    /// results lists to go into windows of the OS's (`App::detached`), and those in them
    pub detach: Vec<u32>,
    pub os_lists: Vec<u32>,
    /// panels to bring forward (added when not in the dock)
    pub tabs_wanted: Vec<crate::app::Tab>,
    /// the recording last seen open (`summary::opened_key`): the summary comes forward when another is opened
    pub summary_seen: Option<(u64, String)>,
    /// what its screen shows (`shell`)
    pub shell: crate::shell::Shell,
}

/// What a tab's own window asks of the main one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowAsk {
    /// put back into the main window
    Back,
    /// closed (in the main window, through the question about what is unsaved)
    Close,
    /// shown in its window (its tab clicked in the window's bar)
    Front,
    /// the capture it was asked for taken in a new tab
    Capture,
}

/// A window of tabs of its own: its key, the tab it shows (its key), and where it opened (kept the same while it is
/// open: egui moves a window whose builder changes).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TabWindow {
    pub id: u64,
    pub front: u64,
    pub open_at: Option<crate::config::WindowPlace>,
}

/// A tab dropped after a drag along a tab bar: which (its key), from which window's bar (None: the main window's),
/// where on the screen (None: not known: its window's place on the screen is not) and where in its own window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TabDrop {
    pub key: u64,
    pub from: Option<u64>,
    pub screen: Option<egui::Pos2>,
    pub local: egui::Pos2,
}

/// A tab bar as drawn this frame: its window (None: the main one), that window's inner rect on the screen (None:
/// not known), its tabs (their keys and rects in their window's points).
#[derive(Clone, Debug, PartialEq)]
pub struct BarSeen {
    pub window: Option<u64>,
    pub screen: Option<egui::Rect>,
    pub tabs: Vec<(u64, egui::Rect)>,
}

/// Where a tab dropped goes: into the bar of window `window` (None: the main one), before the tab `before` (None:
/// after its last), or (`new_at`) into a window of its own at that point of the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DropTo {
    Bar { window: Option<u64>, before: Option<u64> },
    NewWindow(egui::Pos2),
    Nowhere,
}

/// Where a tab dropped goes among the bars drawn: the bar of the window under the point on the screen (the
/// window it came from first, then the other windows of tabs, then the main one), at the place its x gives among
/// that bar's tabs; outside every window known, a window of its own there; its place on the screen not known, its
/// own bar.
pub fn drop_target(d: &TabDrop, bars: &[BarSeen]) -> DropTo {
    let at = |b: &BarSeen, x: f32| -> DropTo {
        let mids: Vec<f32> = b.tabs.iter().map(|(_, r)| r.center().x).collect();
        let k = drop_index(&mids, x);
        DropTo::Bar {
            window: b.window,
            before: b.tabs.get(k).map(|(key, _)| *key),
        }
    };
    let Some(p) = d.screen else {
        return match bars.iter().find(|b| b.window == d.from) {
            Some(b) => at(b, d.local.x),
            None => DropTo::Nowhere,
        };
    };
    let under = |b: &&BarSeen| b.screen.is_some_and(|r| r.contains(p));
    let hit = bars
        .iter()
        .filter(under)
        .find(|b| b.window == d.from)
        .or_else(|| bars.iter().filter(under).find(|b| b.window.is_some()))
        .or_else(|| bars.iter().find(under));
    match hit {
        Some(b) if b.window == d.from => at(b, d.local.x),
        Some(b) => at(b, p.x - b.screen.map(|r| r.min.x).unwrap_or(0.0)),
        None if bars.iter().any(|b| b.window == d.from && b.screen.is_some()) => DropTo::NewWindow(p),
        None => DropTo::Nowhere,
    }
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
    /// the window of its own it is drawn in (`TabWindow::id`; never the one in front of the main window); None: the
    /// main window
    pub window: Option<u64>,
}

/// A tab's name being typed (`App::renaming`): the tab's key and the text.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Renaming {
    pub key: u64,
    pub text: String,
    /// the field to take the keys on its first frame
    pub focus: bool,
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
        for l in std::mem::take(&mut self.t.os_lists) {
            if !self.u.fixed {
                self.dock.push_to_focused_leaf(Tab::List(l));
            }
        }
        let shared = self.shared_settings();
        self.swap_front(i);
        // a tab in a window of its own brought to the front comes back into the main window
        self.tabs[i].window = None;
        self.carry_settings(shared);
        self.u.perf.drawn = 0;
    }

    /// What every tab shares: the language, the keys, the snapping, the definitions directories.
    pub(crate) fn shared_settings(&self) -> Shared {
        Shared::of(&self.s)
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
        std::mem::swap(&mut self.t, &mut p.ui);
        self.tabs[a].parked = Some(p);
        self.swaps += 1;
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
        self.carry_settings(shared.but_rules_of(&self.s));
        let r = f(self);
        self.swap_front(a);
        r
    }

    /// The settings every tab shares carried into the session in front.
    fn carry_settings(&mut self, sh: Shared) {
        sh.carry_into(&mut self.s);
    }

    /// What every tab shares made the same between tab i (in a window of its own, behind) and the one in front:
    /// changed in tab i since they were last made the same (in its window, through the automation API), carried
    /// into the one in front; else the one in front's carried into tab i.
    pub(crate) fn sync_shared(&mut self, i: usize) {
        let Some(key) = self.tabs.get(i).map(|t| t.key) else {
            return;
        };
        let front = self.shared_settings();
        let last = self.shared_synced.get(&key).cloned();
        let Some((cx, _)) = self.tab_parts(i) else { return };
        let mine = Shared::of(cx.s);
        let now = if mine != front && last.is_some_and(|l| l != mine) {
            mine.clone().carry_into(&mut self.s);
            mine
        } else {
            if mine != front {
                front.clone().carry_into(cx.s);
            }
            front
        };
        self.shared_synced.insert(key, now);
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
        if !self.s.drafts.is_empty() {
            let _ = s.apply(Command::SetDrafts(self.s.drafts.clone()));
        }
        s.ask_unsaved = true;
        s.capture_in_tab = true;
        s.capture.owner = self.s.capture.owner.clone();
        s.capture.room = self.s.capture.room.clone();
        let _ = s.apply(Command::Capture(CaptureCmd::SetPresets(
            self.config.capture_presets.clone(),
        )));
        let _ = s.apply(Command::Capture(CaptureCmd::SetKnown(
            self.config.capture_known.clone(),
        )));
        if let Some(f) = &self.config.capture_form {
            let _ = s.apply(Command::Capture(CaptureCmd::Set(f.clone().of_last_run())));
        }
        s.auto.programs = true;
        let _ = s.apply(Command::Auto(wireskein_view::automation::AutoCmd::SetRules(
            self.config.auto_rules.clone(),
        )));
        let _ = s.apply(Command::Auto(wireskein_view::automation::AutoCmd::SystemNotices(
            self.s.auto.system_notices,
        )));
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
        // (the ribbon's band open or folded as in the one before)
        s.screen.folded = self.s.screen.folded;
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
                window: None,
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
        // (a capture that waits for its trigger holds nothing yet: asked about too)
        if self.s.doc.is_some() || self.s.run.is_some() || self.s.at_stake() {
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
        if self.s.doc.is_some() || self.s.at_stake() {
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
            // its jobs stopped (those on a thread are dropped when they come back)
            let _ = p.s.apply(Command::CancelAllJobs);
            if let Some(c) = self.capture_threads.as_mut() {
                c.forget(key);
            }
        }
    }

    /// The window closing: every tab with something unsaved asked in turn (brought to the front); closed once all
    /// were answered, kept when one was cancelled.
    pub(crate) fn quit_step(&mut self, ctx: &egui::Context) {
        let Some(mut left) = self.quitting.take() else { return };
        // (what is being saved first: it is unsaved no more, and the window does not go before it is written)
        let saved_first = |w: &crate::app::Write| matches!(w.what, crate::app::SaveAsk::Prompt);
        if self.s.confirm().is_some() || self.writes.iter().any(saved_first) {
            self.quitting = Some(left);
            return;
        }
        let key = self.active_key();
        if self.quit_asked == Some(key) {
            self.quit_asked = None;
            if !self.s.take_quit() {
                // cancelled: the app stays, and what was let go in the tabs before is asked about again
                for i in 0..self.tabs.len() {
                    if let Some((cx, _)) = self.tab_parts(i) {
                        cx.s.stay_open();
                    }
                }
                return;
            }
            left.retain(|k| *k != key);
        }
        while let Some(&k) = left.first() {
            let Some(i) = self.tabs.iter().position(|t| t.key == k) else {
                left.remove(0);
                continue;
            };
            if self.tab_session(i).is_none_or(|s| !s.at_stake()) {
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

    /// Whether any tab has something that closing would lose.
    pub fn any_unsaved(&self) -> bool {
        (0..self.tabs.len()).any(|i| self.tab_session(i).is_some_and(|s| s.at_stake()))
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
        let mut dropped: Option<(usize, egui::Pos2)> = None;
        let mut detach: Option<(usize, bool)> = None;
        let mut raise: Option<u64> = None;
        let mut rects: Vec<egui::Rect> = vec![];
        let mut keys: Vec<u64> = vec![];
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
                        keys.push(key);
                        if r.lost_focus() {
                            let esc = ui.input(|k| k.key_pressed(egui::Key::Escape));
                            renamed = Some((i, (!esc).then(|| rn.text.clone())));
                        }
                        ui.separator();
                        continue;
                    }
                    let windowed = self.tabs[i].window.is_some();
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
                    keys.push(key);
                    if r.clicked() {
                        if windowed {
                            raise = self.tabs[i].window;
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
                        dropped = Some((from, p));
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
        });
        // the bar as drawn, where a tab dragged would go, and a tab dropped: where it goes once every window's bar is
        // drawn (`tab_windows`)
        let screen = ui.ctx().input(|i| i.viewport().inner_rect);
        let tabs: Vec<(u64, egui::Rect)> = keys.into_iter().zip(rects.iter().copied()).collect();
        self.drop_mark(ui, None, screen, &tabs);
        self.bars.push(BarSeen {
            window: None,
            screen,
            tabs,
        });
        if let Some((from, p)) = dropped
            && let Some(t) = self.tabs.get(from)
        {
            self.tab_drops.push(TabDrop {
                key: t.key,
                from: None,
                screen: screen.map(|r| r.min + p.to_vec2()),
                local: p,
            });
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
        if let Some(w) = raise {
            ui.ctx()
                .send_viewport_cmd_to(window_id(w), egui::ViewportCommand::Focus);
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
#[derive(Clone, PartialEq)]
pub(crate) struct Shared {
    lang: wireskein_view::Lang,
    keymap: wireskein_view::Keymap,
    snap: bool,
    defs: Vec<String>,
    /// the definitions written in the app
    drafts: Vec<wireskein_view::hints::DefinitionFile>,
    /// the rules' notices by the system's notifications too
    system_notices: bool,
    /// the rules, and the capture forms kept by name: the app's too
    rules: Vec<wireskein_view::automation::Rule>,
    presets: Vec<wireskein_view::capture::Preset>,
}

impl Shared {
    /// A session's.
    pub(crate) fn of(s: &Session) -> Shared {
        Shared {
            lang: s.lang,
            keymap: s.keymap.clone(),
            snap: s.snap,
            defs: s.definitions.iter().map(|d| d.dir.clone()).collect(),
            drafts: s.drafts.clone(),
            system_notices: s.auto.system_notices,
            rules: s.auto.rules.clone(),
            presets: s.capture.presets.clone(),
        }
    }

    /// The same, but for the rules and the capture forms, which stay `s`'s own: a tab behind that comes to the front for
    /// a moment only, or gives what a rule of its own made, keeps its rules, their counts and which of them are over.
    pub(crate) fn but_rules_of(self, s: &Session) -> Shared {
        Shared {
            rules: s.auto.rules.clone(),
            presets: s.capture.presets.clone(),
            ..self
        }
    }

    /// Carried into a session (the one in front, or a tab's behind drawn or taken from without bringing it to the
    /// front), by its commands, each only when it differs.
    pub(crate) fn carry_into(self, s: &mut Session) {
        let Shared {
            lang,
            keymap,
            snap,
            defs,
            drafts,
            system_notices,
            rules,
            presets,
        } = self;
        if s.auto.rules != rules {
            let _ = s.apply(Command::Auto(wireskein_view::automation::AutoCmd::SetRules(rules)));
        }
        if s.capture.presets != presets {
            let _ = s.apply(Command::Capture(CaptureCmd::SetPresets(presets)));
        }
        if s.auto.system_notices != system_notices {
            let _ = s.apply(Command::Auto(wireskein_view::automation::AutoCmd::SystemNotices(
                system_notices,
            )));
        }
        if s.lang != lang {
            let _ = s.apply(Command::SetLang(lang));
        }
        if s.keymap != keymap {
            let _ = s.apply(Command::SetKeymap(keymap));
        }
        if s.snap != snap {
            let _ = s.apply(Command::SetSnap(snap));
        }
        // the definitions directories are the app's too (the analysis settings)
        if s.definitions
            .iter()
            .map(|d| d.dir.as_str())
            .ne(defs.iter().map(|d| d.as_str()))
        {
            let _ = s.apply(Command::SetDefinitions(defs));
        }
        // and the definitions written in the app
        if s.drafts != drafts {
            let _ = s.apply(Command::SetDrafts(drafts));
        }
    }
}

/// The viewport of the window of tabs with this key.
pub fn window_id(window: u64) -> egui::ViewportId {
    egui::ViewportId::from_hash_of(("tab-window", window))
}

/// How far a window of tabs opens from the one before when several open at once (points).
const CASCADE: f32 = 32.0;

impl App {
    /// Tab i in a window of its own. When it is the one in front, another tab of the main window comes to the
    /// front (a new empty one when there is none).
    pub fn detach_tab(&mut self, i: usize) {
        if self.tabs.get(i).is_some_and(|t| t.window.is_none()) {
            self.move_to_window(i, None, None);
        }
    }

    /// Tab i into window `window` (None: a window of its own, opened at `at` on the screen, else where the last one
    /// was), shown there. When it is the one in front of the main window, another tab of the main window comes to the
    /// front (a new empty one when there is none). The window's key.
    pub fn move_to_window(&mut self, i: usize, window: Option<u64>, at: Option<egui::Pos2>) -> Option<u64> {
        let key = self.tabs.get(i)?.key;
        if let Some(w) = window
            && !self.windows.iter().any(|x| x.id == w)
        {
            return None;
        }
        if i == self.active_tab() {
            match (0..self.tabs.len()).find(|&j| j != i && self.tabs[j].window.is_none()) {
                Some(j) => self.switch_tab(j),
                None => self.new_tab(),
            }
        }
        let id = match window {
            Some(w) => w,
            None => {
                let id = self.next_window;
                self.next_window += 1;
                // where the last one was (each open one moved a little on), or where it was dropped
                let open = self.windows.len() as f32;
                let mut place = self.config.tab_window.and_then(|p| p.sane());
                if let Some(p) = place.as_mut() {
                    p.pos = p.pos.map(|[x, y]| [x + CASCADE * open, y + CASCADE * open]);
                }
                if let Some(at) = at {
                    let size = place.map(|p| p.size).unwrap_or([1200.0, 800.0]);
                    place = Some(crate::config::WindowPlace {
                        pos: Some([at.x - 60.0, at.y - 12.0]),
                        size,
                    });
                }
                self.windows.push(crate::tabs::TabWindow {
                    id,
                    front: key,
                    open_at: place,
                });
                id
            }
        };
        if let Some(t) = self.tabs.iter_mut().find(|t| t.key == key) {
            t.window = Some(id);
        }
        if let Some(w) = self.windows.iter_mut().find(|x| x.id == id) {
            w.front = key;
        }
        Some(id)
    }

    /// Tab i back into the main window (behind the one in front).
    pub fn attach_tab(&mut self, i: usize) {
        if let Some(t) = self.tabs.get_mut(i) {
            t.window = None;
        }
        self.tidy_windows();
    }

    /// The windows of tabs as their tabs are: one whose tab shown left shows another of its own, one left with none
    /// goes.
    pub(crate) fn tidy_windows(&mut self) {
        let tabs: Vec<(u64, Option<u64>)> = self.tabs.iter().map(|t| (t.key, t.window)).collect();
        self.windows.retain_mut(|w| {
            if tabs.iter().any(|&(k, win)| k == w.front && win == Some(w.id)) {
                return true;
            }
            match tabs.iter().find(|&&(_, win)| win == Some(w.id)) {
                Some(&(k, _)) => {
                    w.front = k;
                    true
                }
                None => false,
            }
        });
    }

    /// The next (or the one before) of the tabs in the main window brought to the front.
    pub(crate) fn step_tab(&mut self, forward: bool) {
        let n = self.tabs.len();
        let a = self.active_tab();
        for k in 1..n {
            let i = if forward { (a + k) % n } else { (a + n - k) % n };
            if self.tabs[i].window.is_none() {
                return self.switch_tab(i);
            }
        }
    }

    /// The windows of tabs drawn, each with the tab it shows from that tab's own state; what their windows asked
    /// done after, and the tabs dropped on the bars put where they go.
    pub(crate) fn tab_windows(&mut self, ctx: &egui::Context) {
        self.tidy_windows();
        // what was last made the same is kept only while the tab is shown in its window (one shown again starts
        // from the one in front's)
        let shown: Vec<u64> = self.windows.iter().map(|w| w.front).collect();
        self.shared_synced.retain(|k, _| shown.contains(k));
        for w in self.windows.clone() {
            let Some(i) = self.tabs.iter().position(|t| t.key == w.front) else {
                continue;
            };
            let closed = self.tab_window(ctx, &w, i);
            if closed {
                // the window closed: its tabs back into the main window
                for t in self.tabs.iter().filter(|t| t.window == Some(w.id)) {
                    self.tab_window_asks.push((t.key, WindowAsk::Back));
                }
            }
        }
        for (key, ask) in std::mem::take(&mut self.tab_window_asks) {
            let Some(i) = self.tabs.iter().position(|t| t.key == key) else {
                continue;
            };
            match ask {
                WindowAsk::Back => self.attach_tab(i),
                WindowAsk::Close => self.close_tab(i),
                WindowAsk::Capture => self.capture_in_new_tab(i),
                WindowAsk::Front => {
                    if let Some(win) = self.tabs[i].window
                        && let Some(w) = self.windows.iter_mut().find(|w| w.id == win)
                    {
                        w.front = key;
                    }
                }
            }
        }
        self.drop_tabs();
        self.tidy_windows();
    }

    /// The tabs dropped this frame put where they go (`drop_target`), the bars seen let go.
    fn drop_tabs(&mut self) {
        let bars = std::mem::take(&mut self.bars);
        self.bars_last = bars.clone();
        for d in std::mem::take(&mut self.tab_drops) {
            match drop_target(&d, &bars) {
                DropTo::Bar { window, before } => self.place_tab(d.key, window, before),
                DropTo::NewWindow(p) => {
                    if let Some(i) = self.tabs.iter().position(|t| t.key == d.key) {
                        // (a window's only tab dropped outside it: the same window would just move; a new one)
                        self.tabs[i].window = None;
                        self.tidy_windows();
                        if let Some(i) = self.tabs.iter().position(|t| t.key == d.key) {
                            self.move_to_window(i, None, Some(p));
                        }
                    }
                }
                DropTo::Nowhere => {}
            }
        }
    }

    /// Tab `key` into window `window`'s bar (None: the main one's), before tab `before` among the tabs (None: after
    /// the last of that bar's); shown in its window.
    pub fn place_tab(&mut self, key: u64, window: Option<u64>, before: Option<u64>) {
        let Some(i) = self.tabs.iter().position(|t| t.key == key) else {
            return;
        };
        let was = self.tabs[i].window;
        match window {
            None if was.is_some() => self.attach_tab(i),
            Some(w) if was != Some(w) => {
                self.move_to_window(i, Some(w), None);
            }
            Some(w) => {
                if let Some(x) = self.windows.iter_mut().find(|x| x.id == w) {
                    x.front = key;
                }
            }
            None => {}
        }
        // its place among all the tabs: before `before`, or after the last of that bar's
        let Some(from) = self.tabs.iter().position(|t| t.key == key) else {
            return;
        };
        let to = match before.and_then(|b| self.tabs.iter().position(|t| t.key == b)) {
            Some(b) => b,
            None => match window {
                None => self.tabs.len(),
                Some(w) => self
                    .tabs
                    .iter()
                    .rposition(|t| t.window == Some(w) && t.key != key)
                    .map(|p| p + 1)
                    .unwrap_or(from),
            },
        };
        // the place among the others once it is taken out
        let to = if to > from { to - 1 } else { to };
        self.move_tab(from, to.min(self.tabs.len().saturating_sub(1)));
    }

    /// Tab i's own parts for its panels, without bringing it to the front: its session and what the frontend keeps
    /// for it (with what it keeps for every tab) as a panel's `Ctx`, and its dock.
    pub fn tab_parts(&mut self, i: usize) -> Option<(crate::app::Ctx<'_>, &mut DockState<Tab>)> {
        let slot = self.tabs.get_mut(i)?;
        Some(match slot.parked.as_mut() {
            None => (
                crate::app::Ctx {
                    s: &mut self.s,
                    u: &mut self.u,
                    t: &mut self.t,
                },
                &mut self.dock,
            ),
            Some(p) => (
                crate::app::Ctx {
                    s: &mut p.s,
                    u: &mut self.u,
                    t: &mut p.ui,
                },
                &mut p.dock,
            ),
        })
    }

    /// The tab window `w` shows (tab i, behind the main window's), drawn in that window: a bar (the window's tabs,
    /// back, close), and from its own parts (`tab_parts`, the tab left behind) its status line, its panels' dock
    /// and windows, its keys, its lists in windows of the OS's, its prompt and its question; brought to the front
    /// for the while only to do what was chosen there (a file opened or saved, the question answered, the
    /// frontend's actions). True when the window was closed.
    fn tab_window(&mut self, ctx: &egui::Context, w: &TabWindow, i: usize) -> bool {
        let lang = self.s.lang;
        let key = w.front;
        let title = format!("WireSkein — {}", self.tab_title(i));
        let mut builder = egui::ViewportBuilder::default()
            .with_title(title)
            .with_inner_size(w.open_at.map(|p| p.size).unwrap_or([1200.0, 800.0]));
        if let Some(p) = w.open_at.and_then(|p| p.pos) {
            builder = builder.with_position(p);
        }
        // the window's tabs as its bar shows them: key, title, busy
        let mine: Vec<(u64, String, bool)> = (0..self.tabs.len())
            .filter(|&j| j == i || self.tabs[j].window == Some(w.id))
            .map(|j| {
                let busy = self.tab_session(j).is_some_and(|s| s.busy());
                (self.tabs[j].key, self.tab_title(j), busy)
            })
            .collect();
        ctx.show_viewport_immediate(window_id(w.id), builder, |ui, class| {
            let wctx = ui.ctx().clone();
            let mut back = false;
            let mut close: Option<u64> = None;
            let mut front: Option<u64> = None;
            let mut dropped: Option<(u64, egui::Pos2)> = None;
            let mut rects: Vec<(u64, egui::Rect)> = vec![];
            let inner = ui.input(|i| i.viewport().inner_rect);
            egui::Panel::top(egui::Id::unique(("tab-window-bar", w.id))).show(ui, |ui| {
                ui.horizontal(|ui| {
                    for (k, t, busy) in &mine {
                        let r = ui
                            .add(
                                egui::Button::selectable(*k == key, RichText::new(t).strong())
                                    .sense(egui::Sense::click_and_drag()),
                            )
                            .on_hover_text(tr("tab.window_drag_hint", lang));
                        rects.push((*k, r.rect));
                        if r.clicked() && *k != key {
                            front = Some(*k);
                        }
                        if r.middle_clicked() {
                            close = Some(*k);
                        }
                        if r.drag_started() {
                            self.window_drag = Some(*k);
                        }
                        if r.drag_stopped()
                            && self.window_drag.take() == Some(*k)
                            && let Some(p) = ui.ctx().pointer_interact_pos()
                        {
                            dropped = Some((*k, p));
                        }
                        if *busy {
                            ui.spinner();
                        }
                        if ui.small_button("×").on_hover_text(tr("tab.close", lang)).clicked() {
                            close = Some(*k);
                        }
                        ui.separator();
                    }
                    if ui.button(tr("tab.attach", lang)).clicked() {
                        back = true;
                    }
                    if ui.button(tr("tab.close", lang)).clicked() {
                        close = Some(key);
                    }
                    if let Some((mut cx, dock)) = self.tab_parts(i) {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            crate::topbar::capture_bar(ui, &mut cx, dock)
                        });
                    }
                });
                self.drop_mark(ui, Some(w.id), inner, &rects);
            });
            // the window's place kept for the next one (its outer corner and inner size)
            let outer = ui.input(|i| i.viewport().outer_rect);
            if let Some(inner) = inner {
                let place = crate::config::WindowPlace {
                    pos: outer.map(|r| [r.min.x, r.min.y]),
                    size: [inner.width(), inner.height()],
                };
                if self.config.tab_window != Some(place) && place.sane().is_some() {
                    self.config.tab_window = Some(place);
                    self.config_dirty = true;
                }
            }
            self.bars.push(BarSeen {
                window: Some(w.id),
                screen: inner,
                tabs: rects,
            });
            if let Some((k, p)) = dropped {
                self.tab_drops.push(TabDrop {
                    key: k,
                    from: Some(w.id),
                    screen: inner.map(|r| r.min + p.to_vec2()),
                    local: p,
                });
            }
            // what every tab shares made the same as the one in front's, before and after its window is drawn
            // (changed here: a key bound, the language, the system's notices: carried to the one in front)
            self.sync_shared(i);
            egui::Panel::bottom(egui::Id::unique(("tab-window-status", w.id))).show(ui, |ui| {
                if let Some((mut cx, _)) = self.tab_parts(i) {
                    crate::app::status_bar(ui, &mut cx);
                }
            });
            // its screen from its own parts
            egui::CentralPanel::default().frame(egui::Frame::NONE).show(ui, |ui| {
                let Some((mut cx, dock)) = self.tab_parts(i) else {
                    return;
                };
                crate::shell::screen(ui, &mut cx, dock, key);
            });
            // its panels' windows, the panels added, its keys, its lists in windows of the OS's, its prompt and its
            // question: from its own parts too
            let mut bound = false;
            let mut go = None;
            let mut answer = None;
            if let Some((mut cx, dock)) = self.tab_parts(i) {
                crate::panels::windows(&wctx, &mut cx);
                // keys: its own window's (embedded in the main one, the main window's keys are its)
                if class != egui::ViewportClass::EmbeddedWindow {
                    bound = crate::app::keys(ui, &mut cx);
                }
                crate::app::detached(&wctx, &mut cx, dock, key);
                go = crate::app::prompt_drawn(&wctx, &mut cx);
                answer = crate::app::unsaved_drawn(&wctx, &mut cx);
            }
            if bound {
                self.config_dirty = true;
            }
            // what was chosen there done from its parts too: a file opened (in a tab of its own after the frame) or
            // saved, the question answered (what waited goes on in it), the frontend's actions, a picture of its view
            // (`view_image_at`): none brings it to the front
            if let Some(p) = go {
                self.prompt_go_at(i, p);
            }
            if let Some(a) = answer {
                self.answer_unsaved_at(i, a);
            }
            for a in std::mem::take(&mut self.u.actions) {
                self.action_at(i, Some(key), a, &wctx);
            }
            if let Some((mut cx, dock)) = self.tab_parts(i) {
                crate::summary::bring_forward(&mut cx, dock);
                for t in std::mem::take(&mut cx.t.tabs_wanted) {
                    crate::app::show_in(&mut cx, dock, t);
                }
            }
            self.sync_shared(i);
            if let Some(k) = close {
                self.tab_window_asks.push((k, WindowAsk::Close));
            }
            if let Some(k) = front {
                self.tab_window_asks.push((k, WindowAsk::Front));
            }
            if back {
                self.tab_window_asks.push((key, WindowAsk::Back));
            }
            ui.input(|i| i.viewport().close_requested())
        })
    }

    /// Where a tab being dragged would go, marked on this bar (window `window`'s, None: the main one's; its inner
    /// rect on the screen and its tabs' rects) when it would go into it: as `drop_target` will put it, from where
    /// the pointer was on the screen last (the window the drag started from holds the pointer, so the other windows'
    /// bars learn of it from there, a frame later).
    pub(crate) fn drop_mark(
        &mut self,
        ui: &egui::Ui,
        window: Option<u64>,
        screen: Option<egui::Rect>,
        tabs: &[(u64, egui::Rect)],
    ) {
        let Some(key) = self.dragged_key() else {
            self.drag_seen = None;
            return;
        };
        let from = self.tabs.iter().find(|t| t.key == key).and_then(|t| t.window);
        // the window the drag started from: where the pointer is now, on the screen and in it
        if from == window
            && let Some(p) = ui.ctx().pointer_interact_pos()
        {
            self.drag_seen = Some(TabDrop {
                key,
                from,
                screen: screen.map(|r| r.min + p.to_vec2()),
                local: p,
            });
        }
        let Some(d) = self.drag_seen.filter(|d| d.key == key) else {
            return;
        };
        let mut bars = self.bars_last.clone();
        bars.retain(|b| b.window != window);
        bars.push(BarSeen {
            window,
            screen,
            tabs: tabs.to_vec(),
        });
        let DropTo::Bar { window: to, before } = drop_target(&d, &bars) else {
            return;
        };
        if to != window || tabs.is_empty() {
            return;
        }
        let x = match before.and_then(|b| tabs.iter().find(|(k, _)| *k == b)) {
            Some((_, r)) => r.left() - 2.0,
            None => tabs[tabs.len() - 1].1.right() + 2.0,
        };
        ui.painter().vline(
            x,
            tabs[0].1.y_range(),
            egui::Stroke::new(2.0, ui.visuals().selection.bg_fill),
        );
    }

    /// The key of the tab being dragged along a tab bar (the main one's or a window's), if any.
    fn dragged_key(&self) -> Option<u64> {
        self.window_drag
            .or_else(|| self.tab_drag.and_then(|i| self.tabs.get(i).map(|t| t.key)))
    }
}

/// Where a tab dropped at x goes: before the first tab whose middle is right of x (the end past them all).
pub fn drop_index(middles: &[f32], x: f32) -> usize {
    middles.iter().position(|&m| x < m).unwrap_or(middles.len())
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{Rect, pos2};

    fn bar(window: Option<u64>, screen: Option<Rect>, keys: &[u64]) -> BarSeen {
        BarSeen {
            window,
            screen,
            tabs: keys
                .iter()
                .enumerate()
                .map(|(i, &k)| {
                    (
                        k,
                        Rect::from_min_size(pos2(i as f32 * 100.0, 0.0), egui::vec2(90.0, 20.0)),
                    )
                })
                .collect(),
        }
    }

    #[test]
    fn where_a_tab_dropped_goes() {
        let main = Rect::from_min_max(pos2(0.0, 0.0), pos2(1000.0, 800.0));
        let win = Rect::from_min_max(pos2(1200.0, 100.0), pos2(1800.0, 600.0));
        let bars = [bar(None, Some(main), &[1, 2, 3]), bar(Some(7), Some(win), &[4, 5])];
        let drop = |from, screen: Option<egui::Pos2>, local: egui::Pos2| TabDrop {
            key: 1,
            from,
            screen,
            local,
        };
        // along its own bar: before the tab whose middle is right of it
        assert_eq!(
            drop_target(&drop(None, Some(pos2(160.0, 10.0)), pos2(160.0, 10.0)), &bars),
            DropTo::Bar {
                window: None,
                before: Some(3)
            }
        );
        // onto the window of tabs: its bar, at the place its x there gives; past its last
        assert_eq!(
            drop_target(&drop(None, Some(pos2(1240.0, 110.0)), pos2(1240.0, 110.0)), &bars),
            DropTo::Bar {
                window: Some(7),
                before: Some(4)
            }
        );
        assert_eq!(
            drop_target(&drop(None, Some(pos2(1700.0, 110.0)), pos2(1700.0, 110.0)), &bars),
            DropTo::Bar {
                window: Some(7),
                before: None
            }
        );
        // from the window onto the main one
        assert_eq!(
            drop_target(&drop(Some(7), Some(pos2(20.0, 300.0)), pos2(-1180.0, 200.0)), &bars),
            DropTo::Bar {
                window: None,
                before: Some(1)
            }
        );
        // outside every window: a window of its own there
        assert_eq!(
            drop_target(&drop(None, Some(pos2(1100.0, 900.0)), pos2(1100.0, 900.0)), &bars),
            DropTo::NewWindow(pos2(1100.0, 900.0))
        );
        // the screen not known: along its own bar only
        let blind = [bar(None, None, &[1, 2, 3]), bar(Some(7), None, &[4, 5])];
        assert_eq!(
            drop_target(&drop(Some(7), None, pos2(500.0, 5.0)), &blind),
            DropTo::Bar {
                window: Some(7),
                before: None
            }
        );
        assert_eq!(
            drop_target(&drop(Some(9), None, pos2(5.0, 5.0)), &blind),
            DropTo::Nowhere
        );
    }
}
