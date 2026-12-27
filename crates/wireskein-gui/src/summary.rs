//! "Results": what a recording gave, top to bottom, as the core orders it (`results`): a line that says how it
//! went, the verdict where something judges it, the buses found, how well they read, the recording's state, the way
//! to set conditions. A row leads to its place (a bus: chosen, the waveform and the results list on its first item).
//! Brought forward when a recording is opened or captured (`bring_forward`).

use crate::app::{Ctx, Tab};
use crate::look;
use eframe::egui;
use egui_dock::DockState;
use wireskein_view::command::Command;
use wireskein_view::detail::Subject;
use wireskein_view::results::Results;
use wireskein_view::summary::{self, Row, Target};
use wireskein_view::text::tr;

/// Rows with a dot each, a click leading where they do.
fn rows(ui: &mut egui::Ui, cx: &Ctx, rows: &[Row], cmds: &mut Vec<Command>) {
    let pal = cx.u.pal;
    for (i, r) in rows.iter().enumerate() {
        ui.push_id((r.section.text_key(), i), |ui| {
            if look::said(ui, pal.level(r.level), &r.text, r.go.is_some())
                && let Some(go) = &r.go
            {
                cmds.push(Command::ShowSummaryTarget(go.clone()));
            }
            if let Some(rate) = r.rate_hz
                && ui.button(tr("summary.capture_at", cx.s.lang)).clicked()
            {
                cmds.push(Command::CaptureAtRate { rate_hz: rate });
            }
        });
    }
}

/// The panel.
pub fn show(ui: &mut egui::Ui, cx: &mut Ctx) {
    let pal = cx.u.pal;
    let lang = cx.s.lang;
    let t = |k: &'static str| tr(k, lang);
    let r = Results::of(cx.s);
    let mut cmds: Vec<Command> = vec![];
    look::title(ui, t("results.title"));
    ui.add_space(4.0);
    egui::Frame::NONE
        .fill(pal.raise)
        .corner_radius(6.0)
        .inner_margin(egui::Margin::symmetric(10, 7))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            look::said(ui, pal.level(r.level), &r.headline, false);
        });
    // the verdict: only where something judges the recording
    if !r.verdict.is_empty() || cx.s.run.is_some() {
        look::section(ui, &pal, t("summary.verdict"));
        rows(ui, cx, &r.verdict, &mut cmds);
        if cx.s.run.is_some() || cx.s.sections_recorded() {
            run_rows(ui, cx, &mut cmds);
        }
    }
    if cx.s.doc.is_some() {
        look::section(ui, &pal, t("panel.claims"));
        buses(ui, cx, &r, &mut cmds);
        if !r.quality.is_empty() {
            look::section(ui, &pal, t("summary.quality"));
            rows(ui, cx, &r.quality, &mut cmds);
        }
        look::section(ui, &pal, t("summary.recording"));
        rows(ui, cx, &r.recording, &mut cmds);
        if let Some(a) = &r.advice {
            ui.add(egui::Label::new(a).wrap());
        }
        if r.offer_conditions {
            look::section(ui, &pal, t("summary.verdict"));
            look::hint(ui, &pal, t("results.conditions_none"));
            if ui.button(t("results.set_conditions")).clicked() {
                cx.t.capture.open_optional = true;
                cx.t.tabs_wanted.push(Tab::Capture);
            }
        }
    }
    for c in cmds {
        let to_list = matches!(
            &c,
            Command::ShowSummaryTarget(Target::Bus { .. } | Target::Findings { .. })
        );
        let rate = match &c {
            Command::CaptureAtRate { rate_hz } => Some(*rate_hz),
            _ => None,
        };
        if !cx.run(c) {
            continue;
        }
        if let Some(r) = rate {
            let m = t("summary.rate_set").replace("{rate}", &summary::fmt_rate(r as f64));
            cx.u.message(m, false);
        }
        if to_list && let Some(l) = cx.s.lists.first().map(|l| l.id.0) {
            cx.t.tabs_wanted.push(Tab::List(l));
        }
    }
}

