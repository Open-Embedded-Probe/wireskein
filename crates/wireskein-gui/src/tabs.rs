//! Several recordings open as tabs: a session each (the core's: its recording, views, lists, markers, compared
//! recording, jobs), with the dock's panels and what the frontend keeps for it. The tab in front is the app's own
//! `s` / `dock` / per-tab parts of `u`; the others are parked here and swapped in when chosen. Their jobs and
//! captures go on behind (tagged with the tab's key, so a result comes back to its own session). The keys, the
//! theme and the language are the app's: shared by every tab.
//!
//! A tab closes through the core's question about what is unsaved (`Command::Close`, then `Session::confirm`); the
//! window closes once every tab with something unsaved was asked.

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
}

/// A tab behind the one in front.
pub struct Parked {
    pub s: Session,
    pub dock: DockState<Tab>,
    pub opening: Opening,
    pub ui: TabUi,
}

/// A tab: its key (the tag of its jobs and captures) and, while it is behind, what it holds.
pub struct TabSlot {
    pub key: u64,
    pub parked: Option<Box<Parked>>,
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
        let Some(mut p) = self.tabs[i].parked.take() else {
            return;
        };
        // the lists in windows of their own go back into the dock they came from
        for l in std::mem::take(&mut self.os_lists) {
            self.dock.push_to_focused_leaf(Tab::List(l));
        }
        let (lang, keymap, snap) = (self.s.lang, self.s.keymap.clone(), self.s.snap);
        let defs: Vec<String> = self.s.definitions.iter().map(|d| d.dir.clone()).collect();
        std::mem::swap(&mut self.s, &mut p.s);
        std::mem::swap(&mut self.dock, &mut p.dock);
        std::mem::swap(&mut self.opening, &mut p.opening);
        swap_ui(&mut self.u, &mut p.ui);
        self.tabs[a].parked = Some(p);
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
        self.u.perf.drawn = 0;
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

    /// The tab bar: a tab for each recording (its title, a dot while something is unsaved), × to close, + for a
    /// new one.
    pub(crate) fn tab_bar(&mut self, ui: &mut egui::Ui) {
        let lang = self.s.lang;
        let a = self.active_tab();
        let mut go: Option<usize> = None;
        let mut close: Option<usize> = None;
        let mut new = false;
        egui::ScrollArea::horizontal().id_salt("tab-bar").show(ui, |ui| {
            ui.horizontal(|ui| {
                for i in 0..self.tabs.len() {
                    let Some(s) = self.tab_session(i) else { continue };
                    let busy = s.busy();
                    let mut text = RichText::new(title(s));
                    if i == a {
                        text = text.strong();
                    }
                    let r = ui.selectable_label(i == a, text);
                    let r = match &s.doc {
                        Some(d) => r.on_hover_text(&d.title),
                        None => r,
                    };
                    if r.clicked() {
                        go = Some(i);
                    }
                    if r.middle_clicked() {
                        close = Some(i);
                    }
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
        if let Some(i) = go {
            self.switch_tab(i);
        }
        if let Some(i) = close {
            self.close_tab(i);
        }
        if new {
            self.new_tab();
        }
    }
}
