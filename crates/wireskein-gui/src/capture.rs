//! The capture side: the core's capture model drawn (wireskein_view::capture), in the order it is used - the
//! device; its channels (a grid, many at a time, the fastest rate for that many); how to capture (the rate, the
//! length, the trigger; the rest folded); then what is optional, folded, said in a line when something is given (the
//! buses to look for, the channels' names, the pass conditions); presets. Each problem stands on its field. "Capture"
//! itself is on the bar at the top, with the settings changed most; a capture's progress and its end are told at the
//! top of the side. Every change goes to the session as a command; the panel keeps only what is being typed.
//!
//! Capture tasks (a listing, a device opened, a capture) run on a thread of their own each ([`CaptureThreads`]); the
//! app's tests run them in the frame.

use crate::app::{Ctx, Tab};
use crate::look;
use eframe::egui::{self, RichText};
use std::sync::mpsc::{Receiver, Sender, channel};
use wireskein_capture::request::{EXTERNAL, EXTERNAL_TRIGGERS};
use wireskein_view::Session;
use wireskein_view::capture::{
    CaptureCmd as K, CaptureMode, Field, FormView, Length, Problem, RunState, Settings, SoftForm, SoftWhat, TaskKind,
    Trigger,
};
use wireskein_view::command::Command;
use wireskein_view::pattern::PatternCmd;
use wireskein_view::rate::{How, RateNote};
use wireskein_view::text::tr;

/// What the panel keeps while it is typed (the rest is the session's).
#[derive(Default)]
pub struct CaptureUi {
    /// the source typed (filled from the form's until it is edited)
    pub source: Option<String>,
    pub preset: String,
    /// the first listing asked for
    pub listed: bool,
    /// the software trigger's width condition as typed, and each stage's time after the first
    pub soft_a: String,
    pub soft_b: String,
    pub soft_within: std::collections::HashMap<usize, String>,
    /// a sigrok-cli program's path and name as typed, to be added
    pub sigrok_path: String,
    pub sigrok_name: String,
    /// a bus's speed as typed (by its field), until the field is left
    pub speeds: std::collections::HashMap<String, String>,
    /// the optional part to be unfolded (the results' "Set conditions")
    pub open_optional: bool,
}

/// Capture tasks on threads of their own (one each: a capture lasts as long as asked, and a device's listing or
/// opening may wait on it), given back to the frame.
pub struct CaptureThreads {
    /// the tasks given back, each with the key of the tab it came from, kept until that tab's turn
    done: Vec<(u64, wireskein_view::capture::CaptureTask)>,
    tx: Sender<(u64, wireskein_view::capture::CaptureTask)>,
    rx: Receiver<(u64, wireskein_view::capture::CaptureTask)>,
    ctx: Option<egui::Context>,
    /// the tabs closed: what comes back for them is dropped
    gone: std::collections::HashSet<u64>,
}

impl CaptureThreads {
    pub fn new(ctx: Option<egui::Context>) -> CaptureThreads {
        let (tx, rx) = channel();
        CaptureThreads {
            done: vec![],
            tx,
            rx,
            ctx,
            gone: Default::default(),
        }
    }
    /// The tab of key `key` is closed.
    pub fn forget(&mut self, key: u64) {
        self.gone.insert(key);
        self.done.retain(|(k, _)| *k != key);
    }
    /// The tasks of the tab of key `key` given back (true when a capture's recording was opened); its queued ones
    /// started.
    pub fn pump(&mut self, key: u64, s: &mut Session) -> bool {
        let mut opened = false;
        self.done
            .extend(self.rx.try_iter().filter(|(k, _)| !self.gone.contains(k)));
        let (mine, rest): (Vec<_>, Vec<_>) = std::mem::take(&mut self.done).into_iter().partition(|(k, _)| *k == key);
        self.done = rest;
        for (_, t) in mine {
            opened |= s.finish_capture_task(t);
        }
        while let Some(mut t) = s.take_capture_task() {
            let tx = self.tx.clone();
            let ctx = self.ctx.clone();
            let _ = std::thread::Builder::new()
                .name("wireskein-capture".into())
                .spawn(move || {
                    t.run();
                    let _ = tx.send((key, t));
                    if let Some(c) = ctx {
                        c.request_repaint();
                    }
                });
        }
        opened
    }
}

fn t<'k>(cx: &Ctx, k: &'k str) -> &'k str {
    tr(k, cx.s.lang)
}

/// A sampling rate as a person reads it, as the core says it everywhere (the summary, the lists, the web): "200
/// MS/s", "2.5 kS/s".
pub fn fmt_rate(hz: u64) -> String {
    wireskein_view::summary::fmt_rate(hz as f64)
}

/// Bytes as a person reads them.
pub fn fmt_bytes(n: u64) -> String {
    let n = n as f64;
    if n >= 1e9 {
        format!("{:.2} GB", n / 1e9)
    } else if n >= 1e6 {
        format!("{:.1} MB", n / 1e6)
    } else if n >= 1e3 {
        format!("{:.1} kB", n / 1e3)
    } else {
        format!("{n:.0} B")
    }
}

/// The buses to look for: each bus (its protocol, speed, the line of each role, the rate it wants, ▲ where the
/// rate is short of it), + Add, or Automatic (none listed).
fn buses(ui: &mut egui::Ui, cx: &mut Ctx, cmds: &mut Vec<K>) {
    let pal = cx.u.pal;
    let s = cx.s.capture.settings.clone();
    let rates = cx.s.capture.bus_rates(cx.s.lang);
    ui.horizontal(|ui| {
        if ui
            .selectable_label(s.buses.is_empty(), t(cx, "plan.auto"))
            .on_hover_text(t(cx, "plan.auto_hint"))
            .clicked()
            && !s.buses.is_empty()
        {
            cmds.push(K::ClearBuses);
        }
        egui::ComboBox::from_id_salt("plan-add")
            .selected_text(t(cx, "plan.add"))
            .height(400.0)
            .show_ui(ui, |ui| {
                for p in wireskein_view::protocols::protocols() {
                    if ui.selectable_label(false, &p.name).clicked() {
                        cmds.push(K::AddBus {
                            protocol: p.name.clone(),
                            speed: None,
                        });
                    }
                }
            });
    });
    if s.buses.is_empty() {
        ui.label(RichText::new(t(cx, "plan.auto_hint")).color(pal.dim).small());
        return;
    }
    let line_text = |id: &str| {
        s.lines
            .iter()
            .find(|l| l.id == id)
            .map(|l| {
                if l.name == l.id {
                    l.id.clone()
                } else {
                    format!("{} ({})", l.id, l.name)
                }
            })
            .unwrap_or(id.to_string())
    };
    for (i, b) in s.buses.iter().enumerate() {
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.strong(&b.protocol);
                // its speed: a clock's Hz, else bit/s
                let clocked = wireskein_view::plan::clocked(&b.protocol);
                let hint = t(cx, if clocked { "plan.speed_clock" } else { "plan.speed_bit" });
                let key = format!("plan-speed-{i}");
                let mut text =
                    cx.t.capture
                        .speeds
                        .get(&key)
                        .cloned()
                        .unwrap_or_else(|| b.speed.map(|f| format!("{f}")).unwrap_or_default());
                ui.label(t(cx, "plan.speed"));
                let r = ui.add(
                    egui::TextEdit::singleline(&mut text)
                        .hint_text(hint)
                        .desired_width(110.0),
                );
                crate::panels::read_as(ui, &r, format!("{} {}", b.protocol, t(cx, "plan.speed")));
                if r.changed() {
                    let speed = wireskein_view::limits::parse_si(&text).filter(|f| *f > 0.0);
                    cx.t.capture.speeds.insert(key.clone(), text.clone());
                    if speed != b.speed {
                        cmds.push(K::SetBusSpeed { bus: i, speed });
                    }
                }
                if r.lost_focus() {
                    cx.t.capture.speeds.remove(&key);
                }
                for role in wireskein_view::plan::roles_of(&b.protocol) {
                    // its name, or a choice of them (a UART's data: TX or RX, the line's direction)
                    let name = wireskein_view::plan::base_name(&s, i, &role.name);
                    let choices = wireskein_view::plan::name_choices(&b.protocol, &role.name);
                    if choices.is_empty() {
                        ui.label(&name);
                    } else {
                        egui::ComboBox::from_id_salt(("plan-name", i, &role.name))
                            .selected_text(&name)
                            .width(56.0)
                            .show_ui(ui, |ui| {
                                for c in choices {
                                    if ui.selectable_label(name == *c, *c).clicked() && name != *c {
                                        cmds.push(K::SetBusName {
                                            bus: i,
                                            role: role.name.clone(),
                                            name: Some(c.to_string()),
                                        });
                                    }
                                }
                            })
                            .response
                            .on_hover_text(t(cx, "plan.name_choice"));
                    }
                    let cur = b.pin(&role.name).map(|x| x.to_string());
                    let shown = cur.as_deref().map(line_text).unwrap_or(t(cx, "plan.role_none").into());
                    egui::ComboBox::from_id_salt(("plan-pin", i, &role.name))
                        .selected_text(shown)
                        .show_ui(ui, |ui| {
                            if role.optional && ui.selectable_label(cur.is_none(), t(cx, "plan.role_none")).clicked() {
                                cmds.push(K::SetBusPin {
                                    bus: i,
                                    role: role.name.clone(),
                                    line: None,
                                });
                            }
                            for l in &s.lines {
                                if ui
                                    .selectable_label(cur.as_deref() == Some(l.id.as_str()), line_text(&l.id))
                                    .clicked()
                                {
                                    cmds.push(K::SetBusPin {
                                        bus: i,
                                        role: role.name.clone(),
                                        line: Some(l.id.clone()),
                                    });
                                }
                            }
                        });
                }
                if ui.small_button(t(cx, "plan.remove")).clicked() {
                    cmds.push(K::RemoveBus(i));
                }
            });
            if let Some(r) = rates.iter().find(|r| r.bus == i) {
                let want = wireskein_view::plan::fill(
                    t(cx, "plan.wants"),
                    &[("want", wireskein_view::summary::fmt_rate(r.want_hz))],
                );
                ui.label(RichText::new(want).color(pal.dim).small());
                if let Some(why) = &r.short {
                    ui.label(RichText::new(format!("▲ {why}")).color(pal.alert).small());
                }
            }
        });
    }
}

