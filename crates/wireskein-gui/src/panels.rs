//! The panels beside the waveform and the lists: measurements, markers, channels, the buses found, the search, the
//! background work, the recording and its notes, the test run, a decode added by hand, the keys, the frame's numbers;
//! and the command palette (the capture panel is `capture`). Each reads the session and sends commands.

use crate::app::{Ctx, Tab};
use crate::theme::{rgba, to_rgba};
use eframe::egui::{self, RichText};
use egui_extras::{Column, TableBuilder};
use serde_json::{Map, Value};
use wireskein_view::analysis::Verdict;
use wireskein_view::command::{Command, CommandId};
use wireskein_view::job::JobState;
use wireskein_view::layout::Radix;
use wireskein_view::protocols::{self, ManualBus, SettingKind};
use wireskein_view::run::{RunColumn, RunStatus};
use wireskein_view::time::{TimeBase, fmt_freq};

/// A string of the core's catalogue in the session's language (a key it lacks shown as is).
fn tr<'k>(cx: &Ctx, k: &'k str) -> &'k str {
    wireskein_view::text::tr(k, cx.s.lang)
}

/// A control's name for a screen reader (egui's AccessKit tree), where egui gives it none: a box to tick with no
/// text, a text box or a list to choose from beside its own label.
pub(crate) fn read_as(ui: &egui::Ui, r: &egui::Response, name: impl Into<String>) {
    let name = name.into();
    ui.ctx().accesskit_node_builder(r.id, |n| n.set_label(name));
}

fn heading(ui: &mut egui::Ui, text: &str) {
    ui.add_space(4.0);
    ui.label(RichText::new(text).strong());
}

/// The waveform's place when nothing is open: the start screen (docs/app.md §3.1, docs/design.md §6), which
/// is the capture's setup itself, in the order of the work and all in place (nothing drops over it): ① the device
/// (a press chooses it; listed again every few seconds while it shows: one plugged in shows at once), ② the lines
/// used, ③ the rate and the length, ④ the trigger, then the one "Capture". The steps after the device are quiet
/// until one is chosen, each saying why; "Capture" is greyed until a capture can start, with why under it
/// (`Session::capture_blocked`). Beside them: Open a file, Try the demo (one press: chosen and captured), the
/// recent files, the presets. Every step is the core's `quick` model, the same the band's fields are made of.
pub fn nothing_open(ui: &mut egui::Ui, cx: &mut Ctx) {
    use wireskein_view::capture::CaptureCmd as K;
    use wireskein_view::quick::QuickKind;
    let now = ui.input(|i| i.time);
    if cx.s.capture.relist(now) {
        ui.ctx().request_repaint();
    }
    // the next listing's turn comes without input
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_secs_f64(wireskein_view::capture::RELIST_S));
    let v = wireskein_view::start::start_view(cx.s, &cx.u.recent);
    let quick = cx.s.quick();
    let pal = cx.u.pal;
    let lang = cx.s.lang;
    let capturing = cx.s.capture.capturing();
    let blocked = if capturing { None } else { cx.s.capture_blocked() };
    // a capture asked for that could not start (F5): the step to put right brought into view
    let nudge_id = egui::Id::unique("start-nudge");
    let nudge = cx.s.capture.nudge;
    let nudged = ui.data_mut(|d| {
        let was: Option<u32> = d.get_temp(nudge_id);
        d.insert_temp(nudge_id, nudge);
        was.is_some_and(|was| was != nudge)
    });
    let key = |cx: &Ctx, id: &str| {
        cx.s.keymap
            .keys_of(id)
            .first()
            .map(|k| k.to_string())
            .unwrap_or_default()
    };
    let mut cmds: Vec<K> = vec![];
    // the steps scroll; the one "Capture" and why it cannot start stay at the foot
    let foot_h = 46.0 + 3.0 * ui.text_style_height(&egui::TextStyle::Body) + 16.0;
    let room = (ui.available_height() - foot_h).max(80.0);
    egui::ScrollArea::vertical()
        .id_salt("start")
        .max_height(room)
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.vertical_centered(|ui| {
                ui.set_max_width(760.0);
                ui.add_space(10.0);
                ui.heading(tr(cx, "start.title"));
                ui.add_space(6.0);
                if let Some(name) = &cx.u.reading {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(tr(cx, "status.reading").replace("{name}", name));
                    });
                    ui.add_space(6.0);
                }
                if let Some(why) = &cx.t.not_opened {
                    ui.add(egui::Label::new(RichText::new(why).color(pal.alert)).wrap());
                    ui.add_space(6.0);
                }
            });
            let wide = ui.available_width() >= 640.0;
            let side = |ui: &mut egui::Ui, cx: &mut Ctx| {
                ui.strong(tr(cx, "start.other"));
                let open = format!("{}  {}", tr(cx, "start.open"), key(cx, "app.open"));
                let b = egui::Button::new(open).min_size(egui::vec2(ui.available_width().min(260.0), 30.0));
                if ui.add(b).clicked()
                    && let Some(cmd) = cx.s.command_for("app.open")
                {
                    cx.run(cmd);
                }
                let b =
                    egui::Button::new(tr(cx, "start.demo")).min_size(egui::vec2(ui.available_width().min(260.0), 30.0));
                if ui
                    .add_enabled(!capturing, b)
                    .on_hover_text(tr(cx, "start.demo_hint"))
                    .clicked()
                {
                    cx.run(Command::Capture(K::TryDemo));
                }
                ui.add(egui::Label::new(RichText::new(tr(cx, "start.demo_hint")).color(pal.dim).small()).wrap());
                // the files opened lately
                heading(ui, tr(cx, "start.recent"));
                if v.recent.is_empty() {
                    ui.label(RichText::new(tr(cx, "start.no_recent")).color(pal.dim));
                }
                for p in v.recent.iter().take(8) {
                    let name = std::path::Path::new(p)
                        .file_name()
                        .map(|n| n.to_string_lossy().to_string())
                        .unwrap_or(p.clone());
                    if ui.link(name).on_hover_text(p).clicked() {
                        cx.t.prompt = Some(crate::app::Prompt::Files(vec![p.clone()]));
                    }
                }
                // the presets kept
                heading(ui, tr(cx, "start.presets"));
                if v.presets.is_empty() {
                    ui.label(RichText::new(tr(cx, "start.no_presets")).color(pal.dim));
                }
                for name in &v.presets {
                    if ui.link(name).clicked() {
                        cx.run(Command::Capture(K::LoadPreset(name.clone())));
                        cx.run(Command::Capture(K::Shown));
                    }
                }
            };
            let mut setup = |ui: &mut egui::Ui, cx: &mut Ctx, steps: std::ops::Range<usize>| {
                const N: [&str; 4] = ["①", "②", "③", "④"];
                for (n, q) in quick.iter().enumerate().filter(|(n, _)| steps.contains(n)) {
                    let missing = blocked.as_ref().is_some_and(|b| b.step == q.kind);
                    let head = ui
                        .horizontal(|ui| {
                            let mark = RichText::new(N[n.min(3)]).strong();
                            ui.label(if missing {
                                mark.color(pal.alert)
                            } else {
                                mark.color(pal.accent)
                            });
                            let r = ui.strong(&q.name);
                            ui.label(RichText::new(&q.value).color(pal.dim));
                            if q.kind == QuickKind::Device {
                                if v.listing {
                                    ui.spinner();
                                }
                                if ui
                                    .add_enabled(!capturing, egui::Button::new(tr(cx, "cap.refresh")).small())
                                    .clicked()
                                {
                                    cmds.push(K::Refresh);
                                }
                            }
                            r
                        })
                        .inner;
                    read_as(ui, &head, format!("{} {} {}", N[n.min(3)], q.name, q.value));
                    if nudged && missing {
                        head.scroll_to_me(Some(egui::Align::TOP));
                    }
                    ui.indent(("start-step", n), |ui| {
                        if !q.enabled {
                            // quiet until a device is chosen, saying why
                            let why = q.note.as_deref().unwrap_or(tr(cx, "start.after_device"));
                            ui.add(egui::Label::new(RichText::new(why).color(pal.dim).small()).wrap());
                            return;
                        }
                        ui.add_enabled_ui(!capturing, |ui| match q.kind {
                            QuickKind::Device => {
                                for d in &v.devices {
                                    let said = d.said(lang);
                                    let r = crate::look::Item {
                                        on: d.chosen,
                                        radio: true,
                                        name: &d.label,
                                        detail: &said,
                                        ..Default::default()
                                    }
                                    .show(ui, &pal);
                                    if r.on_hover_text(&d.source).clicked() {
                                        cmds.push(K::OpenDevice(d.source.clone()));
                                        cmds.push(K::Shown);
                                    }
                                }
                                if v.devices.is_empty() {
                                    let k = if v.listing { "cap.listing" } else { "start.no_devices" };
                                    ui.label(RichText::new(tr(cx, k)).color(pal.dim));
                                }
                                for (kind, e) in &v.failures {
                                    ui.label(RichText::new(format!("{kind}: {e}")).color(pal.dim).small());
                                }
                                if let Some(e) = &cx.s.capture.open_error {
                                    ui.add(
                                        egui::Label::new(RichText::new(format!("▲ {e}")).color(pal.alert).small())
                                            .wrap(),
                                    );
                                }
                                if let Some(why) = &v.unavailable {
                                    ui.label(RichText::new(why).color(pal.dim).small());
                                }
                            }
                            QuickKind::Channels => crate::capture::channels(ui, cx.s, &pal, &mut cmds),
                            QuickKind::How | QuickKind::Trigger => {
                                for c in &q.choices {
                                    let r = crate::look::Item {
                                        on: c.on,
                                        radio: true,
                                        name: &c.label,
                                        detail: &c.detail,
                                        ..Default::default()
                                    }
                                    .show(ui, &pal);
                                    if r.clicked() && !c.on {
                                        cmds.push(c.cmd.clone());
                                    }
                                }
                                if q.kind == QuickKind::How {
                                    // by hand: the mode, the rate and the length here, in place
                                    if cx.s.capture.settings.how == wireskein_view::rate::How::Hand {
                                        let f = cx.s.capture.form(lang);
                                        let s = cx.s.capture.settings.clone();
                                        let note = cx.s.capture.rate_note(lang);
                                        crate::capture::by_hand(ui, cx, &f, &s, note.as_ref(), &mut cmds);
                                    }
                                    if let Some(n) = &q.note {
                                        crate::look::hint(ui, &pal, n);
                                    }
                                } else if q.rows.is_empty() {
                                    if let Some(n) = &q.note {
                                        crate::look::hint(ui, &pal, n);
                                    }
                                } else {
                                    let open = cx.s.capture.settings.trigger.is_some();
                                    crate::look::folded(
                                        ui,
                                        &pal,
                                        "start-trigger",
                                        tr(cx, "start.trigger_lines"),
                                        None,
                                        open,
                                        |ui| {
                                            crate::look::hint(ui, &pal, tr(cx, "start.trigger_tip"));
                                            if let Some(c) = crate::ribbon::trigger_rows(ui, &q.rows) {
                                                cmds.push(c);
                                            }
                                        },
                                    );
                                }
                            }
                        });
                    });
                    ui.add_space(6.0);
                }
            };
            if wide {
                ui.horizontal_top(|ui| {
                    let all = ui.available_width();
                    // (a wide window: what is captured with on the left, how on the right, all four steps in sight
                    // above "Capture")
                    let two = all >= 960.0;
                    let right = (all * 0.34).min(if two { 240.0 } else { 300.0 });
                    let left = if two {
                        (all - right - 48.0).min(860.0)
                    } else {
                        (all * 0.6).min(520.0)
                    };
                    ui.add_space(((all - left - right - 24.0) / 2.0).max(0.0));
                    ui.allocate_ui_with_layout(
                        egui::vec2(left, 0.0),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| {
                            ui.set_width(left);
                            if two {
                                ui.columns(2, |c| {
                                    setup(&mut c[0], cx, 0..2);
                                    setup(&mut c[1], cx, 2..4);
                                });
                            } else {
                                setup(ui, cx, 0..4)
                            }
                        },
                    );
                    ui.add_space(24.0);
                    ui.allocate_ui_with_layout(
                        egui::vec2(right, 0.0),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| {
                            ui.set_width(right);
                            side(ui, cx)
                        },
                    );
                });
            } else {
                setup(ui, cx, 0..4);
                ui.add_space(10.0);
                side(ui, cx);
            }
        });
    // (in sight at the foot whatever the steps above are scrolled to)
    ui.separator();
    ui.vertical_centered(|ui| {
        ui.set_max_width(520.0);
        // the one "Capture": greyed until it can start, why said under it (and under the pointer)
        let go = format!("● {}  {}", tr(cx, "quick.capture"), key(cx, "capture.start"));
        let b = crate::look::go_button(&go, &pal).min_size(egui::vec2(ui.available_width(), 46.0));
        let r = ui.add_enabled(!capturing && blocked.is_none(), b);
        read_as(
            ui,
            &r,
            format!("{} ({})", tr(cx, "start.new"), key(cx, "capture.start")),
        );
        let r = match &blocked {
            Some(b) => r.on_disabled_hover_text(&b.text),
            None => r,
        };
        if r.clicked() {
            crate::ribbon::capture_now(cx);
        }
        let said = cx.s.start_said();
        let color = if blocked.is_some() { pal.alert } else { pal.dim };
        ui.add(egui::Label::new(RichText::new(said).color(color)).wrap());
    });
    for c in cmds {
        cx.run(Command::Capture(c));
    }
}

