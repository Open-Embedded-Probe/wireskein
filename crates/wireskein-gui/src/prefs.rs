//! The settings, in place of the rest of the screen (Ctrl+, or the foot of the bar on the left): their pages at the
//! left with a field to find one, one column at the right, each done at once. What is changed while working (the
//! capture's rate, a limit, an offset) is where the work is, not here. What the panels cannot do themselves (the
//! theme, the automation API, the arrangement) is asked of the app (`Ui::asks`).

use crate::app::{Ctx, Tab};
use crate::assoc::{self, Opens};
use crate::look;
use eframe::egui::{self, RichText};
use serde::{Deserialize, Serialize};
use wireskein_view::Lang;
use wireskein_view::automation::AutoCmd;
use wireskein_view::command::Command;
use wireskein_view::text::tr;

/// A page of the settings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Page {
    #[default]
    General,
    Devices,
    Analysis,
    Keys,
    Link,
    Files,
    Developer,
    About,
}

impl Page {
    pub const ALL: [Page; 8] = [
        Page::General,
        Page::Devices,
        Page::Analysis,
        Page::Keys,
        Page::Link,
        Page::Files,
        Page::Developer,
        Page::About,
    ];
    pub fn text_key(self) -> &'static str {
        match self {
            Page::General => "settings.general",
            Page::Devices => "settings.devices",
            Page::Analysis => "settings.analysis",
            Page::Keys => "settings.keys",
            Page::Link => "settings.link",
            Page::Files => "settings.files",
            Page::Developer => "settings.dev",
            Page::About => "settings.about",
        }
    }
    /// The words it is found by beside its rows' own.
    fn words(self) -> &'static [&'static str] {
        match self {
            Page::Devices => &["cap.sigrok_tools", "cap.sigrok_help"],
            Page::Analysis => &["ui.definitions", "ui.definitions_hint", "ui.drafts"],
            Page::Keys => &["ui.keys_hint", "ui.command", "ui.key"],
            _ => &[],
        }
    }
}

/// The theme chosen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Theme {
    #[default]
    Dark,
    Light,
    /// the system's
    System,
}

/// What the settings (and the menus) ask of the app.
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    Theme(Theme),
    /// the arrangement fixed, or every panel moved as wanted
    Fixed(bool),
    /// the first arrangement again
    Reset,
    /// the automation API served or not
    Serve(bool),
    Synth(u64),
    /// an arrangement by its name (`App::arrange`)
    Arrange(String),
    /// the arrangement there is kept by a name
    KeepLayout,
}

/// What the settings keep while they are open.
#[derive(Default)]
pub struct PrefsUi {
    pub find: String,
    /// what each kind of file opens with, as last asked of the system
    pub opens: Option<[Opens; 3]>,
    pub opens_error: Option<String>,
}

const NAV_W: f32 = 210.0;
const COLUMN_W: f32 = 760.0;

fn t<'k>(cx: &Ctx, k: &'k str) -> &'k str {
    tr(k, cx.s.lang)
}