/// The pass conditions.
fn conditions(ui: &mut egui::Ui, cx: &mut Ctx, cmds: &mut Vec<K>) {
    let c = cx.s.capture.settings.conditions;
    for key in wireskein_view::plan::Conditions::KEYS {
        let mut on = c.get(key);
        if ui
            .checkbox(&mut on, t(cx, wireskein_view::plan::Conditions::text_key(key)))
            .changed()
        {
            cmds.push(K::SetCondition { key: key.into(), on });
        }
    }
    ui.label(RichText::new(t(cx, "plan.conditions_hint")).color(cx.u.pal.dim).small());
}

/// The problem on a field, drawn under it.
fn problem_at(ui: &mut egui::Ui, cx: &Ctx, p: Option<&Problem>, f: Field) {
    if let Some(p) = p.filter(|p| p.field == f) {
        ui.label(RichText::new(format!("▲ {}", p.text)).color(cx.u.pal.alert).small());
    }
}

/// The panel.
pub fn show(ui: &mut egui::Ui, cx: &mut Ctx) {
    let pal = cx.u.pal;
    look::title(ui, t(cx, "side.capture"));
    if let Some(why) = cx.s.capture.unavailable(cx.s.lang) {
        look::hint(ui, &pal, why);
        return;
    }
    if !cx.t.capture.listed {
        cx.t.capture.listed = true;
        if !cx.s.capture.listed {
            cx.run(Command::Capture(K::Refresh));
        }
    }
    // shown: F5 starts from now on
    if !cx.s.capture.shown {
        cx.run(Command::Capture(K::Shown));
    }
    let mut cmds: Vec<K> = vec![];
    run(ui, cx, &mut cmds);
    devices(ui, cx, &mut cmds);
    if cx.s.capture.device.is_some() {
        form(ui, cx, &mut cmds);
    }
    presets(ui, cx, &mut cmds);
    look::section(ui, &pal, t(cx, "cap.after"));
    if ui.link(t(cx, "panel.auto")).clicked() {
        cx.t.tabs_wanted.push(Tab::Auto);
    }
    for c in cmds {
        let save = matches!(c, K::Save { .. });
        if cx.run(Command::Capture(c)) && save {
            cx.u.message(t(cx, "msg.saved").to_string(), false);
        }
    }
}

/// The devices: those connected, the one open marked; one by its address, folded; why one could not be opened; what
/// the open one says of itself, folded.
fn devices(ui: &mut egui::Ui, cx: &mut Ctx, cmds: &mut Vec<K>) {
    let pal = cx.u.pal;
    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.label(RichText::new(t(cx, "quick.device")).color(pal.dim).strong());
        if cx.s.capture.busy_with(TaskKind::List) {
            ui.spinner();
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.small_button(t(cx, "cap.refresh")).clicked() {
                cmds.push(K::Refresh);
            }
        });
    });
    let m = &cx.s.capture;
    if m.listed && m.devices.is_empty() {
        look::hint(ui, &pal, t(cx, "cap.none_found"));
    }
    for d in wireskein_view::start::device_rows(cx.s) {
        let r = look::Item {
            on: d.chosen,
            radio: true,
            name: &d.label,
            detail: &d.said(cx.s.lang),
            ..Default::default()
        }
        .show(ui, &pal)
        .on_hover_text(&d.source);
        if r.clicked() {
            cx.t.capture.source = Some(d.source.clone());
            cmds.push(K::OpenDevice(d.source.clone()));
        }
    }
    let m = &cx.s.capture;
    for (kind, e) in &m.failures {
        let who = if kind.is_empty() {
            String::new()
        } else {
            format!("{kind}: ")
        };
        look::said(ui, pal.fail, &format!("{who}{} — {e}", t(cx, "cap.kind_failed")), false);
    }
    if m.busy_with(TaskKind::Open) {
        ui.horizontal(|ui| {
            ui.spinner();
            look::hint(ui, &pal, t(cx, "cap.opening"));
        });
    }
    if let Some(e) = &m.open_error {
        look::said(ui, pal.fail, e, false);
    }
    look::folded(ui, &pal, "cap-address", t(cx, "cap.other_device"), None, false, |ui| {
        address(ui, cx, cmds)
    });
    if let Some(d) = &cx.s.capture.device {
        look::folded(ui, &pal, "cap-facts", t(cx, "cap.facts"), None, false, |ui| {
            look::row(ui, &pal, t(cx, "cap.source"), &d.source);
            for (k, v) in &d.facts {
                let v = match v {
                    serde_json::Value::String(s) => s.clone(),
                    x => x.to_string(),
                };
                look::row(ui, &pal, k, &v);
            }
            let hold = match &d.hold {
                wireskein_capture::Hold::None => t(cx, "cap.hold_none").to_string(),
                wireskein_capture::Hold::Lease { owner, ms } => {
                    format!("{} ({owner}, {ms} ms)", t(cx, "cap.hold_lease"))
                }
                wireskein_capture::Hold::Lock { what } => format!("{} ({what})", t(cx, "cap.hold_lock")),
            };
            look::row(ui, &pal, t(cx, "cap.hold"), &hold);
        });
    }
}

/// A device opened by its address, typed (a sigrok one: the sigrok-cli program it goes through chosen beside it).
fn address(ui: &mut egui::Ui, cx: &mut Ctx, cmds: &mut Vec<K>) {
    let pal = cx.u.pal;
    let mut src =
        cx.t.capture
            .source
            .clone()
            .unwrap_or_else(|| cx.s.capture.settings.source.clone());
    let mut go = false;
    ui.horizontal(|ui| {
        let r = ui.add(
            egui::TextEdit::singleline(&mut src)
                .hint_text(t(cx, "cap.source_hint"))
                .desired_width((ui.available_width() - 64.0).max(100.0)),
        );
        crate::panels::read_as(ui, &r, t(cx, "cap.source_hint"));
        if r.changed() {
            cx.t.capture.source = Some(src.clone());
        }
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        go = ui.button(t(cx, "cap.open")).clicked() || enter;
    });
    if let Some(addr) = src.trim().strip_prefix("sigrok:").map(String::from) {
        // the sigrok-cli program it goes through: the first with its driver, or one by its name
        let (_, cli) = wireskein_sources::sigrok::parse_address(&addr).unwrap_or_default();
        let tools = wireskein_sources::sigrok::tools_in(cx.u.sigrok_file.as_deref());
        let auto = t(cx, "cap.sigrok_auto").to_string();
        let mut pick = cli.clone();
        let r = egui::ComboBox::from_id_salt("cap-sigrok-cli")
            .selected_text(pick.clone().unwrap_or_else(|| auto.clone()))
            .show_ui(ui, |ui| {
                ui.selectable_value(&mut pick, None, auto.as_str());
                for (tool, _) in &tools {
                    ui.selectable_value(&mut pick, Some(tool.name.clone()), tool.name.as_str())
                        .on_hover_text(tool.path.to_string_lossy());
                }
            });
        crate::panels::read_as(ui, &r.response, "sigrok-cli");
        if pick != cli {
            src = format!("sigrok:{}", wireskein_sources::sigrok::with_cli(&addr, pick.as_deref()));
            cx.t.capture.source = Some(src.clone());
        }
    }
    if cx.s.capture.kinds().contains(&"sigrok") && ui.link(t(cx, "cap.sigrok_in_settings")).clicked() {
        cx.t.shell.settings = Some(crate::prefs::Page::Devices);
    }
    if go && !src.trim().is_empty() {
        cmds.push(K::OpenDevice(src));
    }
    let _ = pal;
}