/// Measurements: the pulse under the pointer, the cursors and what lies between them.
pub fn measure(ui: &mut egui::Ui, cx: &mut Ctx) {
    let Some(d) = cx.s.doc.as_ref() else {
        ui.label(tr(cx, "doc.none"));
        return;
    };
    let axis = cx.s.axis();
    let hz = d.tick_hz;
    let pal = cx.u.pal;
    match cx.s.hover_pulse() {
        Some(p) => {
            egui::Grid::new("pulse").num_columns(2).striped(true).show(ui, |ui| {
                ui.label(tr(cx, "ui.line"));
                // a line of the reference's (its index there), or of the main one
                let name = if p.reference {
                    let of = cx.s.hover_of;
                    let at = cx.s.other(of).and_then(|r| Some((r, r.doc.lines.get(p.line)?)));
                    at.map(|(r, l)| match of {
                        0 => format!("{} {}", tr(cx, "ref.title"), l.name),
                        _ => format!("{} {}", r.doc.title, l.name),
                    })
                    .unwrap_or_default()
                } else {
                    d.lines[p.line].name.clone()
                };
                ui.label(format!("{name} · {}", axis.label(p.t as f64)));
                ui.end_row();
                ui.label(tr(cx, "ui.level"));
                ui.label(if p.level == 1 { "H" } else { "L" });
                ui.end_row();
                if let Some(w) = p.width() {
                    ui.label(tr(cx, "m.width"));
                    ui.label(axis.duration(w as f64));
                    ui.end_row();
                }
                if let Some(per) = p.period() {
                    ui.label(tr(cx, "m.period"));
                    ui.label(axis.duration(per as f64));
                    ui.end_row();
                    ui.label(tr(cx, "m.freq"));
                    ui.label(fmt_freq(hz / per as f64));
                    ui.end_row();
                }
                if let Some(du) = p.duty() {
                    ui.label(tr(cx, "m.duty"));
                    ui.label(format!("{:.2} %", du * 100.0));
                    ui.end_row();
                }
            });
        }
        None => {
            ui.label(RichText::new(tr(cx, "msg.hover_measure")).color(pal.dim));
        }
    }
    ui.separator();
    heading(ui, tr(cx, "ui.cursors"));
    let mut cmds = vec![];
    ui.horizontal(|ui| {
        for (k, name) in ["A", "B"].iter().enumerate() {
            ui.colored_label(pal.cursor[k], *name);
            ui.label(cx.s.cursors[k].map(|t| axis.label(t as f64)).unwrap_or("–".into()));
        }
        if ui.small_button(tr(cx, "ui.clear")).clicked() {
            cmds.push(Command::ClearCursors);
        }
    });
    ui.label(RichText::new(tr(cx, "ui.cursor_hint")).color(pal.dim).small());
    if let Some(m) = cx.s.cursor_measure() {
        egui::Grid::new("pair").num_columns(2).show(ui, |ui| {
            ui.label(tr(cx, "m.delta"));
            ui.label(axis.duration(m.dt.abs() as f64));
            ui.end_row();
            ui.label(tr(cx, "m.freq"));
            ui.label(fmt_freq(m.freq(hz)));
            ui.end_row();
        });
        let span = (m.b - m.a).abs().max(1);
        TableBuilder::new(ui)
            .id_salt("pair-lines")
            .striped(true)
            .column(Column::auto().at_least(70.0))
            .columns(Column::auto().at_least(54.0), 4)
            .header(18.0, |mut h| {
                for k in ["ui.line", "m.edges", "m.rising", "m.falling", "m.duty"] {
                    h.col(|ui| {
                        ui.strong(tr(cx, k));
                    });
                }
            })
            .body(|mut b| {
                for l in &m.lines {
                    b.row(18.0, |mut r| {
                        let more = if l.exact { "" } else { "≥" };
                        r.col(|ui| {
                            ui.label(&d.lines[l.line].name);
                        });
                        r.col(|ui| {
                            ui.label(format!("{more}{}", l.edges));
                        });
                        r.col(|ui| {
                            ui.label(format!("{more}{}", l.rising));
                        });
                        r.col(|ui| {
                            ui.label(format!("{more}{}", l.falling));
                        });
                        r.col(|ui| {
                            ui.label(format!("{:.1} %", l.duty(span) * 100.0));
                        });
                    });
                }
            });
    }
    // the other recordings' lines between the same cursors (each in its own ticks)
    for (of, m) in cx.s.other_measures() {
        let Some(r) = cx.s.other(of).filter(|_| of == 0 || !m.lines.is_empty()) else {
            continue;
        };
        let title: &str = if of == 0 { tr(cx, "ref.between") } else { &r.doc.title };
        ui.label(RichText::new(title).strong());
        let span = (m.b - m.a).abs().max(1);
        egui::Grid::new(("ref-pair", of))
            .num_columns(5)
            .striped(true)
            .show(ui, |ui| {
                for k in ["ui.line", "m.edges", "m.rising", "m.falling", "m.duty"] {
                    ui.strong(tr(cx, k));
                }
                ui.end_row();
                for l in &m.lines {
                    let more = if l.exact { "" } else { "≥" };
                    ui.label(r.doc.lines.get(l.line).map(|x| x.name.as_str()).unwrap_or(""));
                    ui.label(format!("{more}{}", l.edges));
                    ui.label(format!("{more}{}", l.rising));
                    ui.label(format!("{more}{}", l.falling));
                    ui.label(format!("{:.1} %", l.duty(span) * 100.0));
                    ui.end_row();
                }
            });
    }
    if let Some((a, b)) = cx.s.selection {
        ui.separator();
        heading(ui, tr(cx, "ui.selection"));
        ui.label(format!(
            "{} – {} ({})",
            axis.label(a as f64),
            axis.label(b as f64),
            axis.duration((b - a) as f64)
        ));
    }
    for c in cmds {
        cx.run(c);
    }
}

/// The other panels by their tab.
pub fn panel(ui: &mut egui::Ui, cx: &mut Ctx, tab: &Tab) {
    match tab {
        Tab::Markers => markers(ui, cx),
        Tab::Channels => crate::chantab::channels(ui, cx),
        Tab::Buses => crate::chantab::buses(ui, cx),
        Tab::Search => search(ui, cx),
        Tab::Jobs => jobs(ui, cx),
        Tab::Recording => recording(ui, cx),
        Tab::Run => run(ui, cx),
        Tab::Decode => decode(ui, cx),
        Tab::Keys => keys(ui, cx),
        Tab::Capture => crate::capture::show(ui, cx),
        Tab::Perf => perf(ui, cx),
        Tab::Measure => measure(ui, cx),
        Tab::Compare => compare(ui, cx),
        Tab::Stats => crate::tools::stats(ui, cx),
        Tab::Periods => crate::tools::periods(ui, cx),
        Tab::Pattern => crate::tools::pattern(ui, cx),
        Tab::Delays => crate::tools::delays(ui, cx),
        Tab::Spectrum => crate::tools::spectrum(ui, cx),
        Tab::Xy => crate::tools::xy(ui, cx),
        Tab::Persist => crate::tools::persist(ui, cx),
        Tab::Auto => crate::auto::show(ui, cx),
        Tab::Summary => crate::summary::show(ui, cx),
        Tab::Terminal(x) => crate::steer::terminal(ui, cx, *x),
        Tab::AnalysisSettings => crate::steer::analyzed(ui, cx),
        Tab::Tools => tools_list(ui, cx),
        Tab::Detail => crate::detail::show(ui, cx),
        Tab::Drafts => crate::steer::drafts(ui, cx),
        Tab::Wave(_) | Tab::List(_) => {}
    }
}

/// What the compare panel keeps while it is typed.
#[derive(Clone, Debug, Default)]
pub struct CompareForm {
    pub path: String,
    /// the offset typed, seconds (None: the reference's as it is)
    pub offset: Option<f64>,
    pub main_marker: Option<wireskein_view::markers::MarkerId>,
    pub ref_marker: Option<wireskein_view::markers::MarkerId>,
    /// the differences' tolerance typed, seconds (None: the session's as it is)
    pub tol: Option<f64>,
}

