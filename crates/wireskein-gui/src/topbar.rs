//! The top line: the menus under one button (Menu), the recordings' tabs, and at the right the capture's summary (the
//! device, the lines, how, the trigger: what the next capture takes; a press opens the ribbon's Capture tab, where
//! they are set), "Capture" (while it captures, "Stop") and the settings. A command is in one menu, under a small
//! head of what it is for; the palette has them all.

use crate::app::{App, Ctx, Tab};
use crate::look;
use crate::prefs::Ask;
use crate::theme::Pal;
use eframe::egui::{self, RichText};
use wireskein_view::Session;
use wireskein_view::bands::BandKind;
use wireskein_view::capture::CaptureCmd;
use wireskein_view::command::{Command, info};
use wireskein_view::layout::Radix;
use wireskein_view::text::tr;
use wireskein_view::time::TimeBase;

/// What was chosen on the bar.
#[derive(Default)]
struct Chosen {
    /// commands by id
    ids: Vec<String>,
    cmds: Vec<Command>,
    panels: Vec<Tab>,
    asks: Vec<Ask>,
    open: Option<String>,
    arrange: Option<String>,
    keep: bool,
    settings: Option<crate::prefs::Page>,
    /// an address of Help's
    browse: Option<String>,
}

/// A menu being drawn: the session it reads, what was chosen in it.
struct Menu<'a> {
    s: &'a Session,
    pal: Pal,
    out: &'a mut Chosen,
}

impl Menu<'_> {
    fn t<'k>(&self, k: &'k str) -> &'k str {
        tr(k, self.s.lang)
    }
    fn head(&self, ui: &mut egui::Ui, key: &str) {
        ui.add_space(3.0);
        look::hint(ui, &self.pal, self.t(key));
    }
    /// A command by its id: its label, its key at the right.
    fn item(&mut self, ui: &mut egui::Ui, id: &str) {
        self.item_if(ui, id, true)
    }
    fn item_if(&mut self, ui: &mut egui::Ui, id: &str, can: bool) {
        let name = info(id).map(|c| c.label(self.s.lang)).unwrap_or(id).to_string();
        self.named(ui, id, &name, can)
    }
    fn named(&mut self, ui: &mut egui::Ui, id: &str, name: &str, can: bool) {
        let key = self
            .s
            .keymap
            .keys_of(id)
            .first()
            .map(|k| k.to_string())
            .unwrap_or_default();
        let b = egui::Button::new(name).shortcut_text(RichText::new(key).small());
        if ui.add_enabled(can, b).clicked() {
            self.out.ids.push(id.into());
            ui.close();
        }
    }
    fn items(&mut self, ui: &mut egui::Ui, ids: &[&str]) {
        for id in ids {
            self.item(ui, id);
        }
    }
    fn panel(&mut self, ui: &mut egui::Ui, tab: Tab) {
        if ui.button(self.t(tab.text_key())).clicked() {
            self.out.panels.push(tab);
            ui.close();
        }
    }
}