/// The sigrok-cli programs known (the one on PATH, those added here, those of WIRESKEIN_SIGROK_CLI), one added by
/// its full path (a fork built for one kind of device) or taken out; the devices listed again after. A page of the
/// settings.
pub(crate) fn sigrok_tools(ui: &mut egui::Ui, cx: &mut Ctx) {
    use wireskein_sources::sigrok::{self, Origin};
    let pal = cx.u.pal;
    let file = cx.u.sigrok_file.clone();
    let tools = sigrok::tools_in(file.as_deref());
    let mut again = false;
    look::section(ui, &pal, t(cx, "cap.sigrok_tools"));
    look::hint(ui, &pal, t(cx, "cap.sigrok_help"));
    if tools.is_empty() {
        ui.label(t(cx, "cap.sigrok_none"));
    }
    let mut remove = None;
    for (tool, origin) in &tools {
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let from = t(
                cx,
                match origin {
                    Origin::Path => "cap.sigrok_on_path",
                    Origin::Usual => "cap.sigrok_usual",
                    Origin::File => "cap.sigrok_added",
                    Origin::Env => "cap.sigrok_env",
                },
            );
            ui.vertical(|ui| {
                ui.set_width((ui.available_width() - 90.0).max(120.0));
                ui.label(RichText::new(&tool.name).strong());
                ui.add(egui::Label::new(tool.path.to_string_lossy()).wrap());
                look::hint(ui, &pal, from);
            });
            if *origin == Origin::File && file.is_some() && ui.button(t(cx, "cap.sigrok_remove")).clicked() {
                remove = Some(tool.name.clone());
            }
        });
        ui.separator();
    }
    let Some(file) = file else {
        look::hint(ui, &pal, t(cx, "cap.sigrok_no_config"));
        return;
    };
    if let Some(name) = remove {
        match sigrok::remove_tool(&file, &name) {
            Ok(()) => again = true,
            Err(e) => cx.u.message(e.to_string(), true),
        }
    }
    look::section(ui, &pal, t(cx, "cap.sigrok_add"));
    ui.horizontal_wrapped(|ui| {
        ui.label(t(cx, "cap.sigrok_path"));
        let hint = t(cx, "cap.sigrok_path_hint").to_string();
        let r = ui.add(
            egui::TextEdit::singleline(&mut cx.t.capture.sigrok_path)
                .hint_text(hint.as_str())
                .desired_width(300.0),
        );
        crate::panels::read_as(ui, &r, t(cx, "cap.sigrok_path_hint"));
        if cx.u.dialogs
            && ui.button(t(cx, "ui.browse")).clicked()
            && let Some(f) = rfd::FileDialog::new().pick_file()
        {
            cx.t.capture.sigrok_path = f.to_string_lossy().into();
        }
    });
    ui.horizontal_wrapped(|ui| {
        ui.label(t(cx, "cap.sigrok_name"));
        let hint = t(cx, "cap.sigrok_name_hint").to_string();
        let r = ui.add(
            egui::TextEdit::singleline(&mut cx.t.capture.sigrok_name)
                .hint_text(hint.as_str())
                .desired_width(160.0),
        );
        crate::panels::read_as(ui, &r, t(cx, "cap.sigrok_name"));
        let path = cx.t.capture.sigrok_path.trim().to_string();
        if ui
            .add_enabled(!path.is_empty(), egui::Button::new(t(cx, "cap.sigrok_add")))
            .clicked()
        {
            let name = cx.t.capture.sigrok_name.trim().to_string();
            match sigrok::add_tool(&file, std::path::Path::new(&path), Some(&name)) {
                Ok(tool) => {
                    cx.u.message(format!("{}: {}", t(cx, "cap.sigrok_added_msg"), tool.name), false);
                    cx.t.capture.sigrok_path.clear();
                    cx.t.capture.sigrok_name.clear();
                    again = true;
                }
                Err(e) => cx.u.message(e.to_string(), true),
            }
        }
    });
    if again {
        cx.run(Command::Capture(K::Refresh));
    }
}

/// The mode, the rate and the length, as set by hand (rows of the form's grid).
pub(crate) fn by_hand(
    ui: &mut egui::Ui,
    cx: &Ctx,
    f: &FormView,
    s: &Settings,
    note: Option<&RateNote>,
    cmds: &mut Vec<K>,
) {
    let pal = cx.u.pal;
    ui.label(t(cx, "cap.mode"));
    let r = egui::ComboBox::from_id_salt("cap-mode")
        .selected_text(t(cx, s.mode.text_key()))
        .show_ui(ui, |ui| {
            for m in &f.modes {
                if ui.selectable_label(s.mode == *m, t(cx, m.text_key())).clicked() && s.mode != *m {
                    cmds.push(K::SetMode(*m));
                }
            }
        });
    crate::panels::read_as(ui, &r.response, t(cx, "cap.mode"));
    ui.end_row();
    // the rate: the device's list, or steps up to the fastest
    ui.label(t(cx, "quick.rate"));
    ui.horizontal(|ui| {
        egui::ComboBox::from_id_salt("cap-rate")
            .selected_text(fmt_rate(s.rate_hz))
            .height(400.0)
            .show_ui(ui, |ui| {
                for r in &f.rates {
                    if ui.selectable_label(*r == s.rate_hz, fmt_rate(*r)).clicked() {
                        cmds.push(K::SetRate(*r));
                    }
                }
            });
        if f.rate_free {
            // any rate, in MS/s as the rest of the app says it (to the sample a second)
            let mut ms = s.rate_hz as f64 / 1e6;
            if ui
                .add(
                    egui::DragValue::new(&mut ms)
                        .clamp_existing_to_range(false)
                        .range(1e-6..=f.rate_top.map_or(f64::MAX, |m| m as f64 / 1e6))
                        .max_decimals(6)
                        .speed(0.01)
                        .suffix(" MS/s"),
                )
                .changed()
            {
                let hz = (ms * 1e6).round().max(1.0) as u64;
                if hz != s.rate_hz {
                    cmds.push(K::SetRate(hz));
                }
            }
        }
    });
    ui.end_row();
    // chosen by itself (from the buses given, else from the device: the core's `rate`) until set by hand
    ui.label("");
    let mut auto = s.rate_auto;
    if ui
        .checkbox(&mut auto, t(cx, "cap.rate_auto"))
        .on_hover_text(t(cx, "cap.rate_auto_tip"))
        .changed()
    {
        cmds.push(K::SetRateAuto(auto));
    }
    ui.end_row();
    if let Some(n) = note {
        ui.label("");
        let text = RichText::new(&n.text).small();
        ui.add(egui::Label::new(text.color(if n.warn { pal.alert } else { pal.dim })).wrap());
        ui.end_row();
    }
    // the length: samples or seconds
    ui.label(t(cx, "cap.length"));
    ui.horizontal(|ui| {
        let secs = matches!(s.length, Length::Seconds(_));
        match s.length {
            Length::Samples(n) => {
                let mut n = n;
                if ui.add(egui::DragValue::new(&mut n).speed(1000.0)).changed() {
                    cmds.push(K::SetLength(Length::Samples(n)));
                }
            }
            Length::Seconds(x) => {
                let mut x = x;
                if ui
                    .add(
                        egui::DragValue::new(&mut x)
                            .speed(0.01)
                            .clamp_existing_to_range(false)
                            .range(0.0..=86_400.0),
                    )
                    .changed()
                {
                    cmds.push(K::SetLength(Length::Seconds(x)));
                }
            }
        }
        if ui.selectable_label(!secs, t(cx, "cap.samples")).clicked() && secs {
            cmds.push(K::SetLength(Length::Samples(s.length.samples(s.rate_hz))));
        }
        if ui.selectable_label(secs, t(cx, "cap.seconds")).clicked() && !secs {
            cmds.push(K::SetLength(Length::Seconds(s.length.seconds(s.rate_hz))));
        }
    });
    ui.end_row();
    if s.mode == CaptureMode::Stream {
        ui.label("");
        look::hint(ui, &pal, t(cx, "cap.length_0"));
        ui.end_row();
    }
    if let Some(m) = f.max_samples {
        ui.label("");
        look::hint(ui, &pal, &format!("{} {m}", t(cx, "cap.max_samples")));
        ui.end_row();
    }
    if s.mode == CaptureMode::Ring {
        ui.label("");
        ui.label(RichText::new(t(cx, "cap.ring_hint")).color(pal.dim).small());
        ui.end_row();
    }
    if s.mode == CaptureMode::Repeat {
        ui.label(t(cx, "cap.segments"));
        let mut n = s.segments;
        if ui
            .add(
                egui::DragValue::new(&mut n)
                    .clamp_existing_to_range(false)
                    .range(0..=100_000),
            )
            .changed()
        {
            cmds.push(K::SetSegments(n));
        }
        ui.end_row();
    }
}

