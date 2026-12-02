//! The capture panel (gui-study §18.3 step 3): the core's capture model drawn (wireskein_view::capture) - the
//! devices seen, one opened (its facts, how it is held, the files it needs), the form built from its caps with each
//! problem on its field, start / stop / again as last time, the progress as numbers and bars, the result (its
//! losses, where it is kept, save as), presets by name. Every change goes to the session as a command; the panel
//! keeps only what is being typed.
//!
//! Capture tasks (a listing, a device opened, a capture) run on a thread of their own each ([`CaptureThreads`]); the
//! app's tests run them in the frame.

use crate::app::{Ctx, Prompt, SaveWhat};
use eframe::egui::{self, RichText};
use std::sync::mpsc::{Receiver, Sender, channel};
use wireskein_view::Session;
use wireskein_view::capture::{
    CaptureCmd as K, CaptureMode, Field, FormView, Length, Problem, RunState, TaskKind, Trigger,
};
use wireskein_view::command::Command;
use wireskein_view::text::tr;

/// What the panel keeps while it is typed (the rest is the session's).
#[derive(Default)]
pub struct CaptureUi {
    /// the source typed (filled from the form's until it is edited)
    pub source: Option<String>,
    pub preset: String,
    /// the first listing asked for
    pub listed: bool,
}

/// Capture tasks on threads of their own (one each: a capture lasts as long as asked, and a device's listing or
/// opening may wait on it), given back to the frame.
pub struct CaptureThreads {
    /// the tasks given back, each with the key of the tab it came from, kept until that tab's turn
    done: Vec<(u64, wireskein_view::capture::CaptureTask)>,
    tx: Sender<(u64, wireskein_view::capture::CaptureTask)>,
    rx: Receiver<(u64, wireskein_view::capture::CaptureTask)>,
    ctx: Option<egui::Context>,
}