/// A second recording beside the main one: open it, see how it is aligned, align it another way.
fn compare(ui: &mut egui::Ui, cx: &mut Ctx) {
    let lang = cx.s.lang;
    let t = |k: &'static str| wireskein_view::text::tr(k, lang);
    use wireskein_view::compare::AlignBy;
    let pal = cx.u.pal;
    let mut cmds = vec![];
    ui.label(RichText::new(t("ref.hint")).color(pal.dim).small());
    ui.horizontal(|ui| {
        let f = &mut cx.t.compare;
        let w = (ui.available_width() - if cx.u.dialogs { 130.0 } else { 60.0 }).clamp(80.0, 420.0);
        let r = ui.add(egui::TextEdit::singleline(&mut f.path).desired_width(w));
        read_as(ui, &r, t("a11y.compare_path"));
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if cx.u.dialogs
            && ui.button(t("ui.browse")).clicked()
            && let Some(p) = rfd::FileDialog::new()
                .add_filter("WireSkein", &["wireskein", "sr", "vcd", "csv", "isf", "trc", "bin"])
                .pick_file()
        {
            cx.t.compare.path = p.to_string_lossy().into();
            cmds.push(Command::OpenReference {
                path: cx.t.compare.path.clone(),
            });
        }
        if (ui.button(t("ref.open")).clicked() || enter) && !cx.t.compare.path.trim().is_empty() {
            cmds.push(Command::OpenReference {
                path: cx.t.compare.path.trim().into(),
            });
        }
    });
    let Some(r) = cx.s.reference.as_ref() else {
        ui.label(RichText::new(t("ref.none")).color(pal.dim));
        for c in cmds {
            cx.run(c);
        }
        return;
    };
    let hz = cx.s.doc.as_ref().map(|d| d.tick_hz).unwrap_or(r.doc.tick_hz);
    let axis = wireskein_view::time::TimeAxis::new(hz);
    ui.separator();
    ui.horizontal(|ui| {
        ui.strong(&r.doc.title);
        if ui.small_button(t("ref.close")).clicked() {
            cmds.push(Command::CloseReference);
        }
    });
    let sign = if r.offset < 0.0 { "−" } else { "+" };
    // how it is aligned, and on the same row (short, the panel no taller) its math and threshold lines: its own
    // file's, else the main recording's
    ui.horizontal_wrapped(|ui| {
        ui.label(format!(
            "{} · {sign}{} · ×{:.6}",
            t(r.by.text_key()),
            axis.duration(r.offset.abs()),
            r.scale
        ));
        let mut own = r.math_own;
        if ui
            .checkbox(&mut own, format!("{} ({})", t("ref.math_own_short"), r.own_math.len()))
            .on_hover_text(t("ref.math_own"))
            .changed()
        {
            cmds.push(Command::SetReferenceMath { own });
        }
        // its threshold lines: its own file's, else the main recording's thresholds
        let mut own = r.derived_own;
        if ui
            .checkbox(
                &mut own,
                format!("{} ({})", t("ref.derived_own_short"), r.own_derived.len()),
            )
            .on_hover_text(t("ref.derived_own"))
            .changed()
        {
            cmds.push(Command::SetReferenceDerived { own });
        }
    });
    heading(ui, t("ref.align"));
    ui.horizontal_wrapped(|ui| {
        for (by, key) in [
            (AlignBy::Auto, "ref.auto"),
            (AlignBy::File, "ref.by_file"),
            (AlignBy::Clock, "ref.by_clock"),
            (AlignBy::Wall, "ref.by_wall"),
        ] {
            if ui.selectable_label(r.by == by, t(key)).clicked() {
                cmds.push(Command::AlignReference(by));
            }
        }
    });
    // by hand: where its tick 0 falls, in seconds; nudged by a tenth of the view
    let f = &mut cx.t.compare;
    let mut secs = f.offset.unwrap_or(r.offset / hz);
    ui.horizontal(|ui| {
        ui.label(t("ref.offset"));
        let resp = ui.add(egui::DragValue::new(&mut secs).speed(1e-6).max_decimals(9));
        if resp.changed() {
            cx.t.compare.offset = Some(secs);
        }
        if resp.lost_focus() || resp.drag_stopped() {
            cmds.push(Command::AlignReference(AlignBy::Offset { seconds: secs }));
            cx.t.compare.offset = None;
        }
    });
    let step = cx.s.view().vp.span() / 10.0 / hz;
    ui.horizontal(|ui| {
        ui.label(t("ref.nudge"));
        for (k, d) in [("◀◀", -10.0), ("◀", -1.0), ("▶", 1.0), ("▶▶", 10.0)] {
            if ui.small_button(k).clicked() {
                cmds.push(Command::ShiftReference {
                    seconds: d * step / 10.0,
                });
            }
        }
        // what was found or set kept in its file
        let new = r.by != AlignBy::File;
        if ui
            .add_enabled(new, egui::Button::new(t("ref.save")))
            .on_hover_text(t("ref.save_hint"))
            .clicked()
        {
            cmds.push(Command::SaveReferenceAlignment);
        }
    });
    // by a marker in each on the same event
    let main_marks: Vec<(wireskein_view::markers::MarkerId, String)> =
        cx.s.doc
            .as_ref()
            .map(|d| d.markers.iter().map(|m| (m.id, m.name.clone())).collect())
            .unwrap_or_default();
    let ref_marks: Vec<(wireskein_view::markers::MarkerId, String)> =
        r.doc.markers.iter().map(|m| (m.id, m.name.clone())).collect();
    ui.horizontal_wrapped(|ui| {
        let f = &mut cx.t.compare;
        let name = |v: &[(wireskein_view::markers::MarkerId, String)],
                    id: Option<wireskein_view::markers::MarkerId>| {
            id.and_then(|i| v.iter().find(|m| m.0 == i))
                .map(|m| m.1.clone())
                .unwrap_or("–".into())
        };
        ui.label(t("ref.main_marker"));
        egui::ComboBox::from_id_salt("ref-main-marker")
            .selected_text(name(&main_marks, f.main_marker))
            .show_ui(ui, |ui| {
                for (id, n) in &main_marks {
                    ui.selectable_value(&mut f.main_marker, Some(*id), n);
                }
            });
        ui.label(t("ref.ref_marker"));
        egui::ComboBox::from_id_salt("ref-ref-marker")
            .selected_text(name(&ref_marks, f.ref_marker))
            .show_ui(ui, |ui| {
                for (id, n) in &ref_marks {
                    ui.selectable_value(&mut f.ref_marker, Some(*id), n);
                }
            });
        if let (Some(a), Some(b)) = (f.main_marker, f.ref_marker)
            && ui.button(t("ref.align")).clicked()
        {
            cmds.push(Command::AlignReference(AlignBy::Markers { main: a, reference: b }));
        }
    });
    differences(ui, cx, &mut cmds);
    for c in cmds {
        cx.run(c);
    }
}

/// The differences of the main recording and the reference: the tolerance, how many, a step to the next or the
/// previous, and the list (a click shows one).
fn differences(ui: &mut egui::Ui, cx: &mut Ctx, cmds: &mut Vec<Command>) {
    let lang = cx.s.lang;
    let t = |k: &'static str| wireskein_view::text::tr(k, lang);
    let pal = cx.u.pal;
    let (Some(main), Some(r)) = (cx.s.doc.as_ref(), cx.s.reference.as_ref()) else {
        return;
    };
    let def = wireskein_view::compare::default_tolerance_s(main, &r.doc);
    heading(ui, t("ref.diffs"));
    ui.label(RichText::new(t("ref.diff_hint")).color(pal.dim).small());
    let set = cx.s.diff_tolerance_s;
    ui.horizontal(|ui| {
        ui.label(t("ref.diff_tol"));
        let mut v = cx.t.compare.tol.unwrap_or(set.unwrap_or(def));
        let resp = ui.add(
            egui::DragValue::new(&mut v)
                .speed(1e-7)
                .max_decimals(9)
                .range(0.0..=f64::MAX),
        );
        if resp.changed() {
            cx.t.compare.tol = Some(v);
        }
        if (resp.lost_focus() || resp.drag_stopped())
            && let Some(v) = cx.t.compare.tol.take()
        {
            cmds.push(Command::SetDiffTolerance { seconds: Some(v) });
        }
        if set.is_some() && ui.small_button(t("ref.diff_default")).clicked() {
            cmds.push(Command::SetDiffTolerance { seconds: None });
        }
    });
    // the lines compared: each of the main one's with a line of the reference (by default the one of its name)
    let pairs = cx.s.diff_pairs();
    let ref_lines: Vec<String> = r.doc.lines.iter().map(|l| l.name.clone()).collect();
    egui::CollapsingHeader::new(t("ref.pairs"))
        .id_salt("ref-pairs")
        .show(ui, |ui| {
            ui.label(RichText::new(t("ref.pairs_hint")).color(pal.dim).small());
            egui::Grid::new("ref-pairs-grid").num_columns(2).show(ui, |ui| {
                for p in &pairs {
                    ui.label(cx.s.compared_name(&p.main, false));
                    let shown = match (&p.reference, p.by_name) {
                        (Some(x), true) => format!("{} ({})", cx.s.compared_name(x, true), t("ref.pair_by_name")),
                        (Some(x), false) => cx.s.compared_name(x, true),
                        (None, _) => t("ref.pair_none").to_string(),
                    };
                    egui::ComboBox::from_id_salt(("ref-pair", &p.main))
                        .selected_text(shown)
                        .show_ui(ui, |ui| {
                            if ui.selectable_label(p.reference.is_none(), t("ref.pair_none")).clicked() {
                                cmds.push(Command::SetDiffPair {
                                    main: p.main.clone(),
                                    reference: None,
                                });
                            }
                            for x in &ref_lines {
                                let on = p.reference.as_ref() == Some(x);
                                if ui.selectable_label(on, cx.s.compared_name(x, true)).clicked() {
                                    cmds.push(Command::SetDiffPair {
                                        main: p.main.clone(),
                                        reference: Some(x.clone()),
                                    });
                                }
                            }
                        });
                    ui.end_row();
                }
            });
            if !cx.s.diff_pairs.is_empty() && ui.small_button(t("ref.pairs_reset")).clicked() {
                cmds.push(Command::ResetDiffPairs);
            }
        });
    let axis = cx.s.axis();
    let Some(d) = cx.s.differences.as_ref() else {
        ui.label(RichText::new(t("ref.diff_finding")).color(pal.dim));
        let p =
            cx.s.jobs()
                .into_iter()
                .find(|j| j.kind == wireskein_view::job::JobKind::Compare)
                .map(|j| j.progress)
                .unwrap_or(0.0);
        ui.add(egui::ProgressBar::new(p as f32).animate(true));
        return;
    };
    let why = if d.lines.is_empty() {
        Some("ref.no_common")
    } else if d.span.is_none() {
        Some("ref.no_overlap")
    } else if d.items.is_empty() {
        Some("ref.no_diffs")
    } else {
        None
    };
    if let Some(k) = why {
        ui.label(RichText::new(t(k)).color(pal.dim));
        return;
    }
    ui.horizontal(|ui| {
        let n = d.items.len();
        let at = cx.s.difference.map(|i| format!("{} / ", i + 1)).unwrap_or_default();
        ui.label(RichText::new(format!("{at}{n}")).color(pal.alert).strong());
        if d.truncated {
            ui.label(RichText::new(t("ref.diffs_more")).color(pal.dim).small());
        }
        if ui.small_button(t("ref.prev_diff")).clicked() {
            cmds.push(Command::PrevDifference);
        }
        if ui.small_button(t("ref.next_diff")).clicked() {
            cmds.push(Command::NextDifference);
        }
    });
    let shown = cx.s.difference;
    let row_h = ui.text_style_height(&egui::TextStyle::Body);
    egui::ScrollArea::vertical()
        .id_salt("ref-diffs")
        .max_height(180.0)
        .show_rows(ui, row_h, d.items.len(), |ui, rows| {
            for i in rows {
                let x = &d.items[i];
                let text = format!(
                    "{}  {}  ({})",
                    cx.s.difference_name(x),
                    axis.label(x.t0 as f64),
                    axis.duration((x.t1 - x.t0) as f64)
                );
                if ui.selectable_label(shown == Some(i), text).clicked() {
                    cmds.push(Command::ShowDifference(i));
                }
            }
        });
}

