//! The automation panel (`wireskein_view::automation`): the rules as a table (on / off, the event, the condition,
//! the actions, how many times each acted and when last, its last log entry), a form to add one or put one in place
//! of another, the rules as a file. The core decides and acts (`Session::automate`, each frame in `App::logic`).

use crate::app::Ctx;
use eframe::egui::{self, RichText};
use wireskein_view::automation::{Action, AutoCmd, Event, Rule};
use wireskein_view::command::Command;

/// The rule being typed.
#[derive(Clone, Debug)]
pub struct AutoForm {
    pub name: String,
    pub on: Event,
    pub at_least: String,
    pub every: String,
    pub times: String,
    /// the condition on the measurements (`automation::parse_cond`; empty: none)
    pub when: String,
    pub then: Vec<Action>,
    /// the action being made: its kind (0 a command, 1 a save, 2 a mark, 3 a program, 4 a notice), the command
    /// chosen, the save's name, the program, its arguments (one a line: no shell splits them), its time (seconds),
    /// the notice's text
    pub kind: usize,
    pub command: String,
    pub save: String,
    pub program: String,
    pub args: String,
    pub timeout: String,
    pub notice: String,
    /// the rule it will replace (None: added)
    pub editing: Option<usize>,
}

impl Default for AutoForm {
    fn default() -> Self {
        AutoForm {
            name: String::new(),
            on: Event::CaptureEnd,
            at_least: String::new(),
            every: String::new(),
            times: String::new(),
            when: String::new(),
            then: vec![],
            kind: 0,
            command: "capture.repeat".into(),
            save: "{date}_{n}.wireskein".into(),
            program: String::new(),
            args: "{file}".into(),
            timeout: "60".into(),
            notice: "{event}: {count}".into(),
            editing: None,
        }
    }
}

impl AutoForm {
    /// The form filled from a rule (to edit it).
    pub fn of(r: &Rule, index: usize) -> AutoForm {
        let n = |x: Option<u64>| x.map(|x| x.to_string()).unwrap_or_default();
        AutoForm {
            name: r.name.clone(),
            on: r.on,
            at_least: n(r.at_least),
            every: n(r.every.map(u64::from)),
            times: n(r.times.map(u64::from)),
            when: r.when.clone().unwrap_or_default(),
            then: r.then.clone(),
            editing: Some(index),
            ..Default::default()
        }
    }

    /// The rule typed (a number that is not a whole one from 1: refused, with which).
    pub fn rule(&self, lang: wireskein_view::Lang) -> Result<Rule, String> {
        let num = |t: &str| -> Result<Option<u64>, String> {
            let t = t.trim();
            if t.is_empty() {
                return Ok(None);
            }
            t.parse::<u64>()
                .ok()
                .filter(|n| *n >= 1)
                .map(Some)
                .ok_or_else(|| format!("{}: {t}", wireskein_view::text::tr("auto.bad_number", lang)))
        };
        let small = |x: Option<u64>| x.map(|x| x.min(u64::from(u32::MAX)) as u32);
        Ok(Rule {
            name: self.name.trim().to_string(),
            on: self.on,
            at_least: num(&self.at_least)?,
            every: small(num(&self.every)?),
            times: small(num(&self.times)?),
            when: Some(self.when.trim().to_string()).filter(|w| !w.is_empty()),
            then: self.then.clone(),
            enabled: true,
        })
    }
}

fn tr<'k>(cx: &Ctx, k: &'k str) -> &'k str {
    wireskein_view::text::tr(k, cx.s.lang)
}

/// Unix seconds now.
pub fn unix_now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