/// The settings' screen.
pub fn show(ui: &mut egui::Ui, cx: &mut Ctx) {
    let Some(page) = cx.t.shell.settings else { return };
    let pal = cx.u.pal;
    if ui.input(|i| i.key_pressed(egui::Key::Escape)) && cx.u.binding.is_none() && cx.t.palette.is_none() {
        cx.t.shell.settings = None;
        return;
    }
    let full = ui.available_rect_before_wrap();
    let nav = egui::Rect::from_min_max(full.min, egui::pos2(full.left() + NAV_W, full.bottom()));
    ui.painter()
        .vline(nav.right(), nav.y_range(), egui::Stroke::new(1.0, pal.line));
    let find = cx.u.prefs.find.trim().to_lowercase();
    ui.scope_builder(
        egui::UiBuilder::new().max_rect(nav.shrink2(egui::vec2(10.0, 12.0))),
        |ui| {
            let hint = t(cx, "settings.search").to_string();
            let r = ui.add(
                egui::TextEdit::singleline(&mut cx.u.prefs.find)
                    .hint_text(hint.as_str())
                    .desired_width(f32::INFINITY),
            );
            crate::panels::read_as(ui, &r, hint);
            ui.add_space(6.0);
            for p in Page::ALL {
                let item = look::Item {
                    on: p == page && find.is_empty(),
                    name: t(cx, p.text_key()),
                    ..Default::default()
                };
                if item.show(ui, &pal).clicked() {
                    cx.t.shell.settings = Some(p);
                    cx.u.settings_page = p;
                    cx.u.prefs.find.clear();
                }
            }
        },
    );
    let body = egui::Rect::from_min_max(egui::pos2(nav.right() + 1.0, full.top()), full.max);
    ui.scope_builder(egui::UiBuilder::new().max_rect(body), |ui| {
        egui::ScrollArea::vertical()
            .id_salt(("prefs", page))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                egui::Frame::NONE
                    .inner_margin(egui::Margin::symmetric(30, 16))
                    .show(ui, |ui| {
                        ui.set_max_width(COLUMN_W);
                        ui.set_width(ui.available_width().min(COLUMN_W));
                        ui.horizontal(|ui| {
                            let head = if find.is_empty() {
                                page.text_key()
                            } else {
                                "settings.title"
                            };
                            ui.label(RichText::new(t(cx, head)).size(20.0).strong());
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui.button(t(cx, "settings.close")).on_hover_text("Esc").clicked() {
                                    cx.t.shell.settings = None;
                                }
                            });
                        });
                        ui.add_space(8.0);
                        if find.is_empty() {
                            draw(ui, cx, page, "");
                            return;
                        }
                        // every row with the words typed, under its page's name
                        let mut any = false;
                        for p in Page::ALL {
                            let whole = std::iter::once(p.text_key())
                                .chain(p.words().iter().copied())
                                .any(|k| t(cx, k).to_lowercase().contains(&find));
                            let q = if whole { "" } else { find.as_str() };
                            if !whole && !rows_of(p).iter().any(|k| t(cx, k).to_lowercase().contains(&find)) {
                                continue;
                            }
                            any = true;
                            look::section(ui, &pal, t(cx, p.text_key()));
                            draw(ui, cx, p, q);
                        }
                        if !any {
                            look::hint(ui, &pal, t(cx, "settings.nothing"));
                        }
                    });
            });
    });
}

/// The rows of a page (their texts' keys), for finding one.
fn rows_of(p: Page) -> &'static [&'static str] {
    match p {
        Page::General => &[
            "settings.lang",
            "settings.theme",
            "settings.reload",
            "settings.reload_tip",
            "settings.notices",
            "settings.notices_tip",
            "arrange.fixed",
            "arrange.fixed_tip",
            "arrange.reset",
        ],
        Page::Link => &["settings.api_on", "settings.api_tip"],
        Page::Files => &[
            "settings.kind_wireskein",
            "settings.kind_sr",
            "settings.kind_vcd",
            "settings.files_tip",
        ],
        Page::Developer => &[
            "settings.dev_on",
            "settings.dev_on_tip",
            "settings.synth",
            "settings.synth_tip",
        ],
        Page::About => &[
            "settings.version",
            "settings.license",
            "settings.gpu",
            "settings.kept_in",
            "ui.font",
            "help.start",
            "help.app",
            "help.samples",
            "help.docs",
            "help.report",
        ],
        _ => &[],
    }
}

/// A setting: its name, what it is in a dimmer line under it, its control at the right. Left out when it has none
/// of the words looked for.
fn row(ui: &mut egui::Ui, cx: &mut Ctx, q: &str, name: &str, tip: &str, control: impl FnOnce(&mut egui::Ui, &mut Ctx)) {
    if !q.is_empty() && !name.to_lowercase().contains(q) && !tip.to_lowercase().contains(q) {
        return;
    }
    let pal = cx.u.pal;
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        let w = ui.available_width();
        ui.vertical(|ui| {
            ui.set_width((w * 0.58).min(460.0));
            ui.add(egui::Label::new(name).wrap());
            if !tip.is_empty() {
                ui.add(egui::Label::new(RichText::new(tip).color(pal.dim).small()).wrap());
            }
        });
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| control(ui, cx));
    });
    ui.add_space(8.0);
    ui.separator();
}