fn markers(ui: &mut egui::Ui, cx: &mut Ctx) {
    use wireskein_view::command::UiAction;
    use wireskein_view::range::RangeFrom;
    let Some(d) = cx.s.doc.as_ref() else {
        ui.label(tr(cx, "doc.none"));
        return;
    };
    let pal = cx.u.pal;
    let axis = cx.s.axis();
    let label = |id: &str| {
        wireskein_view::command::info(id)
            .map(|c| c.label(cx.s.lang).to_string())
            .unwrap_or_default()
    };
    let mut cmds = vec![];
    let ranged = cx.s.selection.is_some_and(|(a, b)| a != b);
    ui.horizontal_wrapped(|ui| {
        if ui.button(tr(cx, "ui.add_marker")).clicked() {
            cmds.push(Command::AddMarker { t: None, name: None });
        }
        if let Some((t0, t1)) = cx.s.selection.filter(|_| ranged)
            && ui.button(tr(cx, "ui.span_marker")).clicked()
        {
            cmds.push(Command::AddSpanMarker { t0, t1, name: None });
        }
        let mut snap = cx.s.snap;
        if ui.checkbox(&mut snap, tr(cx, "ui.snap")).changed() {
            cmds.push(Command::SetSnap(snap));
        }
        // out of the way without removing any; said on the line of results with their count
        let mut all = cx.s.markers_hidden;
        if ui.checkbox(&mut all, tr(cx, "mk.hide_all")).changed() {
            cmds.push(Command::HideMarkers(all));
        }
        if ui
            .add_enabled(!d.markers.is_empty(), egui::Button::new(label("export.by_markers")))
            .clicked()
        {
            cmds.push(Command::Ui(UiAction::ExportByMarkers));
        }
        let dirty = d.markers.dirty;
        if ui
            .add_enabled(dirty, egui::Button::new(tr(cx, "ui.keep_markers")))
            .on_hover_text(tr(cx, "ui.keep_markers_tip"))
            .clicked()
        {
            cmds.push(Command::SaveMarkers);
        }
        // how they are used: said under the pointer, and opened by a press (not a line over the table always)
        let id = egui::Id::unique("markers-help");
        let mut open = ui.data(|d| d.get_temp::<bool>(id)).unwrap_or(false);
        let r = ui.selectable_label(open, "?").on_hover_text(tr(cx, "ui.marker_hint"));
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, open, tr(cx, "mk.help")));
        if r.clicked() {
            open = !open;
            ui.data_mut(|d| d.insert_temp(id, open));
        }
        if open {
            ui.end_row();
            ui.label(RichText::new(tr(cx, "ui.marker_hint")).color(pal.dim).small());
        }
    });
    ui.separator();
    // the table: name, time, length (a point's reaches to the next marker), note, and what a row does in the
    // order of use (docs/design.md §6.1): go there (its time), select, narrow, analyze, save as, a new tab, hide
    let rows = cx.s.marker_rows();
    let colors: Vec<_> = d.markers.iter().map(|m| (m.id, m.color)).collect();
    let shift = ui.input(|i| i.modifiers.shift);
    egui::ScrollArea::horizontal().id_salt("markers-table").show(ui, |ui| {
        egui::Grid::new("markers-grid")
            .num_columns(6)
            .striped(true)
            .spacing([10.0, 4.0])
            .show(ui, |ui| {
                ui.label("");
                for k in ["mk.name", "mk.at", "mk.length", "mk.note"] {
                    ui.label(RichText::new(tr(cx, k)).color(pal.dim).small());
                }
                ui.label("");
                ui.end_row();
                for m in &rows {
                    // (each a cell of the grid: no scope around the row)
                    {
                        let color = colors.iter().find(|c| c.0 == m.id).and_then(|c| c.1);
                        let mut c = color.map(rgba).unwrap_or(pal.marker);
                        if ui.color_edit_button_srgba(&mut c).changed() {
                            cmds.push(Command::SetMarkerColor {
                                id: m.id,
                                color: Some(to_rgba(c)),
                            });
                        }
                        let mut name = m.name.clone();
                        // (a cell of a grid gives a field no width of its own)
                        let h = ui.spacing().interact_size.y;
                        let r = ui.add_sized([130.0, h], egui::TextEdit::singleline(&mut name));
                        read_as(ui, &r, format!("{} {}", tr(cx, "mk.name"), m.name));
                        if r.changed() {
                            cmds.push(Command::RenameMarker { id: m.id, name });
                        }
                        ui.horizontal(|ui| {
                            let at = RichText::new(&m.at).monospace();
                            let at = if m.chosen { at.strong() } else { at };
                            if ui
                                .add_enabled(!m.outside, egui::Link::new(at))
                                .on_hover_text(tr(cx, "ui.jump"))
                                .clicked()
                            {
                                cmds.push(Command::JumpMarker(m.id));
                            }
                            if let Some(l) = &m.line_name {
                                ui.label(RichText::new(l).color(pal.dim).small());
                            }
                            // said in words, not by a look alone
                            for (on, k) in [(m.hidden, "mk.hidden"), (m.outside, "mk.outside")] {
                                if on {
                                    ui.label(RichText::new(tr(cx, k)).color(pal.dim).small());
                                }
                            }
                        });
                        let len = RichText::new(&m.length).monospace();
                        if m.span {
                            ui.label(len);
                        } else {
                            ui.label(len.color(pal.dim)).on_hover_text(tr(cx, "mk.to_next"));
                        }
                        let mut note = m.note.clone();
                        let r = ui.add_sized(
                            [200.0, h],
                            egui::TextEdit::singleline(&mut note).hint_text(tr(cx, "ui.note")),
                        );
                        read_as(ui, &r, format!("{} {}", tr(cx, "mk.note"), m.name));
                        if r.changed() {
                            cmds.push(Command::SetMarkerNote { id: m.id, note });
                        }
                        ui.horizontal(|ui| {
                            let some = m.end > m.t;
                            let named = |ui: &mut egui::Ui, on: bool, k: &str| {
                                let r = ui.add_enabled(on, egui::Button::new(tr(cx, k)).small());
                                read_as(ui, &r, format!("{} {}", tr(cx, k), m.name));
                                r
                            };
                            if named(ui, some && !m.outside, "mk.select")
                                .on_hover_text(tr(cx, "mk.select_tip"))
                                .clicked()
                            {
                                cmds.push(Command::SelectFrom(if shift {
                                    RangeFrom::To(m.id)
                                } else {
                                    RangeFrom::Marker(m.id)
                                }));
                            }
                            if named(ui, some, "mk.narrow").clicked() {
                                cmds.push(Command::Narrow(RangeFrom::Marker(m.id)));
                            }
                            if named(ui, some && !m.outside, "mk.analyze").clicked() {
                                cmds.push(Command::AnalyzeRange {
                                    range: Some((m.t, m.end)),
                                });
                            }
                            if named(ui, some && !m.outside, "mk.save").clicked() {
                                cmds.push(Command::SelectFrom(RangeFrom::Marker(m.id)));
                                cmds.push(Command::Ui(UiAction::ExportRange));
                            }
                            if named(ui, some, "mk.tab").clicked() {
                                cmds.push(Command::OpenRangeTab(RangeFrom::Marker(m.id)));
                            }
                            if named(ui, true, if m.hidden { "mk.show" } else { "mk.hide" }).clicked() {
                                cmds.push(Command::HideMarker {
                                    id: m.id,
                                    hidden: !m.hidden,
                                });
                            }
                            if ui
                                .selectable_label(m.zero, "t=0")
                                .on_hover_text(tr(cx, "tb.marker"))
                                .clicked()
                            {
                                cmds.push(Command::SetTimeBase(if m.zero {
                                    TimeBase::Start
                                } else {
                                    TimeBase::Marker(m.id)
                                }));
                            }
                            if ui.small_button("→").on_hover_text(tr(cx, "ui.snap_now")).clicked() {
                                cmds.push(Command::SnapMarker { id: m.id, line: None });
                            }
                            if ui.small_button("⊠").on_hover_text(tr(cx, "ui.remove")).clicked() {
                                cmds.push(Command::RemoveMarker(m.id));
                            }
                        });
                    }
                    ui.end_row();
                }
            });
    });
    ui.separator();
    // the callouts over the waves: where each points (a tick or a range), its colour, its text to change, gone
    let sel = cx.s.selection;
    ui.horizontal_wrapped(|ui| {
        ui.label(RichText::new(tr(cx, "ui.callouts")).strong());
        if ui.button(tr(cx, "ui.add_callout")).clicked() {
            cmds.push(Command::AddCallout {
                t: None,
                line: None,
                text: String::new(),
                range: None,
            });
        }
        if let Some(r) = sel
            && ui.button(tr(cx, "ui.callout_range")).clicked()
        {
            cmds.push(Command::AddCallout {
                t: None,
                line: None,
                text: String::new(),
                range: Some(r),
            });
        }
    });
    ui.label(RichText::new(tr(cx, "ui.callouts_hint")).color(cx.u.pal.dim).small());
    let cs: Vec<_> = d.callouts.iter().cloned().collect();
    for c in cs {
        ui.push_id(("callout", c.id.0), |ui| {
            ui.horizontal_wrapped(|ui| {
                let mut col = c.color.map(rgba).unwrap_or(cx.u.pal.accent);
                let r = ui.color_edit_button_srgba(&mut col);
                read_as(ui, &r, tr(cx, "ui.callout_color"));
                if r.changed() {
                    cmds.push(Command::SetCalloutColor {
                        id: c.id,
                        color: Some(to_rgba(col)),
                    });
                }
                let when = match c.end {
                    Some(e) => format!("{} – {}", axis.label(c.t as f64), axis.label(e as f64)),
                    None => axis.label(c.t as f64),
                };
                if ui.link(when).on_hover_text(tr(cx, "ui.jump")).clicked() {
                    cmds.push(Command::CenterOn { t: c.tip_t() });
                }
                let line = match &c.line {
                    Some(l) => cx.s.layout.full_name(l, cx.s.lang),
                    None => tr(cx, "ui.callout_axis").to_string(),
                };
                ui.label(RichText::new(line).color(cx.u.pal.dim));
                match (c.end, sel) {
                    (None, Some(r)) => {
                        if ui
                            .small_button("⟷")
                            .on_hover_text(tr(cx, "ui.callout_to_range"))
                            .clicked()
                        {
                            cmds.push(Command::SetCalloutRange {
                                id: c.id,
                                range: Some(r),
                            });
                        }
                    }
                    (Some(_), _)
                        if ui
                            .small_button("↓")
                            .on_hover_text(tr(cx, "ui.callout_to_tick"))
                            .clicked() =>
                    {
                        cmds.push(Command::SetCalloutRange { id: c.id, range: None });
                    }
                    _ => {}
                }
                if !cx.s.picked.is_empty()
                    && ui
                        .small_button("↗")
                        .on_hover_text(tr(cx, "ui.callout_arrows"))
                        .clicked()
                {
                    cmds.push(Command::AddCalloutArrows(c.id));
                }
                if c.size.is_some() && ui.small_button("▭").on_hover_text(tr(cx, "ui.callout_fit")).clicked() {
                    cmds.push(Command::ResizeCallout { id: c.id, size: None });
                }
                if ui.small_button("⊠").on_hover_text(tr(cx, "ui.remove")).clicked() {
                    cmds.push(Command::RemoveCallout(c.id));
                }
            });
            // its other arrows: where each points, taken away
            for (k, m) in c.more.iter().enumerate() {
                ui.horizontal_wrapped(|ui| {
                    ui.add_space(16.0);
                    // its colour (the callout's until one is chosen)
                    let mut mc = m.color.or(c.color).map(rgba).unwrap_or(cx.u.pal.accent);
                    let r = ui.color_edit_button_srgba(&mut mc);
                    read_as(ui, &r, tr(cx, "ui.callout_arrow_color"));
                    if r.changed() {
                        cmds.push(Command::SetCalloutArrowColor {
                            id: c.id,
                            k,
                            color: Some(to_rgba(mc)),
                        });
                    }
                    let when = match m.end {
                        Some(e) => format!("↗ {} – {}", axis.label(m.t as f64), axis.label(e as f64)),
                        None => format!("↗ {}", axis.label(m.t as f64)),
                    };
                    if ui.link(when).on_hover_text(tr(cx, "ui.jump")).clicked() {
                        cmds.push(Command::CenterOn { t: m.tip_t() });
                    }
                    let line = match &m.line {
                        Some(l) => cx.s.layout.full_name(l, cx.s.lang),
                        None => tr(cx, "ui.callout_axis").to_string(),
                    };
                    ui.label(RichText::new(line).color(cx.u.pal.dim));
                    if m.color.is_some()
                        && ui
                            .small_button("◌")
                            .on_hover_text(tr(cx, "ui.callout_arrow_color_off"))
                            .clicked()
                    {
                        cmds.push(Command::SetCalloutArrowColor {
                            id: c.id,
                            k,
                            color: None,
                        });
                    }
                    if ui.small_button("⊠").on_hover_text(tr(cx, "ui.remove")).clicked() {
                        cmds.push(Command::RemoveCalloutArrow { id: c.id, k });
                    }
                });
            }
            let mut text = c.text.clone();
            if ui
                .add(
                    egui::TextEdit::multiline(&mut text)
                        .desired_rows(1)
                        .desired_width(f32::INFINITY),
                )
                .changed()
            {
                cmds.push(Command::SetCalloutText { id: c.id, text });
            }
        });
    }
    for c in cmds {
        cx.run(c);
    }
}