fn form(ui: &mut egui::Ui, cx: &mut Ctx, cmds: &mut Vec<K>) {
    let lang = cx.s.lang;
    let f: FormView = cx.s.capture.form(lang);
    let s = cx.s.capture.settings.clone();
    let pal = cx.u.pal;
    let p = f.problem.as_ref();
    for need in &f.firmware {
        ui.label(
            RichText::new(format!(
                "{}: {} ({}) — {}",
                t(cx, "cap.firmware"),
                need.what,
                need.file,
                need.from
            ))
            .color(pal.dim)
            .small(),
        );
    }

    look::section(ui, &pal, t(cx, "quick.channels"));
    channels(ui, cx.s, &pal, cmds);
    problem_at(ui, cx, p, Field::Lines);

    look::section(ui, &pal, t(cx, "cap.how"));
    // by itself, with what each way comes to; by hand, the mode, the rate and the length below
    for c in cx.s.capture.how_choices(lang) {
        let r = look::Item {
            on: c.on,
            radio: true,
            name: &c.text,
            detail: &c.detail,
            ..Default::default()
        }
        .show(ui, &pal);
        if r.clicked() && !c.on {
            cmds.push(K::SetHow(c.how));
        }
    }
    let hand = s.how == How::Hand;
    let note = cx.s.capture.rate_note(lang);
    if !hand && let Some(n) = &note {
        let text = RichText::new(&n.text).small();
        ui.add(egui::Label::new(text.color(if n.warn { pal.alert } else { pal.dim })).wrap());
    }
    ui.add_space(4.0);
    egui::Grid::new("cap-form").num_columns(2).show(ui, |ui| {
        if hand {
            by_hand(ui, cx, &f, &s, note.as_ref(), cmds);
        }
        // the trigger, where the device has one: on a logic line, on an analog line at a voltage, or on its own input
        let externals: Vec<String> = EXTERNAL_TRIGGERS.map(String::from).to_vec();
        if !f.triggers.is_empty() || !f.analog_triggers.is_empty() || f.external.is_some() {
            ui.label(t(cx, "cap.trigger"));
            ui.horizontal(|ui| {
                let cur = s.trigger.clone();
                let analog = cur.as_ref().is_some_and(|c| s.analog.iter().any(|l| l.id == c.line));
                let external = f.external.filter(|_| cur.as_ref().is_some_and(|c| c.line == EXTERNAL));
                let kinds = match (external, analog) {
                    (Some(_), _) => &externals,
                    (_, true) => &f.analog_triggers,
                    _ => &f.triggers,
                };
                let volts = external.map_or(analog, |e| e.volts.is_some());
                let shown = match &cur {
                    Some(tr) => s
                        .lines
                        .iter()
                        .chain(s.analog.iter())
                        .find(|l| l.id == tr.line)
                        .map(|l| format!("{} ({})", l.name, l.id))
                        .unwrap_or_else(|| match external {
                            Some(_) => t(cx, "cap.trigger_external").to_string(),
                            None => tr.line.clone(),
                        }),
                    None => t(cx, "cap.trigger_none").to_string(),
                };
                egui::ComboBox::from_id_salt("cap-trigger-line")
                    .selected_text(shown)
                    .show_ui(ui, |ui| {
                        if ui.selectable_label(cur.is_none(), t(cx, "cap.trigger_none")).clicked() {
                            cmds.push(K::SetTrigger(None));
                        }
                        let logic = s.lines.iter().filter(|l| l.on && !f.triggers.is_empty());
                        let analog = s.analog.iter().filter(|l| l.on && !f.analog_triggers.is_empty());
                        for (l, ks) in logic
                            .map(|l| (l, &f.triggers))
                            .chain(analog.map(|l| (l, &f.analog_triggers)))
                        {
                            let on = cur.as_ref().is_some_and(|x| x.line == l.id);
                            if ui.selectable_label(on, format!("{} ({})", l.name, l.id)).clicked() {
                                let kind = cur
                                    .as_ref()
                                    .map(|x| x.kind.clone())
                                    .filter(|k| ks.contains(k))
                                    .unwrap_or(ks[0].clone());
                                cmds.push(K::SetTrigger(Some(Trigger {
                                    line: l.id.clone(),
                                    kind,
                                })));
                            }
                        }
                        if f.external.is_some()
                            && ui
                                .selectable_label(external.is_some(), t(cx, "cap.trigger_external"))
                                .on_hover_text(t(cx, "cap.trigger_external_tip"))
                                .clicked()
                        {
                            let falls = cur.as_ref().is_some_and(|x| x.kind == "fall");
                            cmds.push(K::SetTrigger(Some(Trigger {
                                line: EXTERNAL.into(),
                                kind: externals[falls as usize].clone(),
                            })));
                        }
                    });
                if volts {
                    let mut v = s.trigger_volts.unwrap_or(0.0);
                    if s.trigger_volts.is_none() {
                        cmds.push(K::SetTriggerVolts(Some(v)));
                    }
                    if ui
                        .add(egui::DragValue::new(&mut v).speed(0.01).fixed_decimals(3).suffix(" V"))
                        .changed()
                    {
                        cmds.push(K::SetTriggerVolts(Some(v)));
                    }
                }
                if let Some(c) = &cur {
                    egui::ComboBox::from_id_salt("cap-trigger-kind")
                        .selected_text(&c.kind)
                        .show_ui(ui, |ui| {
                            for k in kinds {
                                if ui.selectable_label(*k == c.kind, k).clicked() {
                                    cmds.push(K::SetTrigger(Some(Trigger {
                                        line: c.line.clone(),
                                        kind: k.clone(),
                                    })));
                                }
                            }
                        });
                }
            });
            ui.end_row();
        }
    });
    // the buses the rate is short for (why)
    for r in cx.s.capture.bus_rates(lang) {
        if let Some(why) = r.short {
            look::said(ui, pal.alert, &why, false);
        }
    }
    for fld in [Field::Mode, Field::Rate, Field::Length, Field::Segments, Field::Trigger] {
        problem_at(ui, cx, p, fld);
    }
    // the rest, unfolded by itself when a problem is there
    const REST: [Field; 6] = [
        Field::Pretrigger,
        Field::Threshold,
        Field::SaveTo,
        Field::Also,
        Field::Reductions,
        Field::Options,
    ];
    let wrong = p.filter(|p| REST.contains(&p.field)).map(|p| p.text.clone());
    look::folded(ui, &pal, "cap-more", t(cx, "cap.more"), wrong.as_deref(), false, |ui| {
        egui::Grid::new("cap-rest").num_columns(2).show(ui, |ui| {
            if f.pretrigger {
                ui.label(t(cx, "cap.pretrigger"));
                let mut n = s.pretrigger;
                if ui
                    .add(
                        egui::DragValue::new(&mut n)
                            .speed(10.0)
                            .suffix(format!(" {}", t(cx, "cap.samples"))),
                    )
                    .changed()
                {
                    cmds.push(K::SetPretrigger(n));
                }
                ui.end_row();
            }
            // the threshold, where the device sets one
            match &f.thresholds {
                wireskein_capture::driver::Thresholds::Fixed => {}
                wireskein_capture::driver::Thresholds::Steps(vs) => {
                    ui.label(t(cx, "cap.threshold"));
                    let shown = s
                        .threshold_v
                        .map(|v| format!("{v} V"))
                        .unwrap_or(t(cx, "cap.threshold_device").into());
                    egui::ComboBox::from_id_salt("cap-threshold")
                        .selected_text(shown)
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_label(s.threshold_v.is_none(), t(cx, "cap.threshold_device"))
                                .clicked()
                            {
                                cmds.push(K::SetThreshold(None));
                            }
                            for v in vs {
                                if ui
                                    .selectable_label(s.threshold_v == Some(*v), format!("{v} V"))
                                    .clicked()
                                {
                                    cmds.push(K::SetThreshold(Some(*v)));
                                }
                            }
                        });
                    ui.end_row();
                }
                wireskein_capture::driver::Thresholds::Range { min, max, step } => {
                    ui.label(t(cx, "cap.threshold"));
                    ui.horizontal(|ui| {
                        let mut own = s.threshold_v.is_none();
                        if ui.checkbox(&mut own, t(cx, "cap.threshold_device")).changed() {
                            cmds.push(K::SetThreshold(if own { None } else { Some((min + max) / 2.0) }));
                        }
                        if let Some(v) = s.threshold_v {
                            let mut v = v;
                            if ui
                                .add(
                                    egui::DragValue::new(&mut v)
                                        .clamp_existing_to_range(false)
                                        .range(*min..=*max)
                                        .speed(*step)
                                        .fixed_decimals(2)
                                        .suffix(" V"),
                                )
                                .changed()
                            {
                                cmds.push(K::SetThreshold(Some(v)));
                            }
                        }
                    });
                    ui.end_row();
                }
            }
            // on a loss: stop or go on (what came is kept either way)
            ui.label(t(cx, "cap.on_loss"));
            ui.horizontal(|ui| {
                if ui.selectable_label(s.on_loss_stop, t(cx, "cap.on_loss_stop")).clicked() {
                    cmds.push(K::SetOnLoss { stop: true });
                }
                if ui
                    .selectable_label(!s.on_loss_stop, t(cx, "cap.on_loss_continue"))
                    .clicked()
                {
                    cmds.push(K::SetOnLoss { stop: false });
                }
            });
            ui.end_row();
            // where it is written
            ui.label(t(cx, "cap.save_to"));
            ui.horizontal(|ui| {
                let mut p = s.save_to.clone();
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut p)
                            .hint_text(t(cx, "cap.save_hint"))
                            .desired_width(150.0),
                    )
                    .changed()
                {
                    cmds.push(K::SetSaveTo(p));
                }
                if cx.u.dialogs
                    && ui.button(t(cx, "ui.browse")).clicked()
                    && let Some(f) = rfd::FileDialog::new()
                        .add_filter("WireSkein", &["wireskein"])
                        .set_file_name("capture.wireskein")
                        .save_file()
                {
                    cmds.push(K::SetSaveTo(f.to_string_lossy().into()));
                }
            });
            ui.end_row();
            // the devices taken at the same time: the presets of others (and one ticked that is there no more)
            ui.label(t(cx, "cap.also")).on_hover_text(t(cx, "cap.also_tip"));
            let others = (cx.s.capture.presets.iter())
                .filter(|p| p.settings.source != s.source)
                .map(|p| &p.name);
            let gone = s.also.iter().filter(|n| !others.clone().any(|o| o == *n));
            let names: Vec<String> = others.clone().chain(gone).cloned().collect();
            ui.vertical(|ui| {
                if names.is_empty() {
                    ui.label(RichText::new(t(cx, "cap.also_empty")).color(pal.dim));
                }
                for n in names {
                    let mut on = s.also.contains(&n);
                    if ui
                        .checkbox(&mut on, n.as_str())
                        .on_hover_text(t(cx, "cap.also_tip"))
                        .changed()
                    {
                        let mut also = s.also.clone();
                        also.retain(|a| *a != n);
                        if on {
                            also.push(n);
                        }
                        cmds.push(K::SetAlso(also));
                    }
                }
            });
            ui.end_row();
        });
        for fld in [Field::Pretrigger, Field::Threshold, Field::SaveTo, Field::Also] {
            problem_at(ui, cx, p, fld);
        }
        soft(ui, cx, &f, &s, cmds);
        // reductions, where the device keeps lines reduced
        if !f.reductions.is_empty() {
            ui.strong(t(cx, "cap.reductions"));
            egui::Grid::new("cap-red").num_columns(3).show(ui, |ui| {
                for l in s.lines.iter().filter(|l| l.on) {
                    let cur = s.reductions.iter().find(|r| r.line == l.id);
                    ui.label(&l.name);
                    egui::ComboBox::from_id_salt(("cap-red", &l.id))
                        .selected_text(cur.map(|r| r.kind.clone()).unwrap_or("–".into()))
                        .show_ui(ui, |ui| {
                            if ui.selectable_label(cur.is_none(), "–").clicked() {
                                cmds.push(K::SetReduction {
                                    line: l.id.clone(),
                                    reduction: None,
                                });
                            }
                            for k in &f.reductions {
                                if ui.selectable_label(cur.is_some_and(|r| r.kind == *k), k).clicked() {
                                    let every = cur.map(|r| r.every).unwrap_or(16);
                                    cmds.push(K::SetReduction {
                                        line: l.id.clone(),
                                        reduction: Some((k.clone(), every)),
                                    });
                                }
                            }
                        });
                    if let Some(r) = cur {
                        let mut every = r.every;
                        if ui
                            .add(
                                egui::DragValue::new(&mut every)
                                    .clamp_existing_to_range(false)
                                    .range(2..=1 << 20)
                                    .prefix(format!("{} ", t(cx, "cap.every"))),
                            )
                            .changed()
                        {
                            cmds.push(K::SetReduction {
                                line: l.id.clone(),
                                reduction: Some((r.kind.clone(), every)),
                            });
                        }
                    } else {
                        ui.label("");
                    }
                    ui.end_row();
                }
            });
            problem_at(ui, cx, p, Field::Reductions);
        }
        options(ui, cx, &f, &s, cmds);
    });
    optional(ui, cx, &f, &s, cmds);
}