fn draw(ui: &mut egui::Ui, cx: &mut Ctx, page: Page, q: &str) {
    let lang = cx.s.lang;
    let t = |k: &'static str| tr(k, lang);
    let pal = cx.u.pal;
    match page {
        Page::General => {
            row(ui, cx, q, t("settings.lang"), "", |ui, cx| {
                let mut l = cx.s.lang;
                let r = egui::ComboBox::from_id_salt("settings-lang")
                    .selected_text(l.name())
                    .width(150.0)
                    .show_ui(ui, |ui| {
                        for x in Lang::all() {
                            ui.selectable_value(&mut l, x, x.name());
                        }
                    });
                crate::panels::read_as(ui, &r.response, t("settings.lang"));
                if l != cx.s.lang {
                    cx.run(Command::SetLang(l));
                    cx.u.keep = true;
                }
            });
            row(ui, cx, q, t("settings.theme"), "", |ui, cx| {
                let mut th = cx.u.theme;
                let name = |x: Theme| match x {
                    Theme::Dark => t("settings.theme_dark"),
                    Theme::Light => t("settings.theme_light"),
                    Theme::System => t("settings.theme_os"),
                };
                let r = egui::ComboBox::from_id_salt("settings-theme")
                    .selected_text(name(th))
                    .width(150.0)
                    .show_ui(ui, |ui| {
                        for x in [Theme::System, Theme::Dark, Theme::Light] {
                            ui.selectable_value(&mut th, x, name(x));
                        }
                    });
                crate::panels::read_as(ui, &r.response, t("settings.theme"));
                if th != cx.u.theme {
                    cx.u.asks.push(Ask::Theme(th));
                }
            });
            row(ui, cx, q, t("settings.reload"), t("settings.reload_tip"), |ui, cx| {
                let mut on = cx.s.auto_reload;
                let r = ui.checkbox(&mut on, "");
                crate::panels::read_as(ui, &r, t("settings.reload"));
                if r.changed() {
                    cx.run(Command::SetAutoReload(on));
                    cx.u.keep = true;
                }
            });
            row(ui, cx, q, t("settings.notices"), t("settings.notices_tip"), |ui, cx| {
                let mut on = cx.s.auto.system_notices;
                let r = ui.checkbox(&mut on, "");
                crate::panels::read_as(ui, &r, t("settings.notices"));
                if r.changed() {
                    cx.run(Command::Auto(AutoCmd::SystemNotices(on)));
                }
            });
            row(ui, cx, q, t("arrange.fixed"), t("arrange.fixed_tip"), |ui, cx| {
                let mut on = cx.u.fixed;
                let r = ui.checkbox(&mut on, "");
                crate::panels::read_as(ui, &r, t("arrange.fixed"));
                if r.changed() {
                    cx.u.asks.push(Ask::Fixed(on));
                }
            });
            row(ui, cx, q, t("arrange.reset"), "", |ui, cx| {
                if ui.button(t("arrange.reset_short")).clicked() {
                    cx.u.asks.push(Ask::Reset);
                }
            });
        }
        Page::Devices => crate::capture::sigrok_tools(ui, cx),
        Page::Analysis => {
            crate::steer::definitions(ui, cx);
            ui.add_space(12.0);
            if ui.link(t("settings.drafts_link")).clicked() {
                cx.t.tabs_wanted.push(Tab::Drafts);
            }
        }
        Page::Keys => crate::panels::panel(ui, cx, &Tab::Keys),
        Page::Link => {
            let tip = t("settings.api_tip");
            row(ui, cx, q, t("settings.api_on"), tip, |ui, cx| {
                let mut on = cx.u.serving.is_some();
                let r = ui.checkbox(&mut on, "");
                crate::panels::read_as(ui, &r, t("settings.api_on"));
                if r.changed() {
                    cx.u.asks.push(Ask::Serve(on));
                }
                let state = match &cx.u.serving {
                    Some(url) => t("settings.api_at").replace("{url}", url),
                    None => t("settings.api_off").to_string(),
                };
                ui.label(RichText::new(state).color(pal.dim));
            });
        }
        Page::Files => files(ui, cx, q),
        Page::Developer => {
            row(ui, cx, q, t("settings.dev_on"), t("settings.dev_on_tip"), |ui, cx| {
                let r = ui.checkbox(&mut cx.u.dev, "");
                crate::panels::read_as(ui, &r, t("settings.dev_on"));
                if r.changed() {
                    cx.u.keep = true;
                }
            });
            row(ui, cx, q, t("settings.synth"), t("settings.synth_tip"), |ui, cx| {
                for (n, name) in [
                    (1_000_000_000, "1e9"),
                    (100_000_000, "1e8"),
                    (10_000_000, "1e7"),
                    (1_000_000, "1e6"),
                ] {
                    if ui.button(name).clicked() {
                        cx.u.asks.push(Ask::Synth(n));
                    }
                }
            });
            if q.is_empty() {
                look::section(ui, &pal, t("panel.perf"));
                crate::panels::panel(ui, cx, &Tab::Perf);
            }
        }
        Page::About => {
            let config = match &cx.u.config_at {
                Some(p) => p.display().to_string(),
                None => t("settings.not_kept").to_string(),
            };
            let font = match &cx.u.font {
                crate::theme::JpFont::System(p) => p.clone(),
                crate::theme::JpFont::Carried => "WireSkein UI JP".into(),
            };
            let gpu = cx.u.gpu.clone();
            for (k, v) in [
                ("settings.version", format!("WireSkein {}", env!("CARGO_PKG_VERSION"))),
                ("settings.license", env!("CARGO_PKG_LICENSE").to_string()),
                ("settings.kept_in", config),
                ("settings.gpu", gpu),
                ("ui.font", font),
            ] {
                if v.is_empty() {
                    continue;
                }
                row(ui, cx, q, t(k), "", |ui, _| {
                    ui.add(
                        egui::Label::new(RichText::new(&v).color(pal.dim))
                            .wrap()
                            .selectable(true),
                    );
                });
            }
            for l in wireskein_view::links::help(lang) {
                row(ui, cx, q, t(l.key), "", |ui, cx| {
                    let tip = format!("{} {}", t("help.tip"), l.url);
                    if ui.button(t("ui.open")).on_hover_text(tip).clicked() {
                        cx.u.browse(&l.url);
                    }
                });
            }
        }
    }
}