/// "Channels": a row for each, in the waveform's order - shown or not, its colour, its name with the role found -
/// dragged by its handle to its place; a click chooses it (its details: its name, colour, scale), Ctrl+click several,
/// moved, grouped or read as a bus together. Under them how the decoded values are shown.
/// What the channels' table has no column for, under it: the value lanes made of several lines (their radix),
/// the groups (folded or not), a math line added.
pub(crate) fn channels_more(ui: &mut egui::Ui, cx: &mut Ctx) {
    if cx.s.doc.is_none() {
        return;
    }
    let mut cmds = vec![];
    let layout = cx.s.layout.clone();
    for b in &layout.buses {
        ui.horizontal(|ui| {
            ui.add(egui::Label::new(format!("▣ {} [{}]", b.name, b.lines.join(" "))).truncate());
            let r = egui::ComboBox::from_id_salt(("bus-radix", b.id.0))
                .selected_text(tr(cx, b.radix.text_key()))
                .width(60.0)
                .show_ui(ui, |ui| {
                    for r in Radix::ALL {
                        if ui.selectable_label(b.radix == r, tr(cx, r.text_key())).clicked() {
                            cmds.push(Command::SetBusRadix { id: b.id, radix: r });
                        }
                    }
                });
            read_as(ui, &r.response, tr(cx, "ui.radix"));
            if ui.small_button("×").on_hover_text(tr(cx, "ui.remove")).clicked() {
                cmds.push(Command::RemoveBus(b.id));
            }
        });
    }
    // a math line added: its name (empty: M1, M2, ...) and expression; the fields emptied once it is made
    let (nid, eid) = (egui::Id::unique("math-new-name"), egui::Id::unique("math-new-expr"));
    let mut add_math = None;
    if layout.channels.iter().any(|c| c.analog) {
        ui.horizontal_wrapped(|ui| {
            ui.label(tr(cx, "ui.math")).on_hover_text(tr(cx, "ui.math_hint"));
            let mut name: String = ui.data(|d| d.get_temp(nid)).unwrap_or_default();
            let mut expr: String = ui.data(|d| d.get_temp(eid)).unwrap_or_default();
            let r = ui.add(
                egui::TextEdit::singleline(&mut name)
                    .hint_text(tr(cx, "ui.math_name"))
                    .desired_width(56.0),
            );
            read_as(ui, &r, format!("{}: {}", tr(cx, "ui.math"), tr(cx, "ui.math_name")));
            if r.changed() {
                ui.data_mut(|d| d.insert_temp(nid, name.clone()));
            }
            ui.label("=");
            let r = ui
                .add(
                    egui::TextEdit::singleline(&mut expr)
                        .hint_text("A0 - A1")
                        .desired_width(150.0),
                )
                .on_hover_text(tr(cx, "ui.math_hint"));
            read_as(ui, &r, tr(cx, "ui.math"));
            if r.changed() {
                ui.data_mut(|d| d.insert_temp(eid, expr.clone()));
            }
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if (ui.button(tr(cx, "ui.math_add")).clicked() || enter) && !expr.trim().is_empty() {
                add_math = Some(Command::SetMath {
                    name: Some(name).filter(|n| !n.trim().is_empty()),
                    expr,
                });
            }
        });
    }
    if let Some(c) = add_math
        && cx.run(c)
    {
        ui.data_mut(|d| {
            d.remove::<String>(nid);
            d.remove::<String>(eid);
        });
    }
    for g in &layout.groups {
        ui.horizontal(|ui| {
            ui.label(format!("▤ {} ({})", g.name, g.members.join(" ")));
            let mut folded = g.collapsed;
            if ui.checkbox(&mut folded, tr(cx, "ui.folded")).changed() {
                cmds.push(Command::CollapseGroup {
                    id: g.id,
                    collapsed: folded,
                });
            }
            if ui.small_button("×").clicked() {
                cmds.push(Command::RemoveGroup(g.id));
            }
        });
    }
    for c in cmds {
        cx.run(c);
    }
}

/// A field typed and sent when it is left: `cur` its value as it is, `hint` what an empty one means. What was typed,
/// once it is left with something else in it.
fn typed(ui: &mut egui::Ui, id: egui::Id, name: &str, cur: &str, hint: &str, tip: &str) -> Option<String> {
    let mut out = None;
    ui.label(RichText::new(name).weak()).on_hover_text(tip);
    let mut text: String = ui.data(|d| d.get_temp(id)).unwrap_or_else(|| cur.to_string());
    let r = ui
        .add(
            egui::TextEdit::singleline(&mut text)
                .hint_text(hint)
                .desired_width(130.0),
        )
        .on_hover_text(tip);
    read_as(ui, &r, name);
    if r.changed() {
        ui.data_mut(|d| d.insert_temp(id, text.clone()));
    }
    if r.lost_focus() {
        ui.data_mut(|d| d.remove::<String>(id));
        if text.trim() != cur {
            out = Some(text);
        }
    }
    ui.end_row();
    out
}

/// How a channel is drawn and read, field by field (its details): its lane's height, the glitch filter or the
/// vertical scale, an analog line's probe, offset and unit, a math line's expression, the threshold that makes a
/// digital line.
pub(crate) fn channel_fields(ui: &mut egui::Ui, cx: &mut Ctx, k: &str) {
    let layout = cx.s.layout.clone();
    let Some(c) = layout.style(k) else { return };
    let mut cmds = vec![];
    let key = k.to_string();
    let id = |what: &str| egui::Id::unique(("field", what, k));
    egui::Grid::new(("fields", k)).num_columns(2).show(ui, |ui| {
        ui.label(RichText::new(tr(cx, "ui.height")).weak());
        let mut h = c.height;
        let r = ui.add(egui::DragValue::new(&mut h).range(8.0..=600.0).suffix(" px"));
        read_as(ui, &r, tr(cx, "ui.height"));
        if r.changed() {
            cmds.push(Command::SetChannelHeight {
                key: key.clone(),
                height: h,
            });
        }
        ui.end_row();
        if !c.analog {
            let cur = c.glitch_s.map(wireskein_view::time::fmt_time).unwrap_or_default();
            let (name, tip) = (tr(cx, "ui.glitch"), tr(cx, "ui.glitch_hint"));
            if let Some(width) = typed(ui, id("glitch"), name, &cur, "50ns", tip) {
                cmds.push(Command::SetGlitchFilter {
                    key: key.clone(),
                    width,
                });
            }
        } else {
            let cur = c.range.map(wireskein_view::layout::range_text).unwrap_or_default();
            if let Some(range) = typed(
                ui,
                id("range"),
                tr(cx, "ui.analog_range"),
                &cur,
                tr(cx, "ui.analog_range_short"),
                tr(cx, "ui.analog_range_hint"),
            ) {
                cmds.push(Command::SetAnalogRange {
                    key: key.clone(),
                    range,
                });
            }
            ui.label("");
            if ui
                .button(tr(cx, "ui.analog_fit"))
                .on_hover_text(tr(cx, "ui.analog_fit_hint"))
                .clicked()
            {
                cmds.push(Command::FitAnalog { key: key.clone() });
            }
            ui.end_row();
            // the probe's attenuation, an offset and the unit
            for (what, cur, hint, name, tip) in [
                (
                    "probe",
                    c.probe.map(|v| format!("×{v}")),
                    "×1",
                    "ui.analog_probe",
                    "ui.analog_probe_hint",
                ),
                (
                    "offset",
                    c.offset.map(|v| format!("{v:+}")),
                    "0",
                    "ui.analog_offset",
                    "ui.analog_offset_hint",
                ),
                ("unit", c.unit.clone(), "V", "ui.analog_unit", "ui.analog_unit_hint"),
            ] {
                let cur = cur.unwrap_or_default();
                if let Some(text) = typed(ui, id(what), tr(cx, name), &cur, hint, tr(cx, tip)) {
                    let key = key.clone();
                    cmds.push(match what {
                        "probe" => Command::SetAnalogProbe { key, probe: text },
                        "offset" => Command::SetAnalogOffset { key, offset: text },
                        _ => Command::SetAnalogUnit { key, unit: text },
                    });
                }
            }
        }
        // a math line: its expression (empty: let go)
        if let Some(m) = layout.math.iter().find(|m| m.name == k)
            && let Some(expr) = typed(
                ui,
                id("math"),
                tr(cx, "ui.math"),
                &m.expr,
                "A0 - A1",
                tr(cx, "ui.math_hint"),
            )
        {
            cmds.push(Command::SetMath {
                name: Some(key.clone()),
                expr,
            });
        }
        // a digital line made by a threshold: from an analog line (its line named as it is by default), or the line
        // made itself (the analog line it is from said)
        let made = layout.derived.iter().find(|x| x.name == k);
        let own = wireskein_view::derived::Derived::default_name(k);
        let def = if c.analog {
            layout.derived.iter().find(|x| x.name == own && x.from == k)
        } else {
            made
        };
        if c.analog || made.is_some() {
            let cur = def.map(|x| x.threshold_text()).unwrap_or_default();
            let name = match made {
                Some(x) if !c.analog => format!("{} ({})", tr(cx, "ui.threshold"), x.from),
                _ => tr(cx, "ui.threshold").to_string(),
            };
            if let Some(threshold) = typed(ui, id("threshold"), &name, &cur, "1.65", tr(cx, "ui.threshold_hint")) {
                cmds.push(Command::SetDerived {
                    name: Some(def.map(|x| x.name.clone()).unwrap_or(own)),
                    from: def.map(|x| x.from.clone()).unwrap_or_else(|| key.clone()),
                    threshold,
                });
            }
        }
    });
    for c in cmds {
        cx.run(c);
    }
}

/// The buses found alone (a dock's "Buses found", the automation API's `panel=claims`): as in the results.
/// The other recordings' claims (`other_claims`): each one captured with the open one, then the compared one's.
pub(crate) fn reference_claims(ui: &mut egui::Ui, cx: &mut Ctx) {
    let all: Vec<usize> = cx.s.others().map(|(of, _)| of).collect();
    for of in all {
        ui.push_id(("other-claims", of), |ui| other_claims(ui, cx, of));
    }
}