/// The device's channels: how many are taken and the fastest rate for that many, many at a time, each a button of a
/// grid by the device's own name for it (what it is recorded as on the pointer), its analog ones under them.
pub(crate) fn channels(ui: &mut egui::Ui, of: &Session, pal: &crate::theme::Pal, cmds: &mut Vec<K>) {
    let s = &of.capture.settings;
    let t = |k: &'static str| tr(k, of.lang);
    let main = s.main_lines();
    let on = main.iter().filter(|l| l.on).count();
    let q = of.quick();
    let q = q.iter().find(|q| q.kind == wireskein_view::quick::QuickKind::Channels);
    let taken = t("quick.taken")
        .replace("{on}", &on.to_string())
        .replace("{n}", &main.len().to_string());
    look::hint(
        ui,
        pal,
        &match q.and_then(|q| q.note.clone()) {
            Some(n) => format!("{taken} · {n}"),
            None => taken,
        },
    );
    ui.horizontal_wrapped(|ui| {
        for c in q.map(|q| &q.choices[..]).unwrap_or(&[]) {
            if ui.small_button(&c.label).clicked() {
                cmds.push(c.cmd.clone());
            }
        }
    });
    // as wide as the longest name, as many across as fit (eight at most: a byte a row)
    let font = egui::TextStyle::Monospace.resolve(ui.style());
    let painter = ui.painter().clone();
    let widest = |ls: &[wireskein_view::capture::LineChoice]| {
        ls.iter()
            .map(|l| painter.layout_no_wrap(l.id.clone(), font.clone(), pal.text).size().x)
            .fold(18.0_f32, f32::max)
            + 8.0
    };
    let (gap, room) = (4.0, ui.available_width());
    for (analog, lines) in [(false, &s.lines), (true, &s.analog)] {
        if lines.is_empty() {
            continue;
        }
        if analog {
            look::hint(ui, pal, t("cap.analog"));
        }
        let least = widest(lines);
        let across = (((room + gap) / (least + gap)).floor() as usize).clamp(1, 8);
        let across = [8, 4, 3, 2, 1].into_iter().find(|n| *n <= across).unwrap_or(1);
        let w = ((room + gap) / across as f32 - gap).clamp(least, 64.0);
        for row in lines.chunks(across) {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = gap;
                ui.spacing_mut().button_padding.x = 2.0;
                for l in row {
                    let text = RichText::new(&l.id)
                        .monospace()
                        .color(if l.on { pal.text } else { pal.dim });
                    let b = egui::Button::new(text)
                        .fill(if l.on { pal.on } else { pal.raise })
                        .selected(l.on);
                    let r = ui.add_sized([w, 24.0], b);
                    let r = if l.name.trim().is_empty() || l.name == l.id {
                        r
                    } else {
                        r.on_hover_text(&l.name)
                    };
                    if r.clicked() {
                        let (id, on) = (l.id.clone(), !l.on);
                        cmds.push(if analog {
                            K::SetAnalog { id, on }
                        } else {
                            K::SetLine { id, on }
                        });
                    }
                }
            });
        }
    }
}

