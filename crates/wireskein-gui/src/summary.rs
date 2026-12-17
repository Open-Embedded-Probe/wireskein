//! The summary of the results (the core's `summary`: the recording, the buses found, the reading's quality, the
//! verdict) as a panel: a row a click away from its place (a bus: the waveform and the results list on its first
//! item; a loss, a line stopped: there), a rate too low with "Capture again at this rate". Brought forward when a
//! recording is opened or captured (`bring_forward`).

use crate::app::{Ctx, Tab};
use eframe::egui::{self, RichText};
use egui_dock::DockState;
use wireskein_view::command::Command;
use wireskein_view::summary::{self, Level, Section, Summary, Target};
use wireskein_view::text::tr;

/// The panel.
pub fn show(ui: &mut egui::Ui, cx: &mut Ctx) {
    let pal = cx.u.pal;
    let lang = cx.s.lang;
    let sum = Summary::of_session(cx.s);
    let rows = sum.rows(lang);
    let mut cmds: Vec<Command> = vec![];
    let mut to_list = false;
    // (the dock scrolls the panel)
    if sum.recording.is_some() {
        ui.label(RichText::new(tr("summary.hint", lang)).color(pal.dim).small());
    }
    for sec in Section::ALL {
        let mut it = rows.iter().enumerate().filter(|(_, r)| r.section == sec).peekable();
        if it.peek().is_none() {
            continue;
        }
        ui.add_space(6.0);
        ui.strong(tr(sec.text_key(), lang));
        for (i, r) in it {
            ui.push_id(i, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let mark = match r.level {
                        Level::Ok => pal.pass,
                        Level::Note => pal.note,
                        Level::Warn => pal.warn,
                        Level::Fail => pal.fail,
                        Level::Dim => pal.dim,
                    };
                    let (rect, _) = ui.allocate_exact_size(egui::vec2(10.0, 10.0), egui::Sense::hover());
                    ui.painter().circle_filled(rect.center(), 4.0, mark);
                    let color = match r.level {
                        Level::Fail => pal.fail,
                        Level::Warn => pal.warn,
                        Level::Dim => pal.dim,
                        _ => pal.text,
                    };
                    let text = RichText::new(&r.text).color(color);
                    match &r.go {
                        Some(go) => {
                            if ui.link(text).clicked() {
                                to_list |= matches!(go, Target::Bus { .. });
                                cmds.push(Command::ShowSummaryTarget(go.clone()));
                            }
                        }
                        None => {
                            ui.label(text);
                        }
                    }
                    if let Some(rate) = r.rate_hz
                        && ui.button(tr("summary.capture_at", lang)).clicked()
                    {
                        cmds.push(Command::CaptureAtRate { rate_hz: rate });
                    }
                });
            });
        }
    }
    for c in cmds {
        let rate = match &c {
            Command::CaptureAtRate { rate_hz } => Some(*rate_hz),
            _ => None,
        };
        if cx.run(c)
            && let Some(r) = rate
        {
            let m = tr("summary.rate_set", lang).replace("{rate}", &summary::fmt_rate(r as f64));
            cx.u.message(m, false);
        }
    }
    if to_list && let Some(l) = cx.s.lists.first().map(|l| l.id.0) {
        cx.t.tabs_wanted.push(Tab::List(l));
    }
}

/// The summary brought forward when a recording was opened or captured since the last frame (not another part of
/// it, nor it read again or saved: `summary::opened_anew`), in any tab's parts, where its dock has it (a layout
/// without it, the user's, is left as it is).
pub fn bring_forward(cx: &mut Ctx, dock: &mut DockState<Tab>) {
    let now = summary::opened_key(cx.s);
    if summary::opened_anew(&cx.t.summary_seen, &now) && dock.find_tab(&Tab::Summary).is_some() {
        crate::app::show_in(dock, Tab::Summary);
    }
    cx.t.summary_seen = now;
}