/// Another recording's claims (its analysis, a job of its own): read only, but shown on the waveform or not.
fn other_claims(ui: &mut egui::Ui, cx: &mut Ctx, of: usize) {
    let pal = cx.u.pal;
    let Some(r) = cx.s.other(of) else { return };
    ui.separator();
    if of == 0 {
        heading(ui, &format!("{} · {}", tr(cx, "ref.claims"), r.doc.title));
    } else {
        heading(ui, &r.doc.title);
        if ui.link(tr(cx, "beside.close")).clicked() {
            cx.run(Command::CloseBeside { of });
            return;
        }
    }
    let Some(a) = r.doc.analysis.as_ref() else {
        let m = if of > 0 || cx.s.reference_analysing() {
            "ref.analysing"
        } else {
            "msg.no_analysis"
        };
        ui.label(RichText::new(tr(cx, m)).color(pal.dim));
        return;
    };
    if let Some(e) = &a.error {
        ui.colored_label(pal.fail, e);
    }
    if a.claims.is_empty() {
        ui.label(tr(cx, "msg.no_claims"));
    }
    let mut cmds = vec![];
    for (i, c) in a.claims.iter().enumerate() {
        ui.push_id(("ref-claim", i), |ui| {
            ui.horizontal(|ui| {
                let (rr, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                ui.painter()
                    .circle_filled(rr.center(), 4.5, pal.verdict(c.verdict.status()));
                ui.label(RichText::new(c.title()).strong());
                let v = match &c.verdict {
                    Verdict::Other(s) => s.clone(),
                    v => tr(cx, v.text_key()).to_string(),
                };
                ui.label(RichText::new(format!("{v} · {:.2}", c.score)).color(pal.dim));
            });
            ui.label(
                RichText::new(
                    c.layers
                        .iter()
                        .map(|l| format!("{} {}", l.name, l.len()))
                        .collect::<Vec<_>>()
                        .join(" · "),
                )
                .small(),
            );
            let mut shown = !r.layout.hidden_claims.contains(&i);
            if ui.checkbox(&mut shown, tr(cx, "ui.on_wave")).changed() {
                let hidden = !shown;
                cmds.push(match of {
                    0 => Command::HideReferenceClaim { claim: i, hidden },
                    of => Command::HideBesideClaim { of, claim: i, hidden },
                });
            }
        });
    }
    for c in cmds {
        cx.run(c);
    }
}

/// "Find": a word in what was read, its hits; the next error, edge or short pulse; a pattern of the waveform; the
/// markers (a click goes there and shows its details).
fn search(ui: &mut egui::Ui, cx: &mut Ctx) {
    let pal = cx.u.pal;
    let mut cmds = vec![];
    crate::look::title(ui, tr(cx, "side.find"));
    crate::look::section(ui, &pal, tr(cx, "find.values"));
    ui.horizontal(|ui| {
        let hint = tr(cx, "msg.search_hint");
        let r = ui.add(
            egui::TextEdit::singleline(&mut cx.t.search_text)
                .hint_text(hint)
                .desired_width((ui.available_width() - 44.0).max(80.0)),
        );
        read_as(ui, &r, tr(cx, "panel.search"));
        if std::mem::take(&mut cx.t.focus_search) {
            r.request_focus();
        }
        // the query goes when it is committed (Enter), so a word in conversion (IME) is not searched half-made
        let go = ui.button("▶").on_hover_text(tr(cx, "panel.search"));
        read_as(ui, &go, tr(cx, "panel.search"));
        if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) || go.clicked() {
            cmds.push(Command::Search(cx.t.search_text.clone()));
        }
    });
    let s = &cx.s.search;
    if !s.query.is_empty() {
        ui.horizontal(|ui| {
            ui.label(format!("{} {}", s.count, tr(cx, "ui.hits")));
            if ui.button("◀").on_hover_text(tr(cx, "ui.prev")).clicked() {
                cmds.push(Command::SearchPrev);
            }
            if ui.button("▶").on_hover_text(tr(cx, "ui.next")).clicked() {
                cmds.push(Command::SearchNext);
            }
        });
    }
    crate::look::hint(ui, &pal, tr(cx, "ui.search_help"));
    crate::look::section(ui, &pal, tr(cx, "find.jump"));
    egui::Grid::new("find-jump").num_columns(3).show(ui, |ui| {
        for (name, prev, next) in [
            ("find.error", "error.prev", "error.next"),
            ("find.edge", "edge.prev", "edge.next"),
            ("find.glitch", "glitch.prev", "glitch.next"),
        ] {
            ui.label(tr(cx, name));
            for (id, mark) in [(prev, "◀"), (next, "▶")] {
                let label = wireskein_view::command::info(id)
                    .map(|c| c.label(cx.s.lang))
                    .unwrap_or(id);
                let r = ui.button(mark).on_hover_text(label);
                read_as(ui, &r, label);
                if r.clicked()
                    && let Some(c) = cx.s.command_for(id)
                {
                    cmds.push(c);
                }
            }
            ui.end_row();
        }
    });
    crate::look::section(ui, &pal, tr(cx, "find.waves"));
    if ui.button(tr(cx, "find.pattern")).clicked() {
        cx.t.tabs_wanted.push(Tab::Pattern);
    }
    crate::look::section(ui, &pal, tr(cx, "panel.markers"));
    let axis = cx.s.axis();
    let chosen = cx.s.subject();
    let ms: Vec<_> =
        cx.s.doc
            .as_ref()
            .map(|d| d.markers.iter().cloned().collect())
            .unwrap_or_default();
    if ms.is_empty() {
        crate::look::hint(ui, &pal, tr(cx, "find.no_markers"));
    }
    for m in &ms {
        let on = chosen == wireskein_view::detail::Subject::Marker(m.id);
        let r = crate::look::Item {
            on,
            dot: Some(m.color.map(rgba).unwrap_or(pal.marker)),
            bar: true,
            name: &m.name,
            detail: &m.note,
            value: &axis.label(m.range().0 as f64),
            ..Default::default()
        }
        .show(ui, &pal);
        if r.clicked() {
            cmds.push(Command::JumpMarker(m.id));
        }
    }
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(cx.s.doc.is_some(), egui::Button::new(tr(cx, "ui.add_marker")))
            .clicked()
        {
            cmds.push(Command::AddMarker { t: None, name: None });
        }
        if ui.button(tr(cx, "find.markers")).clicked() {
            cx.t.tabs_wanted.push(Tab::Markers);
        }
    });
    for c in cmds {
        cx.run(c);
    }
}

/// "Measure": the tools by what they are for, each a line; one opens under the waveform.
fn tools_list(ui: &mut egui::Ui, cx: &mut Ctx) {
    let pal = cx.u.pal;
    crate::look::title(ui, tr(cx, "side.measure"));
    let analog = cx.s.doc.as_ref().is_some_and(|d| !d.analog.is_empty());
    let groups: [(&str, &[(Tab, &str)]); 3] = [
        (
            "tools.time",
            &[
                (Tab::Stats, "tools.stats"),
                (Tab::Periods, "tools.periods"),
                (Tab::Delays, "tools.delays"),
            ],
        ),
        ("tools.compare", &[(Tab::Compare, "tools.other")]),
        (
            "tools.analog",
            &[
                (Tab::Spectrum, "tools.spectrum"),
                (Tab::Xy, "tools.xy"),
                (Tab::Persist, "tools.persist"),
            ],
        ),
    ];
    for (head, tools) in groups {
        crate::look::section(ui, &pal, tr(cx, head));
        if head == "tools.analog" && !analog {
            crate::look::hint(ui, &pal, tr(cx, "tools.no_analog"));
            continue;
        }
        for (tab, about) in tools {
            let r = crate::look::Item {
                on: crate::shell::tools_open(cx.s).contains(tab),
                name: tr(cx, tab.text_key()),
                detail: tr(cx, about),
                ..Default::default()
            }
            .show(ui, &pal);
            if r.clicked() {
                cx.t.tabs_wanted.push(tab.clone());
            }
        }
    }
}

fn jobs(ui: &mut egui::Ui, cx: &mut Ctx) {
    let mut cmds = vec![];
    let jobs = cx.s.jobs();
    if jobs.is_empty() {
        ui.label(RichText::new(tr(cx, "ui.no_jobs")).color(cx.u.pal.dim));
    }
    for j in jobs.iter().rev().take(60) {
        ui.horizontal(|ui| {
            let (state, live) = match &j.state {
                JobState::Pending => (tr(cx, "job.pending").to_string(), true),
                JobState::Running => (tr(cx, "job.running").to_string(), true),
                JobState::Done => (tr(cx, "job.done").to_string(), false),
                JobState::Cancelled => (tr(cx, "job.cancelled").to_string(), false),
                JobState::Failed(e) => (format!("{}: {e}", tr(cx, "job.failed")), false),
            };
            ui.label(format!("{} {}", tr(cx, j.kind.text_key()), j.label));
            ui.add(
                egui::ProgressBar::new(j.progress as f32)
                    .desired_width(120.0)
                    .text(state),
            );
            if live && ui.small_button("×").on_hover_text(tr(cx, "ui.cancel")).clicked() {
                cmds.push(Command::CancelJob(j.id));
            }
        });
    }
    for c in cmds {
        cx.run(c);
    }
}

/// The recording: its kind, rate, parts, gaps and losses, its meta, its notes.
fn recording(ui: &mut egui::Ui, cx: &mut Ctx) {
    let Some(d) = cx.s.doc.as_ref() else {
        ui.label(tr(cx, "doc.none"));
        return;
    };
    let pal = cx.u.pal;
    egui::Grid::new("rec").num_columns(2).striped(true).show(ui, |ui| {
        ui.label(tr(cx, "ui.file"));
        ui.label(&d.title);
        ui.end_row();
        ui.label(tr(cx, "ui.rate"));
        ui.label(fmt_freq(d.tick_hz));
        ui.end_row();
        ui.label(tr(cx, "ui.lines"));
        ui.label(format!("{} + {}", d.lines.len(), d.analog.len()));
        ui.end_row();
        ui.label(tr(cx, "ui.changes"));
        ui.label(format!("{}", d.total_edges));
        ui.end_row();
        ui.label(tr(cx, "ui.length"));
        ui.label(cx.s.axis().duration(d.n_ticks as f64));
        ui.end_row();
        if let Some(w) = cx.s.doc.as_ref().and_then(|d| d.wall_ns()) {
            ui.label(tr(cx, "tb.wall"));
            ui.label(
                wireskein_view::time::TimeAxis::wall(1.0, w)
                    .date_label(0.0)
                    .unwrap_or_default(),
            );
            ui.end_row();
        }
    });
    if d.failed() {
        ui.colored_label(pal.fail, tr(cx, "doc.lost"));
        for l in &d.losses {
            ui.label(format!("{} {}: {}", tr(cx, "doc.loss"), l.after_part, l.reason));
        }
    }
    parts(ui, cx);
    notes(ui, cx);
}

/// The recording's parts (one chosen is opened), when there are several, and what its file says of it as it is.
pub(crate) fn parts(ui: &mut egui::Ui, cx: &mut Ctx) {
    let Some(d) = cx.s.doc.as_ref() else { return };
    let mut open = None;
    if d.parts.len() > 1 {
        crate::look::section(ui, &cx.u.pal, tr(cx, "doc.part"));
        ui.horizontal_wrapped(|ui| {
            for (i, p) in d.parts.iter().enumerate() {
                if ui.selectable_label(i == d.part, format!("{}", p.number)).clicked() && i != d.part {
                    open = Some(i);
                }
            }
        });
    }
    ui.collapsing("meta", |ui| {
        let text = serde_json::to_string_pretty(&d.meta).unwrap_or_default();
        ui.add(egui::Label::new(RichText::new(text).monospace().small()).wrap());
    });
    if let Some(i) = open {
        cx.run(Command::OpenPart(i));
    }
}

/// The recording's notes, and one added.
pub(crate) fn notes(ui: &mut egui::Ui, cx: &mut Ctx) {
    let Some(d) = cx.s.doc.as_ref() else { return };
    let pal = cx.u.pal;
    let mut cmds = vec![];
    crate::look::section(ui, &pal, tr(cx, "panel.notes"));
    // an undone note stays (notes are never removed), struck through; the withdrawals themselves not shown
    let withdrawn = wireskein_view::markers::withdrawn(&d.notes);
    for (n, gone) in d.notes.iter().zip(withdrawn) {
        if n.withdraws().is_some() {
            continue;
        }
        ui.label(RichText::new(&n.time).color(pal.dim).small());
        if gone {
            ui.label(RichText::new(&n.text).strikethrough().color(pal.dim))
                .on_hover_text(tr(cx, "notes.withdrawn"));
        } else {
            ui.label(&n.text);
        }
    }
    let hint = tr(cx, "ui.note_hint");
    ui.add(
        egui::TextEdit::multiline(&mut cx.t.note_text)
            .desired_rows(2)
            .hint_text(hint)
            .desired_width(f32::INFINITY),
    );
    if ui
        .add_enabled(
            !cx.t.note_text.trim().is_empty(),
            egui::Button::new(tr(cx, "ui.add_note")),
        )
        .clicked()
    {
        cmds.push(Command::AddNote {
            text: std::mem::take(&mut cx.t.note_text),
        });
    }
    for c in cmds {
        cx.run(c);
    }
}

