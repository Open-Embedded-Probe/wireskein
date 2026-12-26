//! The one line of results at the right of the ribbon's tabs (docs/design.md §6; the core's `results::ResultLine`):
//! the headline, the buses found while the lists below are folded (open, they are there), the problems only when there are any, "Add a bus" and "Analyze again",
//! and at the right the recording in a few words. Quiet when all is well: only a problem has a colour that stands
//! out. While a capture runs it says, in the results' place, the time run, the rate, what was taken, the backlog,
//! and has "Stop".

use crate::app::{Ctx, Tab};
use crate::look;
use eframe::egui::{self, Rect, RichText, Stroke, vec2};
use wireskein_view::capture::CaptureCmd;
use wireskein_view::command::Command;
use wireskein_view::plan::fill;
use wireskein_view::results::{LineRoom, Live, ResultLine, fit_chips, fit_line};
use wireskein_view::summary::{Level, Target};
use wireskein_view::text::tr;

/// Its height as a row of its own (`LINE_BESIDE_TABS`).
pub const HEIGHT: f32 = 32.0;

fn t<'k>(cx: &Ctx, k: &'k str) -> &'k str {
    tr(k, cx.s.lang)
}

/// The width a text takes as a chip.
fn chip_w(ui: &egui::Ui, text: &str) -> f32 {
    let font = egui::TextStyle::Body.resolve(ui.style());
    ui.painter()
        .layout_no_wrap(text.to_string(), font, egui::Color32::WHITE)
        .size()
        .x
        + 26.0
}

pub fn show(ui: &mut egui::Ui, cx: &mut Ctx, rect: Rect) {
    let line = cx.s.result_line();
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(rect.shrink2(vec2(10.0, 3.0)))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
        |ui| match &line.live {
            Some(live) => capturing(ui, cx, live),
            None => results(ui, cx, &line),
        },
    );
}

/// A capture running: how it goes, and "Stop".
fn capturing(ui: &mut egui::Ui, cx: &mut Ctx, l: &Live) {
    let pal = cx.u.pal;
    let mut cmds = vec![];
    ui.spinner();
    ui.label(RichText::new(&l.state).strong());
    let fact = |ui: &mut egui::Ui, name: &str, value: &str| {
        ui.add_space(6.0);
        if !name.is_empty() {
            ui.label(RichText::new(name).color(pal.dim).small());
        }
        ui.label(RichText::new(value).monospace());
    };
    fact(ui, t(cx, "cap.elapsed"), &l.elapsed);
    fact(ui, "", &l.rate);
    fact(ui, t(cx, "rl.taken"), &l.taken);
    fact(ui, t(cx, "rl.backlog"), &l.backlog);
    ui.add(
        egui::ProgressBar::new(l.backlog_fraction as f32)
            .desired_width(60.0)
            .desired_height(6.0),
    );
    if let Some(f) = l.fraction {
        ui.add(egui::ProgressBar::new(f as f32).desired_width(90.0).show_percentage());
    }
    if l.losses > 0 {
        let text = fill(t(cx, "rl.lost"), &[("n", l.losses.to_string())]);
        ui.label(RichText::new(text).color(pal.fail).strong());
    }
    if l.stopping {
        ui.label(RichText::new(t(cx, "cap.stopping")).color(pal.dim));
    }
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let b = look::stop_button(&format!("■ {}", t(cx, "quick.stop")), &pal);
        let r = ui.add(b);
        crate::panels::read_as(ui, &r, format!("{} ({})", t(cx, "quick.stop"), l.state));
        if r.clicked() {
            cmds.push(CaptureCmd::Stop);
        }
        if l.can_force && ui.button(t(cx, "rl.trigger_now")).clicked() {
            cmds.push(CaptureCmd::ForceTrigger);
        }
    });
    for c in cmds {
        cx.run(Command::Capture(c));
    }
}