/// What opens each kind of file, and the button that makes it WireSkein.
fn files(ui: &mut egui::Ui, cx: &mut Ctx, q: &str) {
    let lang = cx.s.lang;
    let pal = cx.u.pal;
    let t = |k: &'static str| tr(k, lang);
    // (asked of the system once the page shows, never in a test)
    if cx.u.prefs.opens.is_none() && cx.u.dialogs {
        cx.u.prefs.opens = Some(assoc::Kind::ALL.map(assoc::opens));
    }
    let known = cx.u.prefs.opens.clone().unwrap_or_default();
    for (kind, now) in assoc::Kind::ALL.into_iter().zip(known) {
        let name = format!("{}  {}", kind.ext(), t(kind.text_key()));
        let tip = match &now {
            Opens::Unknown => t("settings.opens_unknown").to_string(),
            Opens::Ours => t("settings.opens_ours").to_string(),
            Opens::Other(a) => t("settings.opens_with").replace("{app}", a),
        };
        row(ui, cx, q, &name, &tip, |ui, cx| {
            if now == Opens::Ours {
                ui.label(RichText::new(t("settings.set")).color(pal.dim));
            } else if assoc::CAN_SET && ui.button(t("settings.open_ours")).clicked() {
                // (never set by a test: it would be the system's of whoever runs it)
                cx.u.prefs.opens_error = match cx.u.dialogs.then(|| assoc::set_ours(kind)) {
                    Some(Err(e)) => Some(tr(&e, lang).to_string()),
                    _ => None,
                };
                cx.u.prefs.opens = None;
            }
        });
    }
    if let Some(e) = &cx.u.prefs.opens_error {
        look::said(ui, pal.fail, e, false);
    }
    ui.add_space(6.0);
    look::hint(
        ui,
        &pal,
        t(if cfg!(target_os = "macos") {
            "settings.files_mac"
        } else {
            "settings.files_tip"
        }),
    );
}