/// What is not needed to capture, folded: the buses to look for, the channels' names, the pass conditions. What is
/// given (last time too) is said while it is folded, with a button that lets it go.
fn optional(ui: &mut egui::Ui, cx: &mut Ctx, f: &FormView, s: &wireskein_view::capture::Settings, cmds: &mut Vec<K>) {
    let pal = cx.u.pal;
    let given = wireskein_view::plan::given(s, cx.s.lang);
    let unfold = std::mem::take(&mut cx.t.capture.open_optional);
    let p = f.problem.as_ref().filter(|p| p.field == Field::Buses);
    look::folded(
        ui,
        &pal,
        "cap-optional",
        t(cx, "cap.optional"),
        given.as_deref(),
        unfold,
        |ui| {
            look::hint(ui, &pal, t(cx, "cap.optional_hint"));
            look::section(ui, &pal, t(cx, "cap.opt_buses"));
            buses(ui, cx, cmds);
            if !s.buses.is_empty()
                && ui
                    .button(t(cx, "cap.name_by_roles"))
                    .on_hover_text(t(cx, "cap.name_by_roles_tip"))
                    .clicked()
            {
                cmds.push(K::NameByRoles);
            }
            look::section(ui, &pal, t(cx, "cap.opt_names"));
            egui::Grid::new("cap-names").num_columns(2).show(ui, |ui| {
                for (analog, l) in s
                    .lines
                    .iter()
                    .map(|l| (false, l))
                    .chain(s.analog.iter().map(|l| (true, l)))
                    .filter(|(_, l)| l.on)
                {
                    ui.label(RichText::new(&l.id).monospace());
                    let mut name = if l.name == l.id { String::new() } else { l.name.clone() };
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut name)
                            .hint_text(&l.id)
                            .desired_width(150.0),
                    );
                    crate::panels::read_as(ui, &r, format!("{} {}", t(cx, "detail.name"), l.id));
                    if r.changed() {
                        let id = l.id.clone();
                        // empty: the device's own name
                        let name = if name.trim().is_empty() { id.clone() } else { name };
                        cmds.push(if analog {
                            K::NameAnalog { id, name }
                        } else {
                            K::NameLine { id, name }
                        });
                    }
                    ui.end_row();
                }
            });
            look::section(ui, &pal, t(cx, "cap.opt_conditions"));
            conditions(ui, cx, cmds);
        },
    );
    if let Some(p) = p {
        look::said(ui, pal.alert, &p.text, false);
    }
    if given.is_some() && ui.button(t(cx, "cap.forget")).clicked() {
        cmds.push(K::Forget);
    }
}

/// A line of the form chosen by its name.
fn line_combo(ui: &mut egui::Ui, id: &str, names: &[String], cur: &str) -> Option<String> {
    let mut out = None;
    egui::ComboBox::from_id_salt(id).selected_text(cur).show_ui(ui, |ui| {
        for n in names {
            if ui.selectable_label(n == cur, n).clicked() {
                out = Some(n.clone());
            }
        }
    });
    out
}

/// A length in samples or seconds, edited.
fn length_edit(ui: &mut egui::Ui, cx: &Ctx, l: Length, rate: u64) -> Option<Length> {
    let mut out = None;
    match l {
        Length::Samples(n) => {
            let mut n = n;
            if ui.add(egui::DragValue::new(&mut n).speed(100.0)).changed() {
                out = Some(Length::Samples(n));
            }
        }
        Length::Seconds(x) => {
            let mut x = x;
            if ui
                .add(
                    egui::DragValue::new(&mut x)
                        .speed(1e-5)
                        .max_decimals(9)
                        .clamp_existing_to_range(false)
                        .range(0.0..=86_400.0)
                        .suffix(" s"),
                )
                .changed()
            {
                out = Some(Length::Seconds(x));
            }
        }
    }
    let secs = matches!(l, Length::Seconds(_));
    if ui.selectable_label(!secs, t(cx, "cap.samples")).clicked() && secs {
        out = Some(Length::Samples(l.samples(rate)));
    }
    if ui.selectable_label(secs, t(cx, "cap.seconds")).clicked() && !secs {
        out = Some(Length::Seconds(l.seconds(rate)));
    }
    out
}

/// A stream's software trigger (a device that streams): none, or what it looks for - a pattern of the pattern
/// panel's pieces (per line a level and an edge, a width, stages), taken from the pattern search, a decoded value, a
/// spec written - the samples kept before and after each, how many windows; its spec shown as it reads.
fn soft(ui: &mut egui::Ui, cx: &mut Ctx, f: &FormView, s: &wireskein_view::capture::Settings, cmds: &mut Vec<K>) {
    if !f.soft {
        return;
    }
    let pal = cx.u.pal;
    let lang = cx.s.lang;
    ui.strong(t(cx, "soft.trigger")).on_hover_text(t(cx, "soft.hint"));
    let names: Vec<String> = s
        .lines
        .iter()
        .filter(|l| l.on)
        .map(|l| l.name.trim().to_string())
        .collect();
    let first = names.first().cloned().unwrap_or_default();
    let second = names.get(1).cloned().unwrap_or(first.clone());
    let cur = s.soft.clone();
    let kinds = [
        ("soft.none", None),
        ("soft.pattern", Some(SoftWhat::default())),
        (
            "soft.uart",
            Some(SoftWhat::Uart {
                line: first.clone(),
                baud: 115_200,
                value: "0x55".into(),
            }),
        ),
        (
            "soft.i2c",
            Some(SoftWhat::I2c {
                scl: first.clone(),
                sda: second.clone(),
                value: "0x50".into(),
            }),
        ),
        (
            "soft.spi",
            Some(SoftWhat::Spi {
                clk: first.clone(),
                data: second.clone(),
                cs: String::new(),
                mode: 0,
                value: "0xa5".into(),
            }),
        ),
        (
            "soft.spec",
            Some(SoftWhat::Spec(cur.as_ref().map(|c| c.what.spec()).unwrap_or_default())),
        ),
    ];
    ui.horizontal_wrapped(|ui| {
        for (key, what) in kinds {
            let on = match (&cur, &what) {
                (None, None) => true,
                (Some(c), Some(w)) => c.what.text_key() == w.text_key(),
                _ => false,
            };
            if ui.selectable_label(on, t(cx, key)).clicked() && !on {
                cmds.push(K::SetSoft(what.map(|w| SoftForm {
                    what: w,
                    ..*cur.clone().unwrap_or_default()
                })));
            }
        }
        if ui
            .button(t(cx, "soft.from_pattern"))
            .on_hover_text(t(cx, "soft.from_pattern_hint"))
            .clicked()
        {
            cmds.push(K::SoftFromPattern);
        }
    });
    let Some(form) = cur else { return };
    let set = |what: SoftWhat| {
        K::SetSoft(Some(SoftForm {
            what,
            ..(*form).clone()
        }))
    };
    match &form.what {
        SoftWhat::Pattern { pattern, stages } => {
            let wrap = |c: PatternCmd| Command::Capture(K::SoftPattern(c));
            let mut out: Vec<Command> = vec![];
            crate::tools::terms_grid(ui, cx, "soft-grid", &names, pattern, None, &wrap, &mut out);
            let w = pattern.width.clone();
            let cu = &mut cx.t.capture;
            let next =
                crate::tools::width_editor(ui, lang, "soft-width-of", &names, &w, &mut cu.soft_a, &mut cu.soft_b);
            if next != w {
                out.push(wrap(PatternCmd::Width(next)));
            }
            for (k, st) in stages.iter().enumerate() {
                let mut remove = false;
                ui.horizontal_wrapped(|ui| {
                    ui.label(format!("{} {}", tr("pattern.stage", lang), k + 2));
                    ui.label(tr("pattern.within", lang));
                    let text = cx.t.capture.soft_within.entry(k).or_insert_with(|| {
                        st.within
                            .map(|w| wireskein_view::time::fmt_time(w).replace(' ', ""))
                            .unwrap_or_default()
                    });
                    let r = ui.add(
                        egui::TextEdit::singleline(text)
                            .desired_width(80.0)
                            .hint_text(tr("pattern.any_time", lang)),
                    );
                    if r.lost_focus() {
                        let within = wireskein_view::time::parse_secs(text, false).filter(|w| *w > 0.0);
                        if within != st.within {
                            out.push(wrap(PatternCmd::StageWithin { stage: k, within }));
                        }
                    }
                    remove = ui
                        .small_button("×")
                        .on_hover_text(tr("pattern.remove_stage", lang))
                        .clicked();
                });
                if remove {
                    out.push(wrap(PatternCmd::RemoveStage(k)));
                    cx.t.capture.soft_within.clear();
                    continue;
                }
                crate::tools::terms_grid(
                    ui,
                    cx,
                    &format!("soft-stage-{k}"),
                    &names,
                    &st.pattern,
                    Some(k),
                    &wrap,
                    &mut out,
                );
            }
            if ui.button(tr("pattern.add_stage", lang)).clicked() {
                out.push(wrap(PatternCmd::AddStage));
            }
            cmds.extend(out.into_iter().filter_map(|c| match c {
                Command::Capture(k) => Some(k),
                _ => None,
            }));
        }
        SoftWhat::Uart { line, baud, value } => {
            ui.horizontal_wrapped(|ui| {
                if let Some(l) = line_combo(ui, "soft-uart-line", &names, line) {
                    cmds.push(set(SoftWhat::Uart {
                        line: l,
                        baud: *baud,
                        value: value.clone(),
                    }));
                }
                ui.label(t(cx, "soft.baud"));
                let mut b = *baud;
                if ui.add(egui::DragValue::new(&mut b).range(1..=100_000_000)).changed() {
                    cmds.push(set(SoftWhat::Uart {
                        line: line.clone(),
                        baud: b,
                        value: value.clone(),
                    }));
                }
                ui.label(t(cx, "soft.value"));
                let mut v = value.clone();
                if ui.add(egui::TextEdit::singleline(&mut v).desired_width(90.0)).changed() {
                    cmds.push(set(SoftWhat::Uart {
                        line: line.clone(),
                        baud: *baud,
                        value: v,
                    }));
                }
            });
        }
        SoftWhat::I2c { scl, sda, value } => {
            ui.horizontal_wrapped(|ui| {
                ui.label("SCL");
                if let Some(l) = line_combo(ui, "soft-i2c-scl", &names, scl) {
                    cmds.push(set(SoftWhat::I2c {
                        scl: l,
                        sda: sda.clone(),
                        value: value.clone(),
                    }));
                }
                ui.label("SDA");
                if let Some(l) = line_combo(ui, "soft-i2c-sda", &names, sda) {
                    cmds.push(set(SoftWhat::I2c {
                        scl: scl.clone(),
                        sda: l,
                        value: value.clone(),
                    }));
                }
                ui.label(t(cx, "soft.value"));
                let mut v = value.clone();
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut v)
                            .desired_width(90.0)
                            .hint_text("0x50/w"),
                    )
                    .changed()
                {
                    cmds.push(set(SoftWhat::I2c {
                        scl: scl.clone(),
                        sda: sda.clone(),
                        value: v,
                    }));
                }
            });
        }
        SoftWhat::Spi {
            clk,
            data,
            cs,
            mode,
            value,
        } => {
            let spi = |clk: &str, data: &str, cs: &str, mode: u8, value: &str| {
                set(SoftWhat::Spi {
                    clk: clk.into(),
                    data: data.into(),
                    cs: cs.into(),
                    mode,
                    value: value.into(),
                })
            };
            ui.horizontal_wrapped(|ui| {
                ui.label("CLK");
                if let Some(l) = line_combo(ui, "soft-spi-clk", &names, clk) {
                    cmds.push(spi(&l, data, cs, *mode, value));
                }
                ui.label("DATA");
                if let Some(l) = line_combo(ui, "soft-spi-data", &names, data) {
                    cmds.push(spi(clk, &l, cs, *mode, value));
                }
                ui.label("CS");
                let mut cs_names = vec![String::new()];
                cs_names.extend(names.iter().cloned());
                if let Some(l) = line_combo(ui, "soft-spi-cs", &cs_names, cs) {
                    cmds.push(spi(clk, data, &l, *mode, value));
                }
                ui.label(t(cx, "soft.mode"));
                for m in 0..4u8 {
                    if ui.selectable_label(*mode == m, m.to_string()).clicked() {
                        cmds.push(spi(clk, data, cs, m, value));
                    }
                }
                ui.label(t(cx, "soft.value"));
                let mut v = value.clone();
                if ui.add(egui::TextEdit::singleline(&mut v).desired_width(90.0)).changed() {
                    cmds.push(spi(clk, data, cs, *mode, &v));
                }
            });
        }
        SoftWhat::Spec(text) => {
            let mut v = text.clone();
            if ui
                .add(
                    egui::TextEdit::singleline(&mut v)
                        .desired_width(320.0)
                        .hint_text(t(cx, "soft.spec_hint")),
                )
                .changed()
            {
                cmds.push(set(SoftWhat::Spec(v)));
            }
        }
    }
    // the window kept around each, and how many
    let with = |g: &dyn Fn(&mut SoftForm)| {
        let mut x = (*form).clone();
        g(&mut x);
        K::SetSoft(Some(x))
    };
    ui.horizontal_wrapped(|ui| {
        ui.label(t(cx, "soft.before"));
        if let Some(l) = length_edit(ui, cx, form.pre, s.rate_hz) {
            cmds.push(with(&|x| x.pre = l));
        }
        ui.label(t(cx, "soft.after"));
        if let Some(l) = length_edit(ui, cx, form.post, s.rate_hz) {
            cmds.push(with(&|x| x.post = l));
        }
        ui.label(t(cx, "soft.windows"));
        let mut n = form.count;
        if ui
            .add(egui::DragValue::new(&mut n).range(0..=1_000_000))
            .on_hover_text(t(cx, "soft.windows_hint"))
            .changed()
        {
            cmds.push(with(&|x| x.count = n));
        }
    });
    ui.label(RichText::new(form.what.spec()).monospace().color(pal.dim).small());
}