impl App {
    pub(crate) fn top_bar(&mut self, ui: &mut egui::Ui) {
        let mut out = Chosen::default();
        let pal = self.u.pal;
        let kept: Vec<String> = self.config.layouts.keys().cloned().collect();
        let fixed = self.u.fixed;
        let recent = self.u.recent.clone();
        let steps = (!self.s.edits.undo.is_empty(), !self.s.edits.redo.is_empty());
        let mut gear = false;
        egui::MenuBar::new().ui(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            let mut m = Menu {
                s: &self.s,
                pal,
                out: &mut out,
            };
            let menu = ui.menu_button(tr("rb.menu", self.s.lang), |ui| {
                ui.menu_button(m.t("menu.file"), |ui| {
                    ui.set_min_width(260.0);
                    m.items(ui, &["app.open", "app.open_run"]);
                    ui.menu_button(m.t("ui.recent"), |ui| {
                        for p in &recent {
                            if ui.button(p).clicked() {
                                m.out.open = Some(p.clone());
                                ui.close();
                            }
                        }
                        if recent.is_empty() {
                            look::hint(ui, &pal, m.t("start.no_recent"));
                        }
                    });
                    ui.separator();
                    m.items(ui, &["app.save", "file.reload", "file.close"]);
                    if m.s.doc.as_ref().is_some_and(|d| d.parts.len() > 1) {
                        m.items(ui, &["file.prev_part", "file.next_part"]);
                    }
                    ui.separator();
                    ui.menu_button(m.t("menu.export"), |ui| {
                        m.items(
                            ui,
                            &[
                                "export.range",
                                "export.by_markers",
                                "export.csv",
                                "export.png",
                                "export.svg_light",
                                "export.svg_dark",
                                "export.svg_mono",
                                "list.export_csv",
                                "list.export_json",
                                "analysis.export",
                                "analysis.save_annotations",
                            ],
                        );
                    });
                });
                ui.menu_button(m.t("menu.edit"), |ui| {
                    ui.set_min_width(260.0);
                    // the last edit undone / done again, named by what it was
                    for (id, can) in [("edit.undo", steps.0), ("edit.redo", steps.1)] {
                        let name = m.s.edit_label(id == "edit.undo");
                        m.named(ui, id, &name, can);
                    }
                    ui.separator();
                    m.head(ui, "menu.marks");
                    let range = m.s.selection.is_some();
                    m.item(ui, "marker.add");
                    m.item_if(ui, "marker.from_range", range);
                    m.items(
                        ui,
                        &[
                            "marker.select",
                            "marker.hide_all",
                            "callout.add",
                            "cursor.a",
                            "cursor.b",
                            "cursor.clear",
                        ],
                    );
                    ui.separator();
                    // in the order of what is wanted (docs/design.md §6.1): look at a part, back, beside, cut
                    m.head(ui, "rb.range");
                    m.item(ui, "range.narrow");
                    let narrowed = m.s.doc.as_ref().is_some_and(|d| d.shown.is_some());
                    m.item_if(ui, "range.whole", narrowed);
                    m.item(ui, "range.open_tab");
                    ui.separator();
                    m.head(ui, "menu.cut");
                    m.item_if(ui, "range.crop", range);
                    m.items(ui, &["range.crop_view", "range.delete_before", "range.delete_after"]);
                    m.item_if(ui, "range.clear", range);
                });
                ui.menu_button(m.t("menu.view"), |ui| {
                    ui.set_min_width(260.0);
                    m.head(ui, "menu.zoom");
                    m.items(
                        ui,
                        &[
                            "view.fit",
                            "view.zoom_in",
                            "view.zoom_out",
                            "view.back",
                            "view.time",
                            "view.autoset",
                        ],
                    );
                    ui.separator();
                    ui.menu_button(m.t("menu.time_base"), |ui| {
                        let now = m.s.time_base;
                        for (id, on) in [
                            ("time.start", now == TimeBase::Start),
                            ("time.shown", now == TimeBase::Shown),
                            ("time.trigger", now == TimeBase::Trigger),
                            ("time.marker", matches!(now, TimeBase::Marker(_))),
                            ("time.clock", now == TimeBase::Clock),
                            ("time.wall", now == TimeBase::Wall),
                        ] {
                            let name = info(id).map(|c| c.label(m.s.lang)).unwrap_or(id);
                            if ui.radio(on, name).clicked() {
                                m.out.ids.push(id.into());
                                ui.close();
                            }
                        }
                    });
                    ui.menu_button(m.t("menu.radix"), |ui| {
                        for r in Radix::ALL {
                            if ui.radio(m.s.layout.radix == r, m.t(r.text_key())).clicked() {
                                m.out.cmds.push(Command::SetRadix(r));
                                ui.close();
                            }
                        }
                    });
                    // the tools' findings as bands on the waveform, each kind on or off
                    ui.menu_button(m.t("bands.title"), |ui| {
                        for k in BandKind::ALL {
                            let mut on = m.s.bands.get(k);
                            if ui.checkbox(&mut on, m.t(k.text_key())).clicked() {
                                m.out.cmds.push(Command::SetBands { kind: k, on });
                            }
                        }
                    });
                    ui.separator();
                    m.head(ui, "menu.add");
                    m.items(ui, &["view.add", "list.add", "list.detach", "terminal.add"]);
                    ui.separator();
                    ui.menu_button(m.t("menu.arrange"), |ui| {
                        for (k, name) in [
                            ("standard", "layout.standard"),
                            ("list", "arrange.list"),
                            ("two", "layout.two"),
                        ] {
                            if ui.button(m.t(name)).clicked() {
                                m.out.arrange = Some(k.into());
                                ui.close();
                            }
                        }
                        for name in &kept {
                            if ui.button(format!("★ {name}")).clicked() {
                                m.out.arrange = Some(format!("kept:{name}"));
                                ui.close();
                            }
                        }
                        if ui.button(m.t("ui.keep_layout")).clicked() {
                            m.out.keep = true;
                            ui.close();
                        }
                        ui.separator();
                        let mut on = fixed;
                        if ui
                            .checkbox(&mut on, m.t("arrange.fixed"))
                            .on_hover_text(m.t("arrange.fixed_tip"))
                            .clicked()
                        {
                            m.out.asks.push(Ask::Fixed(on));
                            ui.close();
                        }
                        if ui.button(m.t("arrange.reset")).clicked() {
                            m.out.asks.push(Ask::Reset);
                            ui.close();
                        }
                    });
                });
                ui.menu_button(m.t("menu.tools"), |ui| {
                    ui.set_min_width(280.0);
                    m.head(ui, "menu.reading");
                    m.items(ui, &["analysis.run", "analysis.manual"]);
                    m.item_if(ui, "analysis.range", m.s.selection.is_some());
                    m.panel(ui, Tab::AnalysisSettings);
                    m.panel(ui, Tab::Drafts);
                    m.item(ui, "analysis.use_for_capture");
                    ui.separator();
                    m.head(ui, "menu.measure");
                    for t in [Tab::Stats, Tab::Periods, Tab::Delays] {
                        m.panel(ui, t);
                    }
                    let analog = m.s.doc.as_ref().is_some_and(|d| !d.analog.is_empty());
                    ui.add_enabled_ui(analog, |ui| {
                        ui.menu_button(m.t("tools.analog"), |ui| {
                            for t in [Tab::Spectrum, Tab::Xy, Tab::Persist] {
                                m.panel(ui, t);
                            }
                        });
                    });
                    m.panel(ui, Tab::Compare);
                    ui.separator();
                    m.head(ui, "menu.find");
                    m.items(ui, &["search.focus", "pattern.show"]);
                    ui.menu_button(m.t("menu.goto"), |ui| {
                        m.items(
                            ui,
                            &[
                                "error.next",
                                "error.prev",
                                "marker.next",
                                "marker.prev",
                                "pattern.next",
                                "pattern.prev",
                                "run.next_ng",
                                "run.prev_ng",
                                "stats.next_fail",
                                "stats.prev_fail",
                                "periods.next_outlier",
                            ],
                        );
                    });
                    ui.separator();
                    m.panel(ui, Tab::Auto);
                });
                ui.menu_button(m.t("menu.help"), |ui| {
                    m.items(ui, &["app.palette", "app.keys", "app.settings"]);
                    ui.separator();
                    for l in wireskein_view::links::help(m.s.lang) {
                        let tip = format!("{} {}", m.t("help.tip"), l.url);
                        if ui.button(m.t(l.key)).on_hover_text(tip).clicked() {
                            m.out.browse = Some(l.url);
                            ui.close();
                        }
                    }
                    ui.separator();
                    if ui.button(m.t("menu.about")).clicked() {
                        m.out.settings = Some(crate::prefs::Page::About);
                        ui.close();
                    }
                });
            });
            crate::panels::read_as(ui, &menu.response, tr("rb.menu", self.s.lang));
            // at the right the settings, "Capture" and its summary; the recordings' tabs in what is left
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let r = ui.button(tr("side.settings", self.s.lang)).on_hover_text("Ctrl+,");
                crate::panels::read_as(ui, &r, tr("side.settings", self.s.lang));
                gear = r.clicked();
                capture(ui, &self.s, &pal, &mut out);
                ui.add_space(6.0);
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| self.tab_bar(ui));
            });
        });
        if gear {
            let on = self.t.shell.settings.is_some();
            self.t.shell.settings = (!on).then_some(self.u.settings_page);
        }
        self.top_done(out);
    }

    /// What was chosen on the bar, done.
    fn top_done(&mut self, out: Chosen) {
        for id in out.ids {
            if let Some(c) = self.s.command_for(&id) {
                self.ctx().run(c);
            }
        }
        for c in out.cmds {
            self.ctx().run(c);
        }
        if let Some(p) = out.open {
            self.open_paths(&[p]);
        }
        for t in out.panels {
            self.show_tab(t);
        }
        if let Some(a) = out.arrange {
            self.arrange(&a);
        }
        if out.keep {
            self.keep_arrangement();
        }
        if let Some(p) = out.settings {
            self.t.shell.settings = Some(p);
            self.u.settings_page = p;
        }
        if let Some(url) = out.browse {
            self.u.browse(&url);
        }
        self.u.asks.extend(out.asks);
    }
}