pub fn show(ui: &mut egui::Ui, cx: &mut Ctx) {
    let mut cmds: Vec<AutoCmd> = vec![];
    let pal = cx.u.pal;
    ui.label(RichText::new(tr(cx, "auto.hint")).color(pal.dim).small());
    ui.add_space(4.0);
    let now = unix_now();
    // the rules
    if cx.s.auto.rules.is_empty() {
        ui.label(RichText::new(tr(cx, "auto.none")).color(pal.dim));
    }
    let rules = cx.s.auto.rules.clone();
    // a rule a block (the panel may be narrow: nothing past its edge, where a click would not reach)
    for (i, r) in rules.iter().enumerate() {
        let st = cx.s.auto.states.get(i).cloned().unwrap_or_default();
        let tx = cx.s.rule_texts(r);
        let name = if r.name.is_empty() {
            format!("#{}", i + 1)
        } else {
            r.name.clone()
        };
        ui.horizontal_wrapped(|ui| {
            let mut on = r.enabled;
            if ui.checkbox(&mut on, &name).changed() {
                cmds.push(AutoCmd::Enable { index: i, on });
            }
            if ui.small_button(tr(cx, "auto.edit")).clicked() {
                cx.t.tools.auto = AutoForm::of(r, i);
            }
            if ui.small_button("×").on_hover_text(&name).clicked() {
                cmds.push(AutoCmd::Remove(i));
                if cx.t.tools.auto.editing == Some(i) {
                    cx.t.tools.auto.editing = None;
                }
            }
        });
        ui.indent(("auto-rule", i), |ui| {
            let when = if tx.when.is_empty() {
                tx.event.clone()
            } else {
                format!("{} ({})", tx.event, tx.when)
            };
            ui.label(when);
            ui.label(format!("→ {}", tx.then));
            if cx.s.auto.runs_program(i) {
                ui.label(RichText::new(tr(cx, "auto.running")).color(pal.dim).small());
            }
            let fired = match r.times {
                Some(t) => format!("{} {}/{t}", tr(cx, "auto.fired"), st.fired),
                None => format!("{} {}", tr(cx, "auto.fired"), st.fired),
            };
            ui.horizontal_wrapped(|ui| {
                ui.label(fired);
                if let Some(t) = st.last {
                    ui.label(
                        RichText::new(format!(
                            "{} {:.0} {}",
                            tr(cx, "auto.last"),
                            (now - t).max(0.0),
                            tr(cx, "auto.ago")
                        ))
                        .color(pal.dim)
                        .small(),
                    );
                }
            });
            if let Some(e) = st.log.back() {
                ui.label(
                    RichText::new(&e.text)
                        .color(if e.ok { pal.dim } else { pal.fail })
                        .small(),
                )
                .on_hover_text(wireskein_view::automation::utc_stamp(e.at));
            }
        });
    }
    ui.separator();
    form(ui, cx, &mut cmds);
    ui.separator();
    ui.horizontal_wrapped(|ui| {
        if !cx.s.auto.rules.is_empty() && ui.button(tr(cx, "auto.export")).clicked() {
            cmds.push(AutoCmd::Export);
        }
        if cx.u.dialogs
            && ui.button(tr(cx, "auto.import")).clicked()
            && let Some(f) = rfd::FileDialog::new().add_filter("JSON", &["json"]).pick_file()
        {
            match std::fs::read_to_string(&f) {
                Ok(text) => cmds.push(AutoCmd::Import(text)),
                Err(e) => cx.u.message(format!("{}: {e}", f.display()), true),
            }
        }
        if cx.s.auto.states.iter().any(|s| !s.log.is_empty()) && ui.button(tr(cx, "auto.clear_log")).clicked() {
            cmds.push(AutoCmd::ClearLog);
        }
    });
    // the rules' notices by the system's notifications too (kept in the settings, every tab's)
    let mut sys = cx.s.auto.system_notices;
    if ui.checkbox(&mut sys, tr(cx, "auto.system_notices")).changed() {
        cmds.push(AutoCmd::SystemNotices(sys));
    }
    for c in cmds {
        cx.run(Command::Auto(c));
    }
}