/// The device's settings beyond the shared form, each drawn by its kind alone (no screen of a device's own): a
/// request's own fields by their names in the UI's language, a device's own by the label it gives; the device's
/// help on the pointer; reset to the default.
fn options(ui: &mut egui::Ui, cx: &Ctx, f: &FormView, s: &wireskein_view::capture::Settings, cmds: &mut Vec<K>) {
    use serde_json::{Value, json};
    use wireskein_capture::OptionKind;
    if f.options.is_empty() {
        return;
    }
    let pal = cx.u.pal;
    ui.strong(t(cx, "cap.options"));
    egui::Grid::new("cap-options").num_columns(3).show(ui, |ui| {
        for o in &f.options {
            let said = |words| wireskein_view::text_options::option_words(words, cx.s.lang);
            let (help, unit) = (said(&o.help), said(&o.unit));
            ui.label(said(&o.label)).on_hover_text(&*help);
            let set = s.options.get(&o.key);
            let cur = set.unwrap_or(&o.default);
            let put = |v: Value| K::SetOption {
                key: o.key.clone(),
                value: Some(v),
            };
            ui.horizontal(|ui| match &o.kind {
                OptionKind::Bool => {
                    let mut b = cur.as_bool().unwrap_or(false);
                    if ui.checkbox(&mut b, "").changed() {
                        cmds.push(put(json!(b)));
                    }
                }
                // (none given: said so, not shown as the least there is; pressed, a number to change)
                OptionKind::Int { .. } | OptionKind::Float { .. } if cur.is_null() => {
                    if ui
                        .small_button(t(cx, "cap.option_default"))
                        .on_hover_text(&*help)
                        .clicked()
                    {
                        cmds.push(put(match &o.kind {
                            OptionKind::Float { min, .. } => json!(min.max(0.0)),
                            OptionKind::Int { min, .. } => json!((*min).max(0)),
                            _ => Value::Null,
                        }));
                    }
                }
                OptionKind::Int { min, max } => {
                    let mut n = cur.as_i64().unwrap_or(*min);
                    if ui
                        .add(
                            egui::DragValue::new(&mut n)
                                .clamp_existing_to_range(false)
                                .range(*min..=*max)
                                .suffix(format!(" {unit}")),
                        )
                        .changed()
                    {
                        cmds.push(put(json!(n)));
                    }
                }
                OptionKind::Float { min, max } => {
                    let mut x = cur.as_f64().unwrap_or(*min);
                    // (a hundredth of what it is, that a wide range does not make it jump)
                    let speed = ((max - min) / 1000.0).min(x.abs().max(1.0) / 100.0);
                    if ui
                        .add(
                            egui::DragValue::new(&mut x)
                                .clamp_existing_to_range(false)
                                .range(*min..=*max)
                                .speed(speed)
                                .suffix(format!(" {unit}")),
                        )
                        .changed()
                    {
                        cmds.push(put(json!(x)));
                    }
                }
                OptionKind::Choice(cs) => {
                    egui::ComboBox::from_id_salt(("cap-opt", &o.key))
                        .selected_text(cur.as_str().unwrap_or("–"))
                        .show_ui(ui, |ui| {
                            for c in cs {
                                if ui.selectable_label(cur.as_str() == Some(c.as_str()), c).clicked() {
                                    cmds.push(put(json!(c)));
                                }
                            }
                        });
                }
                OptionKind::IntList { .. } => {
                    // a list as typed, comma between: "115200, 921600"
                    let mut text = cur
                        .as_array()
                        .map(|a| a.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(", "))
                        .unwrap_or_default();
                    let r = ui.add(
                        egui::TextEdit::singleline(&mut text)
                            .desired_width(160.0)
                            .hint_text(&*unit),
                    );
                    if r.changed() {
                        let v: Vec<Value> = text
                            .split([',', ' '])
                            .filter(|x| !x.trim().is_empty())
                            .map(|x| x.trim().parse::<i64>().map(|n| json!(n)).unwrap_or(json!(x.trim())))
                            .collect();
                        cmds.push(put(Value::Array(v)));
                    }
                }
            });
            if set.is_some() {
                if ui
                    .small_button("×")
                    .on_hover_text(t(cx, "cap.option_default"))
                    .clicked()
                {
                    cmds.push(K::SetOption {
                        key: o.key.clone(),
                        value: None,
                    });
                }
            } else {
                ui.label(RichText::new(t(cx, "cap.option_default")).color(pal.dim).small());
            }
            ui.end_row();
        }
    });
    problem_at(ui, cx, f.problem.as_ref(), Field::Options);
}