/// The capture settings and "Capture" on the bar of a tab's own window, for that tab.
pub(crate) fn capture_bar(ui: &mut egui::Ui, cx: &mut Ctx, dock: &mut egui_dock::DockState<Tab>) {
    let mut out = Chosen::default();
    let pal = cx.u.pal;
    capture(ui, cx.s, &pal, &mut out);
    for id in out.ids {
        if let Some(c) = cx.s.command_for(&id) {
            cx.run(c);
        }
    }
    for c in out.cmds {
        cx.run(c);
    }
    for t in out.panels {
        crate::shell::show_in(cx, dock, t);
    }
}

/// "Capture" (or "Stop"), and before it the capture's summary, drawn from the right: as many of its parts as the
/// line has room for (the device first), none in a narrow window. A press on the summary opens the Capture tab.
fn capture(ui: &mut egui::Ui, s: &Session, pal: &Pal, out: &mut Chosen) {
    let t = |k: &'static str| tr(k, s.lang);
    let key = |id: &str| s.keymap.keys_of(id).first().map(|k| k.to_string()).unwrap_or_default();
    if s.capture.capturing() {
        let b = look::stop_button(&format!("■ {}", t("quick.stop")), pal);
        if ui.add(b).on_hover_text(key("capture.stop")).clicked() {
            out.ids.push("capture.stop".into());
        }
    } else {
        // greyed until a capture can start, why under the pointer (the band and the start screen say it in words)
        let blocked = s.capture_blocked();
        let b = look::go_button(&format!("● {}", t("quick.capture")), pal);
        let r = ui.add_enabled(blocked.is_none(), b).on_hover_text(key("capture.start"));
        let r = match &blocked {
            Some(b) => r.on_disabled_hover_text(&b.text),
            None => r,
        };
        if r.clicked() {
            out.cmds.push(Command::Capture(CaptureCmd::Start));
        }
    }
    ui.add_space(4.0);
    // (the parts and their order are the core's: the same on the web)
    let (mut parts, all) = s.capture_summary();
    let font = egui::TextStyle::Body.resolve(ui.style());
    let small = egui::TextStyle::Small.resolve(ui.style());
    let width = |text: &str, f: &egui::FontId| {
        ui.painter()
            .layout_no_wrap(text.to_string(), f.clone(), pal.text)
            .size()
            .x
    };
    // (a third of the line at most: the recordings' tabs keep the rest)
    let room = (ui.available_width() * 0.6).min(ui.available_width() - 160.0);
    let head = t("rb.summary");
    let said = |parts: &[String]| parts.join(" · ");
    while !parts.is_empty() && width(head, &small) + width(&said(&parts), &font) + 40.0 > room {
        parts.pop();
    }
    if parts.is_empty() {
        return;
    }
    let mut text = egui::text::LayoutJob::default();
    text.append(head, 0.0, egui::text::TextFormat::simple(small, pal.dim));
    text.append(&said(&parts), 8.0, egui::text::TextFormat::simple(font, pal.text));
    let b = egui::Button::new(text)
        .stroke(egui::Stroke::new(1.0, pal.line))
        .corner_radius(12.0);
    let r = ui.add(b).on_hover_text(t("rb.summary_tip"));
    crate::panels::read_as(ui, &r, all);
    if r.clicked() {
        out.cmds.push(Command::Screen(wireskein_view::ribbon::ScreenCmd::Tab(
            wireskein_view::ribbon::RibbonTab::Capture,
        )));
        out.cmds
            .push(Command::Screen(wireskein_view::ribbon::ScreenCmd::Fold(false)));
    }
}