/// The run's sections (or the verdicts the recording keeps) that did not pass, a line each; all of them in the
/// table under the waveform.
fn run_rows(ui: &mut egui::Ui, cx: &mut Ctx, cmds: &mut Vec<Command>) {
    let pal = cx.u.pal;
    let lang = cx.s.lang;
    let t = |k: &'static str| tr(k, lang);
    if cx.s.run.is_some() && cx.s.run_progress().is_some() {
        look::hint(ui, &pal, t("ui.run_verifying"));
        ui.add(egui::ProgressBar::new(cx.s.run_progress().unwrap_or(0.0) as f32));
    }
    ui.horizontal_wrapped(|ui| {
        for id in ["run.prev_ng", "run.next_ng"] {
            let mark = if id == "run.next_ng" { "NG ▶" } else { "◀ NG" };
            let name = wireskein_view::command::info(id).map(|c| c.label(lang)).unwrap_or(id);
            let b = ui.button(mark).on_hover_text(name);
            crate::panels::read_as(ui, &b, name);
            if b.clicked()
                && let Some(c) = cx.s.command_for(id)
            {
                cmds.push(c);
            }
        }
        if ui.button(t("results.run_table")).clicked() {
            cx.t.tabs_wanted.push(Tab::Run);
        }
    });
}

/// The buses found: a line each (a click chooses it), what the user said of the reading, a bus added by hand; the
/// compared recording's under its name.
pub fn buses(ui: &mut egui::Ui, cx: &mut Ctx, r: &Results, cmds: &mut Vec<Command>) {
    let pal = cx.u.pal;
    let lang = cx.s.lang;
    let t = |k: &'static str| tr(k, lang);
    if let Some(n) = &r.no_buses {
        look::said(ui, pal.level(n.level), &n.text, false);
    }
    for n in &r.lines {
        look::said(ui, pal.level(n.level), &n.text, false);
    }
    let chosen = match cx.s.subject() {
        Subject::Bus(i) => Some(i),
        Subject::Item(it) => Some(it.claim),
        _ => None,
    };
    for b in &r.buses {
        let sure = b.level == summary::Level::Ok;
        let resp = look::Item {
            on: chosen == Some(b.claim),
            dot: Some(pal.level(b.level)),
            name: &b.name,
            detail: &b.lines,
            value: &b.value,
            value_color: (!sure).then_some(pal.text),
            warn: b.warn.as_deref(),
            ..Default::default()
        }
        .show(ui, &pal);
        if resp.clicked() {
            cmds.push(Command::ShowSummaryTarget(Target::Bus { claim: b.claim }));
        }
        let mut act = None;
        resp.context_menu(|ui| {
            act = crate::steer::claim_menu(ui, lang, &format!("{} ({})", b.name, b.lines));
            if ui
                .button(t("results.name_lines"))
                .on_hover_text(t("results.name_lines_tip"))
                .clicked()
            {
                cmds.push(Command::NameByRoles(b.claim));
                ui.close();
            }
        });
        if let Some(a) = act {
            crate::steer::act(cx, b.claim, a);
        }
    }
    ui.horizontal_wrapped(|ui| {
        if ui.button(t("results.add_bus")).clicked() {
            cx.t.tabs_wanted.push(Tab::Decode);
        }
        if ui.button(t("ui.analyze_again")).clicked()
            && let Some(c) = cx.s.command_for("analysis.run")
        {
            cmds.push(c);
        }
    });
    if !cx.s.hints.is_empty() || !cx.s.manual.is_empty() {
        crate::steer::hint_chips(ui, cx);
        if !cx.s.manual.is_empty() {
            look::hint(ui, &pal, t("ui.manual_note"));
        }
    }
    crate::panels::reference_claims(ui, cx);
}

/// The results brought forward when a recording was opened or captured since the last frame (not another part of it,
/// nor it read again or saved: `summary::opened_anew`), in any tab's parts; in a dock of the user's own only where
/// they have it. The details begin with the recording.
pub fn bring_forward(cx: &mut Ctx, dock: &mut DockState<Tab>) {
    let now = summary::opened_key(cx.s);
    if summary::opened_anew(&cx.t.summary_seen, &now) {
        if cx.u.fixed {
            // the line of results says how it went; the list under the waveform in front of a tool opened for the
            // recording before
            cx.t.shell.under = None;
            // (the lists folded stay folded: the line of results is there)
            cx.t.shell.bottom_seen = wireskein_view::ribbon::Bottom::Results;
            cx.s.screen.bottom = wireskein_view::ribbon::Bottom::Results;
        } else if dock.find_tab(&Tab::Summary).is_some() {
            crate::shell::show_in(cx, dock, Tab::Summary);
        }
    }
    cx.t.summary_seen = now;
}