/// The capture running or the last one, at the top of the side (nothing before the first): why one could not start,
/// its state and numbers, what was lost, where it is kept; again as last time, "trigger now".
fn run(ui: &mut egui::Ui, cx: &mut Ctx, cmds: &mut Vec<K>) {
    let pal = cx.u.pal;
    let m = &cx.s.capture;
    let (capturing, reports) = (m.capturing(), m.reports());
    let key = |id: &str| {
        cx.s.keymap
            .keys_of(id)
            .first()
            .map(|k| k.to_string())
            .unwrap_or_default()
    };
    if let Some(p) = &m.refused {
        look::said(ui, pal.alert, &p.text, false);
    }
    if m.can_force() || m.last.is_some() && !capturing {
        ui.horizontal_wrapped(|ui| {
            if m.can_force()
                && ui
                    .button(t(cx, "cap.force"))
                    .on_hover_text(key("capture.force"))
                    .clicked()
            {
                cmds.push(K::ForceTrigger);
            }
            if m.last.is_some()
                && !capturing
                && ui
                    .button(
                        wireskein_view::command::info("capture.repeat")
                            .map(|c| c.label(cx.s.lang))
                            .unwrap_or_default(),
                    )
                    .on_hover_text(format!("{} ({})", t(cx, "tip.capture.repeat"), key("capture.repeat")))
                    .clicked()
            {
                cmds.push(K::RepeatLast);
            }
        });
    }
    let Some(pv) = m.progress() else { return };
    let r = m.run.clone().expect("a progress has its run");
    let running = matches!(pv.state, RunState::Queued | RunState::Running);
    let (state, color) = match &pv.state {
        RunState::Queued => (t(cx, "cap.state_queued").to_string(), pal.dim),
        RunState::Running => (t(cx, "cap.state_running").to_string(), pal.text),
        RunState::Done { lost: 0 } => (t(cx, "cap.state_done").to_string(), pal.pass),
        RunState::Done { .. } => (t(cx, "cap.state_done").to_string(), pal.fail),
        RunState::Failed(e) => (format!("{}: {e}", t(cx, "cap.state_failed")), pal.fail),
    };
    ui.horizontal_wrapped(|ui| {
        if running {
            ui.spinner();
        } else {
            look::dot(ui, color);
        }
        ui.label(RichText::new(state).color(color));
        if running && let Some(st) = pv.stage {
            ui.label(match st {
                wireskein_capture::driver::Stage::Taking => t(cx, "cap.stage_taking"),
                wireskein_capture::driver::Stage::Reading => t(cx, "cap.stage_reading"),
            });
        }
        if r.stopping && running {
            ui.label(RichText::new(t(cx, "cap.stopping")).color(pal.dim));
        }
        // once it is over, what it took in a word
        if matches!(pv.state, RunState::Done { .. }) {
            ui.label(RichText::new(format!("{} · {:.2} s", fmt_bytes(pv.bytes), pv.elapsed_s)).color(pal.dim));
        }
    });
    if running {
        if let Some(fr) = pv.fraction {
            ui.add(egui::ProgressBar::new(fr as f32).show_percentage());
        }
        look::row(ui, &pal, t(cx, "cap.elapsed"), &format!("{:.2} s", pv.elapsed_s));
        let bytes = match pv.of_bytes {
            Some(o) => format!("{} / {}", fmt_bytes(pv.bytes), fmt_bytes(o)),
            None => fmt_bytes(pv.bytes),
        };
        look::row(ui, &pal, t(cx, "cap.bytes"), &bytes);
        // what waits to be written, of what may; the most so far on the pointer
        look::row(
            ui,
            &pal,
            t(cx, "cap.backlog"),
            &format!("{} / {}", fmt_bytes(pv.backlog), fmt_bytes(pv.budget)),
        );
        ui.add(egui::ProgressBar::new(pv.backlog_fraction() as f32).desired_height(6.0))
            .on_hover_text(format!("{} {}", t(cx, "cap.backlog_max"), fmt_bytes(pv.backlog_max)));
    }
    if running || pv.losses > 0 {
        ui.horizontal(|ui| {
            ui.label(RichText::new(t(cx, "cap.losses")).color(pal.dim));
            ui.label(RichText::new(pv.losses.to_string()).color(if pv.losses > 0 { pal.fail } else { pal.text }));
        });
    }
    if matches!(pv.state, RunState::Queued | RunState::Running)
        && let Some(l) = &m.live
    {
        // the waveform drawn as it comes: following its end, or where it was put
        let mut follow = l.follow;
        ui.horizontal_wrapped(|ui| {
            if ui.checkbox(&mut follow, t(cx, "cap.follow")).changed() {
                cmds.push(K::FollowLive(follow));
            }
            if pv.live_missed > 0 {
                ui.label(
                    RichText::new(format!("{} {}", pv.live_missed, t(cx, "cap.live_missed")))
                        .color(pal.dim)
                        .small(),
                );
            }
        });
        ui.label(RichText::new(t(cx, "cap.live_next")).color(pal.dim).small());
    }
    if let RunState::Done { lost } = pv.state {
        if let Some(a) = m.ended_note(cx.s.lang) {
            ui.add(egui::Label::new(a).wrap());
        }
        if lost > 0 {
            ui.label(RichText::new(t(cx, "cap.lost")).color(pal.fail).strong());
            for l in &r.losses {
                let how = l.ticks.map(|n| format!(" ({n} ticks)")).unwrap_or_default();
                ui.label(RichText::new(format!("· {}{how}", l.reason)).color(pal.fail).small());
            }
            if let Some(a) = m.loss_advice(cx.s.lang) {
                ui.add(egui::Label::new(a).wrap());
            }
        }
        ui.horizontal_wrapped(|ui| match &r.saved {
            Some(p) => {
                ui.add(egui::Label::new(format!("{}: {p}", t(cx, "cap.saved_to"))).wrap());
            }
            None => {
                ui.label(RichText::new(t(cx, "cap.in_memory")).color(pal.alert));
                let memory =
                    cx.s.doc
                        .as_ref()
                        .is_some_and(|d| matches!(d.source, wireskein_view::document::Source::Memory(_)));
                if memory && ui.button(t(cx, "cap.save_as")).clicked() {
                    cx.t.prompt = Some(crate::app::save_recording_prompt(cx.s));
                }
            }
        });
    }
    if reports
        && ui
            .link(t(cx, "cap.report"))
            .on_hover_text(t(cx, "cap.report_tip"))
            .clicked()
    {
        cx.t.prompt = Some(crate::app::save_report_prompt());
    }
    // those taken beside it, whether it was taken itself or not
    if !r.beside.is_empty() {
        ui.label(t(cx, "cap.also_got"));
    }
    for b in &r.beside {
        let at = b.path.as_deref().unwrap_or(t(cx, "cap.state_failed"));
        ui.add(egui::Label::new(format!("{}: {at}", b.name)).wrap());
        if let Some(why) = &b.why {
            look::said(ui, pal.alert, why, false);
        }
    }
}

fn presets(ui: &mut egui::Ui, cx: &mut Ctx, cmds: &mut Vec<K>) {
    let pal = cx.u.pal;
    look::section(ui, &pal, t(cx, "cap.presets"));
    ui.horizontal_wrapped(|ui| {
        ui.label(t(cx, "cap.preset_save"));
        let r = ui.add(egui::TextEdit::singleline(&mut cx.t.capture.preset).desired_width(120.0));
        crate::panels::read_as(ui, &r, t(cx, "cap.preset_save"));
        if ui.button(t(cx, "ui.save")).clicked() && !cx.t.capture.preset.trim().is_empty() {
            cmds.push(K::SavePreset(cx.t.capture.preset.clone()));
        }
        if !cx.s.capture.presets.is_empty() && ui.button(t(cx, "cap.presets_export")).clicked() {
            cmds.push(K::ExportPresets);
        }
        if cx.u.dialogs
            && ui.button(t(cx, "cap.presets_import")).clicked()
            && let Some(f) = rfd::FileDialog::new().add_filter("JSON", &["json"]).pick_file()
        {
            match std::fs::read_to_string(&f) {
                Ok(text) => cmds.push(K::ImportPresets(text)),
                Err(e) => cx.u.message(format!("{}: {e}", f.display()), true),
            }
        }
    });
    for p in cx.s.capture.presets.clone() {
        ui.horizontal(|ui| {
            ui.label(&p.name);
            ui.label(RichText::new(&p.settings.source).color(cx.u.pal.dim).small());
            if ui.small_button(t(cx, "cap.load")).clicked() {
                cx.t.capture.source = Some(p.settings.source.clone());
                cmds.push(K::LoadPreset(p.name.clone()));
            }
            if ui.small_button("×").clicked() {
                cmds.push(K::RemovePreset(p.name.clone()));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_and_bytes_as_read() {
        assert_eq!(fmt_rate(200_000_000), "200 MS/s");
        assert_eq!(fmt_rate(2_500), "2.5 kS/s");
        assert_eq!(fmt_rate(12), "12 S/s");
        assert_eq!(fmt_bytes(1_500_000), "1.5 MB");
        assert_eq!(fmt_bytes(512), "512 B");
    }
}