impl CaptureThreads {
    pub fn new(ctx: Option<egui::Context>) -> CaptureThreads {
        let (tx, rx) = channel();
        CaptureThreads {
            done: vec![],
            tx,
            rx,
            ctx,
        }
    }
    /// The tasks of the tab of key `key` given back (true when a capture's recording was opened); its queued ones
    /// started.
    pub fn pump(&mut self, key: u64, s: &mut Session) -> bool {
        let mut opened = false;
        self.done.extend(self.rx.try_iter());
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

/// A rate as a person reads it ("200 MHz", "2.5 kHz").
pub fn fmt_rate(hz: u64) -> String {
    let (v, unit) = if hz >= 1_000_000_000 {
        (hz as f64 / 1e9, "GHz")
    } else if hz >= 1_000_000 {
        (hz as f64 / 1e6, "MHz")
    } else if hz >= 1_000 {
        (hz as f64 / 1e3, "kHz")
    } else {
        (hz as f64, "Hz")
    };
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    format!("{s} {unit}")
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

/// The problem on a field, drawn under it.
fn problem_at(ui: &mut egui::Ui, cx: &Ctx, p: Option<&Problem>, f: Field) {
    if let Some(p) = p.filter(|p| p.field == f) {
        ui.label(RichText::new(format!("▲ {}", p.text)).color(cx.u.pal.warn).small());
    }
}

/// The panel.
pub fn show(ui: &mut egui::Ui, cx: &mut Ctx) {
    let pal = cx.u.pal;
    if let Some(why) = cx.s.capture.unavailable(cx.s.lang) {
        ui.label(RichText::new(why).color(pal.dim));
        return;
    }
    if !cx.u.capture.listed {
        cx.u.capture.listed = true;
        if !cx.s.capture.listed {
            cx.run(Command::Capture(K::Refresh));
        }
    }
    let mut cmds: Vec<K> = vec![];
    devices(ui, cx, &mut cmds);
    ui.separator();
    if cx.s.capture.device.is_some() {
        form(ui, cx, &mut cmds);
        ui.separator();
    }
    run(ui, cx, &mut cmds);
    ui.separator();
    presets(ui, cx, &mut cmds);
    for c in cmds {
        let save = matches!(c, K::Save { .. });
        if cx.run(Command::Capture(c)) && save {
            cx.u.message(t(cx, "msg.saved").to_string(), false);
        }
    }
}

fn devices(ui: &mut egui::Ui, cx: &mut Ctx, cmds: &mut Vec<K>) {
    let pal = cx.u.pal;
    let m = &cx.s.capture;
    ui.horizontal(|ui| {
        ui.strong(t(cx, "cap.devices"));
        if ui.small_button(t(cx, "cap.refresh")).clicked() {
            cmds.push(K::Refresh);
        }
        if m.busy_with(TaskKind::List) {
            ui.spinner();
            ui.label(RichText::new(t(cx, "cap.listing")).color(pal.dim).small());
        }
    });
    if m.listed && m.devices.is_empty() {
        ui.label(RichText::new(t(cx, "cap.none_found")).color(pal.dim));
    }
    let open_src = m.device.as_ref().map(|d| d.source.clone());
    for f in &m.devices {
        let on = open_src.as_deref() == Some(f.source.as_str());
        if ui
            .selectable_label(on, format!("{}  ·  {}", f.label, f.source))
            .clicked()
        {
            cx.u.capture.source = Some(f.source.clone());
            cmds.push(K::OpenDevice(f.source.clone()));
        }
    }
    for (kind, e) in &m.failures {
        let who = if kind.is_empty() {
            String::new()
        } else {
            format!("{kind}: ")
        };
        ui.label(
            RichText::new(format!("{who}{} — {e}", t(cx, "cap.kind_failed")))
                .color(pal.fail)
                .small(),
        );
    }
    ui.horizontal(|ui| {
        ui.label(t(cx, "cap.source"));
        let mut src =
            cx.u.capture
                .source
                .clone()
                .unwrap_or_else(|| cx.s.capture.settings.source.clone());
        let r = ui.add(
            egui::TextEdit::singleline(&mut src)
                .hint_text(t(cx, "cap.source_hint"))
                .desired_width(300.0),
        );
        if r.changed() {
            cx.u.capture.source = Some(src.clone());
        }
        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if (ui.button(t(cx, "cap.open")).clicked() || enter) && !src.trim().is_empty() {
            cmds.push(K::OpenDevice(src));
        }
    });
    let m = &cx.s.capture;
    if m.busy_with(TaskKind::Open) {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(RichText::new(t(cx, "cap.opening")).color(pal.dim).small());
        });
    }
    if let Some(e) = &m.open_error {
        ui.label(RichText::new(format!("▲ {e}")).color(pal.fail));
    }
    if let Some(d) = &m.device {
        egui::CollapsingHeader::new(format!("{} · {}", t(cx, "cap.facts"), d.source))
            .id_salt("cap-facts")
            .default_open(false)
            .show(ui, |ui| {
                egui::Grid::new("cap-facts-grid")
                    .num_columns(2)
                    .striped(true)
                    .show(ui, |ui| {
                        for (k, v) in &d.facts {
                            ui.label(k);
                            ui.label(match v {
                                serde_json::Value::String(s) => s.clone(),
                                x => x.to_string(),
                            });
                            ui.end_row();
                        }
                        ui.label(t(cx, "cap.hold"));
                        ui.label(match &d.hold {
                            wireskein_capture::Hold::None => t(cx, "cap.hold_none").to_string(),
                            wireskein_capture::Hold::Lease { owner, ms } => {
                                format!("{} ({owner}, {ms} ms)", t(cx, "cap.hold_lease"))
                            }
                            wireskein_capture::Hold::Lock { what } => format!("{} ({what})", t(cx, "cap.hold_lock")),
                        });
                        ui.end_row();
                    });
            });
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

    // the lines: on, the device's id, the name recorded
    ui.horizontal(|ui| {
        ui.strong(t(cx, "cap.lines"));
        if ui.small_button(t(cx, "cap.all")).clicked() {
            cmds.push(K::AllLines(true));
        }
        if ui.small_button(t(cx, "cap.none")).clicked() {
            cmds.push(K::AllLines(false));
        }
        let n = s.lines.iter().filter(|l| l.on).count();
        ui.label(RichText::new(format!("{n} / {}", s.lines.len())).color(pal.dim).small());
    });
    egui::Grid::new("cap-lines")
        .num_columns(3)
        .striped(true)
        .show(ui, |ui| {
            for l in &s.lines {
                let mut on = l.on;
                if ui.checkbox(&mut on, "").changed() {
                    cmds.push(K::SetLine { id: l.id.clone(), on });
                }
                ui.label(RichText::new(&l.id).monospace());
                let mut name = l.name.clone();
                if ui
                    .add(egui::TextEdit::singleline(&mut name).desired_width(120.0))
                    .changed()
                {
                    cmds.push(K::NameLine { id: l.id.clone(), name });
                }
                ui.end_row();
            }
        });
    // the analog lines, where the device has them
    if !s.analog.is_empty() {
        ui.strong(t(cx, "cap.analog"));
        egui::Grid::new("cap-analog")
            .num_columns(3)
            .striped(true)
            .show(ui, |ui| {
                for l in &s.analog {
                    let mut on = l.on;
                    if ui.checkbox(&mut on, "").changed() {
                        cmds.push(K::SetAnalog { id: l.id.clone(), on });
                    }
                    ui.label(RichText::new(&l.id).monospace());
                    let mut name = l.name.clone();
                    if ui
                        .add(egui::TextEdit::singleline(&mut name).desired_width(120.0))
                        .changed()
                    {
                        cmds.push(K::NameAnalog { id: l.id.clone(), name });
                    }
                    ui.end_row();
                }
            });
    }
    problem_at(ui, cx, p, Field::Lines);

    egui::Grid::new("cap-form").num_columns(2).show(ui, |ui| {
        // the mode
        ui.label(t(cx, "cap.mode"));
        ui.horizontal(|ui| {
            for m in &f.modes {
                if ui.selectable_label(s.mode == *m, t(cx, m.text_key())).clicked() && s.mode != *m {
                    cmds.push(K::SetMode(*m));
                }
            }
        });
        ui.end_row();
        // the rate: the device's list, or steps up to the fastest
        ui.label(t(cx, "cap.rate"));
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
                let mut hz = s.rate_hz;
                if ui
                    .add(
                        egui::DragValue::new(&mut hz)
                            .clamp_existing_to_range(false)
                            .range(1..=f.rate_max.unwrap_or(u64::MAX))
                            .suffix(" Hz"),
                    )
                    .changed()
                {
                    cmds.push(K::SetRate(hz));
                }
            }
            if let Some(m) = f.rate_max {
                ui.label(
                    RichText::new(format!("{} {}", t(cx, "cap.rate_max"), fmt_rate(m)))
                        .color(pal.dim)
                        .small(),
                );
            }
        });
        ui.end_row();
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
            if let Some(m) = f.max_samples {
                ui.label(
                    RichText::new(format!("{} {m}", t(cx, "cap.max_samples")))
                        .color(pal.dim)
                        .small(),
                );
            }
        });
        ui.end_row();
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
        // the trigger, where the device has one: on a logic line, or on an analog line at a voltage
        if !f.triggers.is_empty() || !f.analog_triggers.is_empty() {
            ui.label(t(cx, "cap.trigger"));
            ui.horizontal(|ui| {
                let cur = s.trigger.clone();
                let analog = cur.as_ref().is_some_and(|c| s.analog.iter().any(|l| l.id == c.line));
                let kinds = if analog { &f.analog_triggers } else { &f.triggers };
                let shown = match &cur {
                    Some(tr) => s
                        .lines
                        .iter()
                        .chain(s.analog.iter())
                        .find(|l| l.id == tr.line)
                        .map(|l| format!("{} ({})", l.name, l.id))
                        .unwrap_or(tr.line.clone()),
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
                    });
                if analog {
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
                        .desired_width(260.0),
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
    });
    for fld in [
        Field::Mode,
        Field::Rate,
        Field::Length,
        Field::Segments,
        Field::Trigger,
        Field::Pretrigger,
        Field::Threshold,
        Field::SaveTo,
    ] {
        problem_at(ui, cx, p, fld);
    }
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
            let key = format!("opt.{}", o.key);
            let label = wireskein_view::text::tr(&key, cx.s.lang);
            let label = if label == key { o.label.as_str() } else { label };
            ui.label(label).on_hover_text(&o.help);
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
                OptionKind::Int { min, max } => {
                    if cur.is_null() {
                        if ui
                            .small_button(t(cx, "cap.option_default"))
                            .on_hover_text(&o.help)
                            .clicked()
                        {
                            cmds.push(put(json!((*min).max(0))));
                        }
                    } else {
                        let mut n = cur.as_i64().unwrap_or(*min);
                        if ui
                            .add(
                                egui::DragValue::new(&mut n)
                                    .clamp_existing_to_range(false)
                                    .range(*min..=*max)
                                    .suffix(format!(" {}", o.unit)),
                            )
                            .changed()
                        {
                            cmds.push(put(json!(n)));
                        }
                    }
                }
                OptionKind::Float { min, max } => {
                    let mut x = cur.as_f64().unwrap_or(*min);
                    if ui
                        .add(
                            egui::DragValue::new(&mut x)
                                .clamp_existing_to_range(false)
                                .range(*min..=*max)
                                .speed((max - min) / 1000.0)
                                .suffix(format!(" {}", o.unit)),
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
                            .hint_text(&o.unit),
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

fn run(ui: &mut egui::Ui, cx: &mut Ctx, cmds: &mut Vec<K>) {
    let pal = cx.u.pal;
    let m = &cx.s.capture;
    let ready = m.device.is_some() && m.form(cx.s.lang).problem.is_none();
    let capturing = m.capturing();
    let key = |id: &str| {
        cx.s.keymap
            .keys_of(id)
            .first()
            .map(|k| format!("  {k}"))
            .unwrap_or_default()
    };
    ui.horizontal(|ui| {
        if ui
            .add_enabled(
                ready && !capturing,
                egui::Button::new(RichText::new(format!("● {}", t(cx, "cap.start"))).strong()),
            )
            .on_hover_text(key("capture.start"))
            .clicked()
        {
            cmds.push(K::Start);
        }
        if ui
            .add_enabled(capturing, egui::Button::new(format!("■ {}", t(cx, "cap.stop"))))
            .on_hover_text(key("capture.stop"))
            .clicked()
        {
            cmds.push(K::Stop);
        }
        if ui
            .add_enabled(
                m.last.is_some() && !capturing,
                egui::Button::new(format!("▶▶ {}", t(cx, "cap.repeat"))),
            )
            .on_hover_text(key("capture.repeat"))
            .clicked()
        {
            cmds.push(K::RepeatLast);
        }
    });
    if let Some(p) = &m.refused {
        ui.label(RichText::new(format!("▲ {}", p.text)).color(pal.warn));
    }
    let Some(pv) = m.progress() else { return };
    let r = m.run.clone().expect("a progress has its run");
    let (state, color) = match &pv.state {
        RunState::Queued => (t(cx, "cap.state_queued").to_string(), pal.dim),
        RunState::Running => (t(cx, "cap.state_running").to_string(), pal.accent),
        RunState::Done { lost: 0 } => (t(cx, "cap.state_done").to_string(), pal.pass),
        RunState::Done { .. } => (t(cx, "cap.state_done").to_string(), pal.fail),
        RunState::Failed(e) => (format!("{}: {e}", t(cx, "cap.state_failed")), pal.fail),
    };
    ui.horizontal_wrapped(|ui| {
        if matches!(pv.state, RunState::Queued | RunState::Running) {
            ui.spinner();
        }
        ui.label(RichText::new(state).color(color).strong());
        if let Some(st) = pv.stage {
            ui.label(match st {
                wireskein_capture::driver::Stage::Taking => t(cx, "cap.stage_taking"),
                wireskein_capture::driver::Stage::Reading => t(cx, "cap.stage_reading"),
            });
        }
        if r.stopping && matches!(pv.state, RunState::Queued | RunState::Running) {
            ui.label(RichText::new(t(cx, "cap.stopping")).color(pal.dim));
        }
        ui.label(RichText::new(&r.settings.source).color(pal.dim).small());
    });
    if let Some(fr) = pv.fraction {
        ui.add(egui::ProgressBar::new(fr as f32).show_percentage());
    }
    egui::Grid::new("cap-progress")
        .num_columns(2)
        .striped(true)
        .show(ui, |ui| {
            ui.label(t(cx, "cap.elapsed"));
            ui.label(format!("{:.2} s", pv.elapsed_s));
            ui.end_row();
            ui.label(t(cx, "cap.bytes"));
            ui.label(match pv.of_bytes {
                Some(o) => format!("{} / {}", fmt_bytes(pv.bytes), fmt_bytes(o)),
                None => fmt_bytes(pv.bytes),
            });
            ui.end_row();
            ui.label(t(cx, "cap.backlog"));
            ui.horizontal(|ui| {
                ui.add(
                    egui::ProgressBar::new(pv.backlog_fraction() as f32)
                        .desired_width(140.0)
                        .text(format!("{} / {}", fmt_bytes(pv.backlog), fmt_bytes(pv.budget))),
                );
                ui.label(
                    RichText::new(format!("{} {}", t(cx, "cap.backlog_max"), fmt_bytes(pv.backlog_max)))
                        .color(pal.dim)
                        .small(),
                );
            });
            ui.end_row();
            ui.label(t(cx, "cap.losses"));
            ui.label(
                RichText::new(pv.losses.to_string())
                    .color(if pv.losses > 0 { pal.fail } else { pal.text })
                    .strong(),
            );
            ui.end_row();
        });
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
        if lost > 0 {
            ui.label(RichText::new(t(cx, "cap.lost")).color(pal.fail).strong());
            for l in &r.losses {
                let how = l.ticks.map(|n| format!(" ({n} ticks)")).unwrap_or_default();
                ui.label(RichText::new(format!("· {}{how}", l.reason)).color(pal.fail).small());
            }
        }
        ui.horizontal(|ui| match &r.saved {
            Some(p) => {
                ui.label(format!("{}: {p}", t(cx, "cap.saved_to")));
            }
            None => {
                ui.label(RichText::new(t(cx, "cap.in_memory")).color(pal.warn));
                let memory =
                    cx.s.doc
                        .as_ref()
                        .is_some_and(|d| matches!(d.source, wireskein_view::document::Source::Memory(_)));
                if memory && ui.button(t(cx, "cap.save_as")).clicked() {
                    let name = r.settings.source.replace(|c: char| !c.is_ascii_alphanumeric(), "-");
                    cx.u.prompt = Some(Prompt::Save {
                        what: SaveWhat::Recording,
                        path: crate::app::default_dir()
                            .join(format!("{}.wireskein", name.trim_matches('-')))
                            .to_string_lossy()
                            .into(),
                    });
                }
            }
        });
    }
}

fn presets(ui: &mut egui::Ui, cx: &mut Ctx, cmds: &mut Vec<K>) {
    ui.strong(t(cx, "cap.presets"));
    ui.horizontal(|ui| {
        ui.label(t(cx, "cap.preset_save"));
        ui.add(egui::TextEdit::singleline(&mut cx.u.capture.preset).desired_width(160.0));
        if ui.button(t(cx, "ui.save")).clicked() && !cx.u.capture.preset.trim().is_empty() {
            cmds.push(K::SavePreset(cx.u.capture.preset.clone()));
        }
    });
    for p in cx.s.capture.presets.clone() {
        ui.horizontal(|ui| {
            ui.label(&p.name);
            ui.label(RichText::new(&p.settings.source).color(cx.u.pal.dim).small());
            if ui.small_button(t(cx, "cap.load")).clicked() {
                cx.u.capture.source = Some(p.settings.source.clone());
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
        assert_eq!(fmt_rate(200_000_000), "200 MHz");
        assert_eq!(fmt_rate(2_500), "2.5 kHz");
        assert_eq!(fmt_rate(12), "12 Hz");
        assert_eq!(fmt_bytes(1_500_000), "1.5 MB");
        assert_eq!(fmt_bytes(512), "512 B");
    }
}