/// The test run: its summary, its captures, its results (a click shows the section).
fn run(ui: &mut egui::Ui, cx: &mut Ctx) {
    let pal = cx.u.pal;
    let Some(r) = cx.s.run.clone() else {
        if cx.s.sections_recorded() {
            verdicts(ui, cx);
            return;
        }
        ui.label(RichText::new(tr(cx, "ui.no_run")).color(pal.dim));
        if ui.button(tr(cx, "ui.open_run")).clicked()
            && let Some(c) = cx.s.command_for("app.open_run")
        {
            cx.run(c);
        }
        return;
    };
    let mut cmds = vec![];
    ui.label(RichText::new(&r.dir).small());
    if let Some(e) = &r.error {
        ui.colored_label(pal.fail, format!("{}: {e}", tr(cx, "ui.run_failed")));
    } else if !r.verified {
        // verified in the background (a job): the captures can be looked at meanwhile
        ui.label(RichText::new(tr(cx, "ui.run_verifying")).color(pal.dim));
        let bar = egui::ProgressBar::new(cx.s.run_progress().unwrap_or(0.0) as f32).animate(true);
        // the expected sections judged so far, as verify goes a section at a time
        ui.add(match cx.s.run_sections_judged() {
            Some((d, n)) => bar.text(format!("{d} / {n} {}", tr(cx, "ui.run_judged"))),
            None => bar,
        });
    } else {
        ui.colored_label(pal.run(r.worst()), &r.summary);
    }
    let file = cx.s.file_name();
    ui.horizontal_wrapped(|ui| {
        for (i, c) in r.captures.iter().enumerate() {
            if ui.selectable_label(file.as_deref() == Some(c.as_str()), c).clicked() {
                cmds.push(Command::OpenRunCapture(i));
            }
        }
    });
    ui.horizontal(|ui| {
        for id in ["run.prev_ng", "run.next_ng"] {
            let name = wireskein_view::command::info(id)
                .map(|c| c.label(cx.s.lang))
                .unwrap_or(id);
            if ui.button(name).clicked()
                && let Some(c) = cx.s.command_for(id)
            {
                cmds.push(c);
            }
        }
        if ui.button(tr(cx, "ui.close_run")).clicked() {
            cmds.push(Command::CloseRun);
        }
        let mut ng = cx.s.run_ng_only;
        if ui.checkbox(&mut ng, tr(cx, "ui.ng_only")).changed() {
            cmds.push(Command::RunNgOnly(ng));
        }
    });
    // the recording's own verdicts (verify --mark) beside the run's: where they differ
    let cmp = cx.s.run_vs_recorded();
    if !cmp.is_empty() {
        let n = cmp.iter().filter(|r| r.differs()).count();
        let head = format!("{} ({} {n})", tr(cx, "run.compare"), tr(cx, "run.differ"));
        egui::CollapsingHeader::new(RichText::new(head).color(if n > 0 { pal.fail } else { pal.dim }))
            .id_salt("run-vs-recorded")
            .default_open(n > 0)
            .show(ui, |ui| {
                let only = egui::Id::unique("run-vs-recorded-only");
                let mut differ: bool = ui.data(|d| d.get_temp(only)).unwrap_or(true);
                if ui.checkbox(&mut differ, tr(cx, "run.differ_only")).changed() {
                    ui.data_mut(|d| d.insert_temp(only, differ));
                }
                let st = |s: Option<RunStatus>| s.map(|s| (tr(cx, s.text_key()), pal.run(s)));
                egui::Grid::new("run-vs-recorded-grid").striped(true).show(ui, |ui| {
                    for k in ["ui.section", "ui.check", "run.in_run", "run.in_recording"] {
                        ui.label(RichText::new(tr(cx, k)).strong());
                    }
                    ui.end_row();
                    for r in cmp.iter().filter(|r| !differ || r.differs()) {
                        // a click shows the section (the run's on this recording, else the recording's verdict)
                        if ui.link(&r.path).on_hover_text(tr(cx, "run.compare_show")).clicked() {
                            cmds.push(Command::ShowCompared { path: r.path.clone() });
                        }
                        ui.label(&r.check);
                        for (s, why) in [(r.run, &r.run_reason), (r.recorded, &r.recorded_reason)] {
                            match st(s) {
                                Some((t, c)) => {
                                    ui.colored_label(c, t).on_hover_text(why.as_str());
                                }
                                None => {
                                    ui.label(RichText::new("–").color(pal.dim));
                                }
                            }
                        }
                        ui.end_row();
                    }
                });
            });
    }
    ui.separator();
    let results = cx.s.run_results();
    TableBuilder::new(ui)
        .id_salt("run-results")
        .striped(true)
        .resizable(true)
        .sense(egui::Sense::click())
        .column(Column::auto().at_least(70.0))
        .column(Column::auto().at_least(140.0))
        .column(Column::auto().at_least(70.0))
        .column(Column::remainder())
        .header(18.0, |mut h| {
            for c in [
                RunColumn::Status,
                RunColumn::Section,
                RunColumn::Check,
                RunColumn::Reason,
            ] {
                h.col(|ui| sort_head(ui, cx, c, &mut cmds));
            }
        })
        .body(|b| {
            b.rows(18.0, results.len(), |mut row| {
                let x = results[row.index()];
                row.col(|ui| {
                    ui.colored_label(pal.run(x.status), tr(cx, x.status.text_key()));
                });
                row.col(|ui| {
                    ui.label(&x.path);
                });
                row.col(|ui| {
                    ui.label(&x.check);
                });
                row.col(|ui| {
                    ui.label(&x.reason);
                });
                if row.response().clicked()
                    && let Some(i) = r.sections.iter().position(|s| {
                        s.path == x.path && (x.capture.is_none() || s.file == x.capture) && s.file.is_some()
                    })
                {
                    cmds.push(Command::ShowSection(i));
                }
            });
        });
    for c in cmds {
        cx.run(c);
    }
}

/// A column's head of the run's results or the recording's verdicts: a click sorts by it, again descending, again
/// in their order (`Command::RunSort`).
fn sort_head(ui: &mut egui::Ui, cx: &Ctx, c: RunColumn, cmds: &mut Vec<Command>) {
    let key = match c {
        RunColumn::Status => "col.status",
        RunColumn::Part => "doc.part",
        RunColumn::Time => "col.time",
        RunColumn::Length => "col.duration",
        RunColumn::Section => "ui.section",
        RunColumn::Check => "ui.check",
        RunColumn::Reason => "ui.reason",
    };
    let now = cx.s.run_sort.filter(|(x, _)| *x == c).map(|(_, d)| d);
    let arrow = match now {
        Some(false) => " ▲",
        Some(true) => " ▼",
        None => "",
    };
    let r = ui
        .add(egui::Label::new(RichText::new(format!("{}{arrow}", tr(cx, key))).strong()).sense(egui::Sense::click()))
        .on_hover_text(tr(cx, "ui.sort_hint"));
    if r.clicked() {
        let (column, desc) = match now {
            None => (Some(c), false),
            Some(false) => (Some(c), true),
            Some(true) => (None, false),
        };
        cmds.push(Command::RunSort { column, desc });
    }
}

/// No run open: the verdicts the recording keeps (`verify/verdicts.json`), a check a row (a click shows its
/// section, opening its part first), NG only if asked; Next / previous NG as the run's.
fn verdicts(ui: &mut egui::Ui, cx: &mut Ctx) {
    let pal = cx.u.pal;
    let mut cmds = vec![];
    ui.label(RichText::new(tr(cx, "ui.verdicts_hint")).color(pal.dim));
    ui.horizontal(|ui| {
        for id in ["run.prev_ng", "run.next_ng"] {
            let name = wireskein_view::command::info(id)
                .map(|c| c.label(cx.s.lang))
                .unwrap_or(id);
            if ui.button(name).clicked()
                && let Some(c) = cx.s.command_for(id)
            {
                cmds.push(c);
            }
        }
        let mut ng = cx.s.run_ng_only;
        if ui.checkbox(&mut ng, tr(cx, "ui.ng_only")).changed() {
            cmds.push(Command::RunNgOnly(ng));
        }
    });
    ui.separator();
    let rows = cx.s.verdict_rows();
    let parts = cx.s.doc.as_ref().is_some_and(|d| d.parts.len() > 1);
    let mut t = TableBuilder::new(ui)
        .id_salt("verdicts")
        .striped(true)
        .resizable(true)
        .sense(egui::Sense::click())
        .column(Column::auto().at_least(70.0));
    if parts {
        t = t.column(Column::auto().at_least(40.0));
    }
    t.column(Column::auto().at_least(90.0))
        .column(Column::auto().at_least(70.0))
        .column(Column::auto().at_least(140.0))
        .column(Column::auto().at_least(70.0))
        .column(Column::remainder())
        .header(18.0, |mut h| {
            for c in RunColumn::ALL.into_iter().filter(|&c| parts || c != RunColumn::Part) {
                h.col(|ui| sort_head(ui, cx, c, &mut cmds));
            }
        })
        .body(|b| {
            b.rows(18.0, rows.len(), |mut row| {
                let x = &rows[row.index()];
                row.col(|ui| {
                    ui.colored_label(pal.run(x.status), tr(cx, x.status.text_key()));
                });
                if parts {
                    row.col(|ui| {
                        ui.label(x.part.to_string());
                    });
                }
                for v in [&x.at, &x.length, &x.path, &x.check, &x.reason] {
                    row.col(|ui| {
                        ui.label(v.as_str());
                    });
                }
                if row.response().clicked() {
                    cmds.push(Command::ShowSection(x.section));
                }
            });
        });
    for c in cmds {
        cx.run(c);
    }
}

/// The form of a decode added by hand.
#[derive(Clone, Debug, Default)]
pub struct DecodeForm {
    pub protocol: String,
    pub set: usize,
    /// role → line
    pub pins: Vec<(String, String)>,
    /// setting → value as typed
    pub settings: Vec<(String, String)>,
}

