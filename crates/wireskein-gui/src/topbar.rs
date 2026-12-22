//! The bar at the top: the menus, and at the right the capture settings changed most (the core's `quick`: the
//! device, the channels, the rate, the length, the trigger, each a list that opens) beside "Capture" (while it
//! captures, "Stop"). A command is in one menu, under a small head of what it is for; the palette has them all.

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
use wireskein_view::quick::{Quick, QuickKind};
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
        let mut m = Menu {
            s: &self.s,
            pal,
            out: &mut out,
        };
        egui::MenuBar::new().ui(ui, |ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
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
                            "export.csv",
                            "export.png",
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
                m.items(
                    ui,
                    &["marker.add", "callout.add", "cursor.a", "cursor.b", "cursor.clear"],
                );
                ui.separator();
                m.head(ui, "menu.cut");
                let range = m.s.selection.is_some();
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
                if ui.button(m.t("menu.about")).clicked() {
                    m.out.settings = Some(crate::prefs::Page::About);
                    ui.close();
                }
            });
            // the capture's settings at the right
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                capture(ui, m.s, &pal, m.out)
            });
        });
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
            self.open_path(&p);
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

/// "Capture" (or "Stop"), and the settings before it, drawn from the right; what does not fit a narrow window is
/// left to the side: first the settings' names, then the settings.
fn capture(ui: &mut egui::Ui, s: &Session, pal: &Pal, out: &mut Chosen) {
    let t = |k: &'static str| tr(k, s.lang);
    let key = |id: &str| s.keymap.keys_of(id).first().map(|k| k.to_string()).unwrap_or_default();
    if s.capture.capturing() {
        let b = look::stop_button(&format!("■ {}", t("quick.stop")), pal);
        if ui.add(b).on_hover_text(key("capture.stop")).clicked() {
            out.ids.push("capture.stop".into());
        }
    } else {
        let b = look::go_button(&format!("● {}", t("quick.capture")), pal);
        if ui.add(b).on_hover_text(key("capture.start")).clicked() {
            // with nothing to capture from yet, or something wrong: the settings
            if s.quick_ready() {
                out.cmds.push(Command::Capture(CaptureCmd::Shown));
                out.cmds.push(Command::Capture(CaptureCmd::Start));
            } else {
                out.cmds.push(Command::NewCapture {
                    source: None,
                    preset: None,
                });
            }
        }
    }
    ui.add_space(4.0);
    let room = ui.available_width();
    let quick = s.quick();
    let font = egui::TextStyle::Body.resolve(ui.style());
    let small = egui::TextStyle::Small.resolve(ui.style());
    let width = |names: bool| -> f32 {
        quick
            .iter()
            .map(|q| {
                let w = |t: &str, f: &egui::FontId| {
                    ui.painter().layout_no_wrap(t.to_string(), f.clone(), pal.text).size().x
                };
                w(&q.value, &font) + if names { w(&q.name, &small) + 6.0 } else { 0.0 } + 36.0
            })
            .sum()
    };
    let names = width(true) < room;
    if !names && width(false) > room {
        return;
    }
    ui.add_enabled_ui(!s.capture.capturing(), |ui| {
        for q in quick.iter().rev() {
            setting(ui, s, pal, q, names, out);
        }
    });
}

/// A setting of the bar: its value, a list under it that opens, the way to all of them at its foot.
fn setting(ui: &mut egui::Ui, s: &Session, pal: &Pal, q: &Quick, names: bool, out: &mut Chosen) {
    let t = |k: &'static str| tr(k, s.lang);
    let mut text = egui::text::LayoutJob::default();
    let font = egui::TextStyle::Body.resolve(ui.style());
    if names {
        let small = egui::TextStyle::Small.resolve(ui.style());
        text.append(&q.name, 0.0, egui::text::TextFormat::simple(small, pal.dim));
    }
    let gap = if names { 6.0 } else { 0.0 };
    let c = if q.enabled { pal.text } else { pal.dim };
    text.append(&q.value, gap, egui::text::TextFormat::simple(font, c));
    let small = egui::FontId::proportional(9.0);
    text.append("▼", 6.0, egui::text::TextFormat::simple(small, pal.dim));
    let b = egui::Button::new(text).stroke(egui::Stroke::new(1.0, pal.line));
    let r = ui.add_enabled(q.enabled, b);
    crate::panels::read_as(ui, &r, format!("{} {}", q.name, q.value));
    let r = r.on_disabled_hover_text(format!("{}: {}", q.name, q.note.clone().unwrap_or_default()));
    let r = if names { r } else { r.on_hover_text(&q.name) };
    // (the devices are looked for as the list opens)
    if r.clicked() && q.kind == QuickKind::Device && !s.capture.capturing() {
        out.cmds.push(Command::Capture(CaptureCmd::Refresh));
    }
    // a channel after another taken without the list closing; elsewhere a choice closes it
    // (eight channels across)
    let width = match q.kind {
        QuickKind::Channels => 312.0,
        QuickKind::How => 380.0,
        _ => 250.0,
    };
    let behave = if q.kind == QuickKind::Channels {
        egui::PopupCloseBehavior::CloseOnClickOutside
    } else {
        egui::PopupCloseBehavior::CloseOnClick
    };
    egui::Popup::menu(&r).close_behavior(behave).width(width).show(|ui| {
        ui.set_width(width);
        egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
            if q.kind == QuickKind::Channels {
                let mut cmds = vec![];
                crate::capture::channels(ui, s, pal, &mut cmds);
                out.cmds.extend(cmds.into_iter().map(Command::Capture));
            } else {
                for c in &q.choices {
                    let r = look::Item {
                        on: c.on,
                        radio: true,
                        name: &c.label,
                        detail: &c.detail,
                        ..Default::default()
                    }
                    .show(ui, pal);
                    if r.clicked() {
                        out.cmds.push(Command::Capture(c.cmd.clone()));
                        if q.kind == QuickKind::Device {
                            // its settings are on the bar now: F5 starts
                            out.cmds.push(Command::Capture(CaptureCmd::Shown));
                        }
                    }
                }
                if let Some(n) = &q.note {
                    look::hint(ui, pal, n);
                }
            }
        });
        ui.separator();
        if ui.link(t("quick.more")).clicked() {
            out.panels.push(Tab::Capture);
            ui.close();
        }
    });
}