/// What was found, in a line.
fn results(ui: &mut egui::Ui, cx: &mut Ctx, line: &ResultLine) {
    let pal = cx.u.pal;
    let has_doc = cx.s.doc.is_some();
    let mut cmds: Vec<Command> = vec![];
    // what is always there: the headline and the two actions; then the recording's facts at the right, and as
    // many buses and problems as the line has room for (the rest counted). What does not fit is left out, the
    // facts first; the headline alone is cut short, and only when the line cannot hold it with the actions
    let add = format!("＋ {}", t(cx, "rl.add_bus"));
    let again = wireskein_view::command::info("analysis.run")
        .map(|c| c.label(cx.s.lang))
        .unwrap_or("")
        .to_string();
    let width = |ui: &egui::Ui, text: &str, style: egui::TextStyle| {
        ui.painter()
            .layout_no_wrap(text.to_string(), style.resolve(ui.style()), egui::Color32::WHITE)
            .size()
            .x
    };
    let total = ui.available_width();
    let head_w = width(ui, &line.headline, egui::TextStyle::Body) * 1.06 + 26.0;
    let facts_w = width(ui, &line.facts, egui::TextStyle::Monospace) + 18.0;
    let more_w = chip_w(ui, &fill(t(cx, "rl.more_problems"), &[("n", "99".to_string())]));
    // what is always said in words (the view narrowed, the analysis of a range only, the active part offered,
    // markers hidden), each with its button: never left out for room
    let notes_w: f32 = line
        .notes
        .iter()
        .map(|n| width(ui, &n.text, egui::TextStyle::Body) + chip_w(ui, &n.action) + 18.0)
        .sum();
    let fixed = if has_doc {
        chip_w(ui, &add) + chip_w(ui, &again) + more_w + 12.0 + notes_w
    } else {
        0.0
    };
    // what is left out first is the core's (`results::fit_line`, `fit_chips`: the same on the web)
    let facts = fit_line(&LineRoom {
        total,
        head: head_w,
        fixed,
        facts: if line.facts.is_empty() { 0.0 } else { facts_w },
        ..Default::default()
    })
    .facts;
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        if facts {
            ui.add(egui::Label::new(RichText::new(&line.facts).color(pal.dim).monospace()).extend());
            ui.add_space(8.0);
        }
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            let room = ui.available_width();
            // being read: the mark that moves in the dot's place
            if line.working {
                ui.add(egui::Spinner::new().size(12.0));
            } else {
                look::dot(ui, pal.level(line.level));
            }
            let quiet = matches!(line.level, Level::Ok | Level::Dim | Level::Note);
            let head = RichText::new(&line.headline).strong();
            let head = if quiet { head } else { head.color(pal.level(line.level)) };
            let head_room = (room - fixed - 20.0).max(60.0);
            if head_w - 20.0 <= head_room {
                ui.add(egui::Label::new(head).extend());
            } else {
                ui.allocate_ui_with_layout(
                    vec2(head_room, ui.available_height()),
                    egui::Layout::left_to_right(egui::Align::Center),
                    |ui| ui.add(egui::Label::new(head).truncate()).on_hover_text(&line.headline),
                );
            }
            if !has_doc {
                return;
            }
            for n in &line.notes {
                ui.add_space(4.0);
                let offer = n.kind == wireskein_view::range::NoteKind::Offer;
                // (a second way back beside a note has no words of its own: `NoteKind::RowsThin`)
                if !n.text.is_empty() {
                    let text = RichText::new(&n.text);
                    ui.add(egui::Label::new(if offer { text.color(pal.dim) } else { text.strong() }).extend());
                }
                let r = ui.add(
                    egui::Button::new(&n.action)
                        .stroke(Stroke::new(1.0, pal.accent))
                        .corner_radius(10.0),
                );
                let said = if n.text.is_empty() {
                    n.action.clone()
                } else {
                    format!("{} ({})", n.action, n.text)
                };
                crate::panels::read_as(ui, &r, said);
                if r.clicked()
                    && let Some(c) = cx.s.command_for(n.command)
                {
                    cmds.push(c);
                }
            }
            let left = room - (ui.min_rect().width() + 8.0) - (fixed - notes_w);
            // the problems first to be kept: they are what is to be seen
            let problem_w: Vec<f32> = line.problems.iter().map(|p| chip_w(ui, &p.text) + 16.0).collect();
            // (the buses are the results list's chips: here only while the lists below are folded)
            let line_buses = if cx.s.lists_open() { &[][..] } else { &line.buses[..] };
            let bus_w: Vec<f32> = line_buses.iter().map(|b| chip_w(ui, &b.chip())).collect();
            let (shown_problems, shown_buses, hidden) = fit_chips(left, &problem_w, &bus_w);
            let problems: Vec<_> = shown_problems.iter().map(|i| &line.problems[*i]).collect();
            for b in shown_buses.iter().map(|i| &line_buses[*i]) {
                let c = egui::Button::new(b.chip())
                    .stroke(Stroke::new(1.0, pal.line))
                    .corner_radius(10.0);
                if ui.add(c).on_hover_text(&b.tip).clicked() {
                    cmds.push(Command::ShowSummaryTarget(Target::Bus { claim: b.claim }));
                }
            }
            for p in problems {
                // (good to know: in the colour of its frame on the waveform)
                let c = match p.level {
                    Level::Note => pal.analog,
                    l => pal.level(l),
                };
                let b = egui::Button::new(
                    RichText::new(match p.level {
                        Level::Note => p.text.clone(),
                        _ => format!("⚠ {}", p.text),
                    })
                    .color(c),
                )
                .stroke(Stroke::new(1.0, c))
                .corner_radius(10.0);
                if ui.add(b).clicked()
                    && let Some(go) = &p.go
                {
                    cmds.push(Command::ShowSummaryTarget(go.clone()));
                }
            }
            if hidden > 0 {
                let text = fill(t(cx, "rl.more_problems"), &[("n", hidden.to_string())]);
                if ui.small_button(text).clicked() {
                    cx.t.tabs_wanted.push(Tab::Summary);
                }
            }
            if ui.button(add).clicked() {
                cx.t.shell.drop_x = ui.min_rect().right() - 200.0;
                cx.t.tabs_wanted.push(Tab::Decode);
            }
            if ui.button(again).clicked()
                && let Some(c) = cx.s.command_for("analysis.run")
            {
                cmds.push(c);
            }
        });
    });
    for c in cmds {
        let to_list = matches!(
            &c,
            Command::ShowSummaryTarget(Target::Bus { .. } | Target::Findings { .. })
        );
        if cx.run(c)
            && to_list
            && let Some(l) = cx.s.lists.first().map(|l| l.id.0)
        {
            cx.t.tabs_wanted.push(Tab::List(l));
        }
    }
}