/// A decode added by hand: the protocol, a line for each role, its settings (all from the core's list of
/// protocols); the buses asked for so far.
fn decode(ui: &mut egui::Ui, cx: &mut Ctx) {
    let pal = cx.u.pal;
    let Some(d) = cx.s.doc.as_ref() else {
        ui.label(tr(cx, "doc.none"));
        return;
    };
    let lines: Vec<String> = d.lines.iter().map(|l| l.name.clone()).collect();
    let ps = protocols::protocols();
    let f = &mut cx.t.decode;
    if f.protocol.is_empty() {
        f.protocol = ps.first().map(|p| p.name.clone()).unwrap_or_default();
    }
    let lang = cx.s.lang;
    let t = |k: &'static str| wireskein_view::text::tr(k, lang);
    let mut cmds = vec![];
    use wireskein_view::lane_info::protocol_name;
    ui.label(RichText::new(t("ui.decode_hint")).color(pal.dim).small());
    // (each field under its name: the side is narrow, the names long)
    ui.scope(|ui| {
        ui.label(RichText::new(t("ui.protocol")).weak());
        let r = egui::ComboBox::from_id_salt("protocol")
            .selected_text(protocol_name(&f.protocol))
            .height(400.0)
            .show_ui(ui, |ui| {
                for p in ps {
                    if ui
                        .selectable_label(f.protocol == p.name, protocol_name(&p.name))
                        .clicked()
                    {
                        f.protocol = p.name.clone();
                        f.set = 0;
                        f.pins.clear();
                        f.settings.clear();
                    }
                }
            });
        read_as(ui, &r.response, t("ui.protocol"));
        let Some(p) = protocols::protocol(&f.protocol) else {
            return;
        };
        if p.role_sets.len() > 1 {
            ui.label(RichText::new(t("ui.roles")).weak());
            ui.horizontal_wrapped(|ui| {
                for (k, set) in p.role_sets.iter().enumerate() {
                    let names: Vec<&str> = set.iter().map(|r| r.name.as_str()).collect();
                    if ui
                        .selectable_label(f.set == k, names.join(" ").to_uppercase())
                        .clicked()
                    {
                        f.set = k;
                        f.pins.clear();
                    }
                }
            });
        }
        let set = &p.role_sets[f.set.min(p.role_sets.len() - 1)];
        ui.add_space(4.0);
        for r in set {
            let label = r.name.to_uppercase();
            let cur = f
                .pins
                .iter()
                .find(|(k, _)| *k == r.name)
                .map(|(_, v)| v.clone())
                .unwrap_or_default();
            ui.horizontal(|ui| {
                ui.add_sized([70.0, 20.0], egui::Label::new(&label));
                let resp = egui::ComboBox::from_id_salt(("pin", &r.name))
                    .selected_text(if cur.is_empty() { "–".to_string() } else { cur.clone() })
                    .show_ui(ui, |ui| {
                        if ui.selectable_label(cur.is_empty(), "–").clicked() {
                            f.pins.retain(|(k, _)| *k != r.name);
                        }
                        for l in &lines {
                            if ui.selectable_label(cur == *l, l).clicked() {
                                f.pins.retain(|(k, _)| *k != r.name);
                                f.pins.push((r.name.clone(), l.clone()));
                            }
                        }
                    });
                read_as(ui, &resp.response, &label);
                if r.optional {
                    ui.label(RichText::new(t("ui.optional")).weak());
                }
            });
        }
        for st in &p.settings {
            ui.add(egui::Label::new(RichText::new(st.label(lang)).weak()).wrap());
            let mut v = f
                .settings
                .iter()
                .find(|(k, _)| k == st.key)
                .map(|(_, v)| v.clone())
                .unwrap_or_default();
            let changed = match &st.kind {
                SettingKind::Choice(cs) => {
                    let mut ch = false;
                    let r = egui::ComboBox::from_id_salt(("set", st.key))
                        .selected_text(if v.is_empty() { "–".into() } else { v.clone() })
                        .show_ui(ui, |ui| {
                            if ui.selectable_label(v.is_empty(), "–").clicked() {
                                v.clear();
                                ch = true;
                            }
                            for c in cs {
                                let s = match c {
                                    Value::String(s) => s.clone(),
                                    x => x.to_string(),
                                };
                                if ui.selectable_label(v == s, &s).clicked() {
                                    v = s;
                                    ch = true;
                                }
                            }
                        });
                    read_as(ui, &r.response, st.label(lang));
                    ch
                }
                _ => {
                    let r = ui.add(egui::TextEdit::singleline(&mut v).desired_width(120.0));
                    read_as(ui, &r, st.label(lang));
                    r.changed()
                }
            };
            if changed {
                f.settings.retain(|(k, _)| k != st.key);
                if !v.trim().is_empty() {
                    f.settings.push((st.key.to_string(), v));
                }
            }
        }
    });
    let bus = form_bus(f);
    let problem = match &bus {
        Ok(b) => protocols::check(b, &lines),
        Err(e) => Some(e.clone()),
    };
    if let Some(p) = &problem {
        ui.colored_label(pal.alert, p);
    }
    ui.horizontal_wrapped(|ui| {
        if ui
            .add_enabled(problem.is_none(), egui::Button::new(t("ui.add_decode")))
            .clicked()
            && let Ok(b) = &bus
        {
            cmds.push(Command::AddManualBus(b.clone()));
        }
        // the same bus as a hint: the automatic reading steered by it, not replaced
        if ui
            .add_enabled(problem.is_none(), egui::Button::new(t("ui.hint_add")))
            .clicked()
            && let Ok(b) = &bus
        {
            cmds.push(Command::AddHint(wireskein_view::hints::Hint::Is(b.clone())));
        }
    });
    ui.label(RichText::new(t("ui.hint_note")).color(pal.dim).small());
    ui.separator();
    heading(ui, t("ui.manual_buses"));
    for (i, b) in cx.s.manual.iter().enumerate() {
        ui.horizontal(|ui| {
            let pins: Vec<String> = b.pins.iter().map(|(r, l)| format!("{r}={l}")).collect();
            ui.label(format!("{} ({})", b.protocol, pins.join(" ")));
            if !b.params.is_empty() {
                ui.label(RichText::new(Value::Object(b.params.clone()).to_string()).small());
            }
            if ui.small_button("⊠").clicked() {
                cmds.push(Command::RemoveManualBus(i));
            }
        });
    }
    if cx.s.manual.is_empty() {
        ui.label(RichText::new(t("ui.auto_analysis")).color(pal.dim).small());
    }
    for c in cmds {
        cx.run(c);
    }
}

/// The bus the form describes (its settings turned into numbers where they take numbers).
pub fn form_bus(f: &DecodeForm) -> Result<ManualBus, String> {
    let p = protocols::protocol(&f.protocol).ok_or("no protocol")?;
    let mut params = Map::new();
    for (k, v) in &f.settings {
        let st = p
            .settings
            .iter()
            .find(|s| s.key == k)
            .ok_or(format!("no setting {k}"))?;
        let val = match &st.kind {
            SettingKind::Int { .. } => Value::from(v.trim().parse::<i64>().map_err(|_| format!("{k}: {v}"))?),
            SettingKind::Float { .. } => Value::from(v.trim().parse::<f64>().map_err(|_| format!("{k}: {v}"))?),
            SettingKind::Choice(cs) => cs
                .iter()
                .find(|c| match c {
                    Value::String(s) => s == v,
                    x => x.to_string() == *v,
                })
                .cloned()
                .ok_or(format!("{k}: {v}"))?,
        };
        params.insert(k.clone(), val);
    }
    Ok(ManualBus {
        protocol: f.protocol.clone(),
        pins: f.pins.clone(),
        params,
    })
}

/// The keys: every command with its keys; a click on one waits for the key to bind.
fn keys(ui: &mut egui::Ui, cx: &mut Ctx) {
    let pal = cx.u.pal;
    if let Some(id) = &cx.u.binding {
        ui.colored_label(pal.accent, format!("{} {id} (Esc)", tr(cx, "ui.press_key")));
    } else {
        ui.label(RichText::new(tr(cx, "ui.keys_hint")).color(pal.dim).small());
    }
    let mut cmds = vec![];
    let rows = cx.s.keys();
    TableBuilder::new(ui)
        .id_salt("keys")
        .striped(true)
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
        .column(Column::auto().at_least(220.0))
        .column(Column::auto().at_least(120.0))
        .column(Column::remainder())
        .header(18.0, |mut h| {
            for k in ["ui.command", "ui.key", ""] {
                h.col(|ui| {
                    ui.strong(if k.is_empty() { "" } else { tr(cx, k) });
                });
            }
        })
        .body(|b| {
            b.rows(26.0, rows.len(), |mut row| {
                let (id, label, ks) = &rows[row.index()];
                row.col(|ui| {
                    ui.label(*label).on_hover_text(&id.0);
                });
                row.col(|ui| {
                    ui.label(RichText::new(ks.join(", ")).monospace());
                });
                row.col(|ui| {
                    if ui.small_button(tr(cx, "ui.bind")).clicked() {
                        cx.u.binding = Some(id.0.clone());
                    }
                    for k in ks {
                        if ui.small_button(format!("× {k}")).clicked()
                            && let Some(ch) = wireskein_view::KeyChord::parse(k)
                        {
                            cmds.push(Command::UnbindKey(ch));
                        }
                    }
                    if ui.small_button("▶").on_hover_text(tr(cx, "ui.run")).clicked()
                        && let Some(c) = cx.s.command_for(&id.0)
                    {
                        cmds.push(c);
                    }
                });
            });
        });
    if ui.button(tr(cx, "ui.default_keys")).clicked() {
        cmds.push(Command::SetKeymap(Default::default()));
    }
    let _ = CommandId::from("");
    for c in cmds {
        cx.run(c);
    }
}

fn perf(ui: &mut egui::Ui, cx: &mut Ctx) {
    let (fps, avg) = cx.u.perf.fps();
    egui::Grid::new("perf").num_columns(2).striped(true).show(ui, |ui| {
        ui.label("fps");
        ui.label(format!("{fps:.0} ({avg:.1} ms)"));
        ui.end_row();
        ui.label(tr(cx, "panel.wave"));
        ui.label(format!(
            "{:.2} ms · {} shapes · {} vertices",
            cx.u.perf.wave_avg(),
            cx.u.perf.shapes,
            cx.u.perf.wave_vertices
        ));
        ui.end_row();
        if let Some(m) = crate::meter::rss_mb() {
            ui.label("rss");
            ui.label(format!("{m:.0} MB"));
            ui.end_row();
        }
        ui.label(tr(cx, "ui.font"));
        ui.label(match &cx.u.font {
            crate::theme::JpFont::System(p) => p.clone(),
            crate::theme::JpFont::Carried => "WireSkein UI JP".into(),
        });
        ui.end_row();
    });
}

/// The windows over the panels: the command palette.
pub fn windows(ctx: &egui::Context, cx: &mut Ctx) {
    let Some((mut q, mut sel)) = cx.t.palette.take() else {
        return;
    };
    let mut keep = true;
    let mut chosen: Option<String> = None;
    let entries = cx.s.palette(&q);
    egui::Window::new(tr(cx, "panel.palette"))
        .collapsible(false)
        .title_bar(false)
        .anchor(egui::Align2::CENTER_TOP, [0.0, 60.0])
        .default_width(520.0)
        .show(ctx, |ui| {
            let r = ui.add(
                egui::TextEdit::singleline(&mut q)
                    .hint_text(tr(cx, "ui.palette_hint"))
                    .desired_width(f32::INFINITY),
            );
            r.request_focus();
            let (down, up, enter, esc) = ui.input(|i| {
                (
                    i.key_pressed(egui::Key::ArrowDown),
                    i.key_pressed(egui::Key::ArrowUp),
                    i.key_pressed(egui::Key::Enter),
                    i.key_pressed(egui::Key::Escape),
                )
            });
            if r.changed() {
                sel = 0;
            }
            let n = entries.len().min(14);
            if down && n > 0 {
                sel = (sel + 1) % n;
            }
            if up && n > 0 {
                sel = (sel + n - 1) % n;
            }
            for (k, e) in entries.iter().take(14).enumerate() {
                ui.horizontal(|ui| {
                    if ui.selectable_label(k == sel, e.label).clicked() {
                        chosen = Some(e.id.to_string());
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(e.keys.join(", ")).monospace().small());
                    });
                });
            }
            if enter && let Some(e) = entries.get(sel) {
                chosen = Some(e.id.to_string());
            }
            if esc {
                keep = false;
            }
        });
    if let Some(id) = chosen {
        keep = false;
        if let Some(c) = cx.s.command_for(&id) {
            cx.run(c);
        }
    }
    if keep {
        cx.t.palette = Some((q, sel));
    }
}