/// The form of a rule: its name, event, condition and actions; added, or put in place of the one edited.
fn form(ui: &mut egui::Ui, cx: &mut Ctx, cmds: &mut Vec<AutoCmd>) {
    let lang = cx.s.lang;
    let commands = cx.s.auto_commands();
    let label_of = |id: &str| {
        commands
            .iter()
            .find(|c| c.0 == id)
            .map(|c| c.1.to_string())
            .unwrap_or_else(|| id.to_string())
    };
    let names = [
        tr(cx, "auto.name"),
        tr(cx, "auto.event"),
        tr(cx, "auto.at_least"),
        tr(cx, "auto.every"),
        tr(cx, "auto.times"),
        tr(cx, "auto.actions"),
        tr(cx, "auto.when"),
    ];
    let when_hint = tr(cx, "auto.when_hint").to_string();
    let ev_names: Vec<(Event, String)> = Event::ALL
        .iter()
        .map(|e| (*e, tr(cx, e.text_key()).to_string()))
        .collect();
    let kinds = [
        tr(cx, "auto.act_command").to_string(),
        tr(cx, "auto.act_save").to_string(),
        tr(cx, "auto.act_mark").to_string(),
        tr(cx, "auto.act_run").to_string(),
        tr(cx, "auto.act_notify").to_string(),
        tr(cx, "auto.act_sound").to_string(),
    ];
    let fields = [
        tr(cx, "auto.program").to_string(),
        tr(cx, "auto.args").to_string(),
        tr(cx, "auto.timeout").to_string(),
        tr(cx, "auto.run_hint").to_string(),
    ];
    let then_texts: Vec<String> = cx.t.tools.auto.then.iter().map(|a| cx.s.action_text(a)).collect();
    let f = &mut cx.t.tools.auto;
    let mut said = None;
    egui::Grid::new("auto-form").num_columns(2).show(ui, |ui| {
        ui.label(names[0]);
        let r = ui.add(egui::TextEdit::singleline(&mut f.name).desired_width(160.0));
        crate::panels::read_as(ui, &r, names[0]);
        ui.end_row();
        ui.label(names[1]);
        let cur = ev_names
            .iter()
            .find(|e| e.0 == f.on)
            .map(|e| e.1.clone())
            .unwrap_or_default();
        let r = egui::ComboBox::from_id_salt("auto-event")
            .selected_text(cur)
            .show_ui(ui, |ui| {
                for (e, n) in &ev_names {
                    ui.selectable_value(&mut f.on, *e, n);
                }
            });
        crate::panels::read_as(ui, &r.response, names[1]);
        ui.end_row();
        for (k, text) in [(2, &mut f.at_least), (3, &mut f.every), (4, &mut f.times)] {
            ui.label(names[k]);
            let r = ui.add(egui::TextEdit::singleline(text).desired_width(60.0));
            crate::panels::read_as(ui, &r, names[k]);
            ui.end_row();
        }
        ui.label(names[6]);
        let r = ui
            .add(egui::TextEdit::singleline(&mut f.when).desired_width(200.0))
            .on_hover_text(&when_hint);
        crate::panels::read_as(ui, &r, names[6]);
        ui.end_row();
        ui.label(names[5]);
        ui.vertical(|ui| {
            let mut drop = None;
            for (i, text) in then_texts.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(format!("{}. {text}", i + 1));
                    if ui.small_button("×").clicked() {
                        drop = Some(i);
                    }
                });
            }
            if let Some(i) = drop {
                f.then.remove(i);
            }
            // one under the other: the panel may be narrow (a row past its edge is not clicked)
            {
                let r = egui::ComboBox::from_id_salt("auto-kind")
                    .selected_text(kinds[f.kind].clone())
                    .show_ui(ui, |ui| {
                        for (i, k) in kinds.iter().enumerate() {
                            ui.selectable_value(&mut f.kind, i, k);
                        }
                    });
                crate::panels::read_as(ui, &r.response, names[5]);
                match f.kind {
                    0 => {
                        let r = egui::ComboBox::from_id_salt("auto-command")
                            .selected_text(label_of(&f.command))
                            .width(200.0)
                            .show_ui(ui, |ui| {
                                for (id, label) in &commands {
                                    ui.selectable_value(&mut f.command, id.to_string(), *label);
                                }
                            });
                        crate::panels::read_as(ui, &r.response, kinds[0].clone());
                    }
                    1 => {
                        let r = ui.add(egui::TextEdit::singleline(&mut f.save).desired_width(200.0));
                        crate::panels::read_as(ui, &r, kinds[1].clone());
                    }
                    3 => {
                        // the program and its arguments one a line: nothing splits them or reads them as a shell
                        ui.label(RichText::new(&fields[3]).small());
                        ui.label(&fields[0]);
                        let r = ui.add(egui::TextEdit::singleline(&mut f.program).desired_width(200.0));
                        crate::panels::read_as(ui, &r, fields[0].clone());
                        ui.label(&fields[1]);
                        let r = ui.add(
                            egui::TextEdit::multiline(&mut f.args)
                                .desired_width(200.0)
                                .desired_rows(3),
                        );
                        crate::panels::read_as(ui, &r, fields[1].clone());
                        ui.label(&fields[2]);
                        let r = ui.add(egui::TextEdit::singleline(&mut f.timeout).desired_width(60.0));
                        crate::panels::read_as(ui, &r, fields[2].clone());
                    }
                    4 => {
                        let r = ui.add(egui::TextEdit::singleline(&mut f.notice).desired_width(200.0));
                        crate::panels::read_as(ui, &r, kinds[4].clone());
                    }
                    _ => {}
                }
                if ui.button(wireskein_view::text::tr("auto.add_action", lang)).clicked() {
                    let a = match f.kind {
                        0 => Ok(Action::Command(f.command.clone())),
                        1 => Ok(Action::Save(f.save.trim().to_string())),
                        3 => f
                            .timeout
                            .trim()
                            .parse::<f64>()
                            .ok()
                            .filter(|t| *t > 0.0 && t.is_finite())
                            .map(|t| Action::Run {
                                program: f.program.trim().to_string(),
                                args: f.args.lines().map(str::to_string).filter(|a| !a.is_empty()).collect(),
                                timeout: t,
                            })
                            .ok_or_else(|| {
                                format!("{}: {}", fields[2], wireskein_view::text::tr("auto.bad_seconds", lang))
                            }),
                        4 => Ok(Action::Notify(f.notice.clone())),
                        5 => Ok(Action::Sound),
                        _ => Ok(Action::Mark),
                    };
                    match a {
                        Ok(a) => f.then.push(a),
                        Err(e) => said = Some(e),
                    }
                }
            }
        });
        ui.end_row();
    });
    ui.horizontal(|ui| {
        let key = if f.editing.is_some() {
            "auto.replace"
        } else {
            "auto.add"
        };
        if ui.button(wireskein_view::text::tr(key, lang)).clicked() {
            match f.rule(lang) {
                Ok(rule) => {
                    cmds.push(match f.editing {
                        Some(index) => AutoCmd::Replace { index, rule },
                        None => AutoCmd::Add(rule),
                    });
                    *f = AutoForm::default();
                }
                Err(e) => said = Some(e),
            }
        }
        if f.editing.is_some() && ui.button(wireskein_view::text::tr("auto.cancel", lang)).clicked() {
            *f = AutoForm::default();
        }
    });
    if let Some(e) = said {
        cx.u.message(e, true);
    }
}
