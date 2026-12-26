//! The details of what is chosen (the core's `detail`: one thing at a time - a channel, a bus, an item read, a
//! marker, a range, else the recording): its facts, and what can be done with it. Beside a channel or the recording,
//! what is at the pointer and between the cursors.

use crate::app::{Ctx, Tab};
use crate::look;
use crate::steer::ClaimAct;
use crate::theme::{rgba, to_rgba};
use eframe::egui::{self, RichText};
use wireskein_view::command::{Command, Cursor};
use wireskein_view::detail::Subject;
use wireskein_view::markers::MarkerId;
use wireskein_view::text::tr;
use wireskein_view::time::TimeBase;

fn t<'k>(cx: &Ctx, k: &'k str) -> &'k str {
    tr(k, cx.s.lang)
}

pub fn show(ui: &mut egui::Ui, cx: &mut Ctx) {
    let Some(d) = cx.s.detail() else {
        look::hint(ui, &cx.u.pal, t(cx, "doc.none"));
        return;
    };
    let pal = cx.u.pal;
    ui.horizontal(|ui| {
        ui.label(RichText::new(&d.kind).color(pal.dim).small());
        // the way back to the recording
        if d.subject != Subject::Recording {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("×").on_hover_text(t(cx, "detail.recording")).clicked() {
                    cx.run(Command::Choose(Subject::Recording));
                }
            });
        }
    });
    if !d.title.is_empty() {
        ui.add(egui::Label::new(RichText::new(&d.title).size(17.0).strong()).truncate());
    }
    if let Some((level, text)) = &d.state {
        look::said(ui, pal.level(*level), text, false);
    }
    ui.add_space(4.0);
    for r in &d.rows {
        look::row(ui, &pal, &r.label, &r.value);
    }
    for (level, text) in &d.notes {
        look::said(ui, pal.level(*level), text, false);
    }
    match &d.subject {
        Subject::Recording => {
            measured(ui, cx);
            crate::panels::parts(ui, cx);
            crate::panels::notes(ui, cx);
            ui.add_space(8.0);
            look::hint(ui, &pal, t(cx, "detail.hint"));
        }
        Subject::Channel(k) => channel(ui, cx, k),
        Subject::Bus(i) => bus(ui, cx, *i),
        Subject::Item(it) => {
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                if ui.button(t(cx, "detail.show_bus")).clicked() {
                    cx.run(Command::Choose(Subject::Bus(it.claim)));
                }
                if ui.button(t(cx, "marker.of_item")).clicked() {
                    cx.run(Command::MarkItem(*it));
                }
            });
            measured(ui, cx);
        }
        Subject::Marker(id) => marker(ui, cx, *id),
        Subject::Range => range(ui, cx),
    }
}

/// What is at the pointer and between the cursors, under a head of their own (nothing while there is neither).
fn measured(ui: &mut egui::Ui, cx: &mut Ctx) {
    let pal = cx.u.pal;
    look::section(ui, &pal, t(cx, "detail.pointer"));
    crate::panels::measure(ui, cx);
}

fn channel(ui: &mut egui::Ui, cx: &mut Ctx, key: &str) {
    let pal = cx.u.pal;
    let Some(c) = cx.s.layout.style(key).cloned() else {
        return;
    };
    look::section(ui, &pal, t(cx, "detail.look"));
    let mut cmds = vec![];
    ui.horizontal(|ui| {
        let mut col = rgba(c.color);
        let r = ui.color_edit_button_srgba(&mut col);
        crate::panels::read_as(ui, &r, t(cx, "detail.colour"));
        if r.changed() {
            cmds.push(Command::SetChannelColor {
                key: key.into(),
                color: to_rgba(col),
            });
        }
        let mut name = c.label.clone().unwrap_or_default();
        let r = ui.add(
            egui::TextEdit::singleline(&mut name)
                .hint_text(key)
                .desired_width((ui.available_width() - 90.0).max(60.0)),
        );
        crate::panels::read_as(ui, &r, t(cx, "detail.name"));
        if r.changed() {
            cmds.push(Command::RenameChannel {
                key: key.into(),
                name: Some(name),
            });
        }
        let mut shown = !c.hidden;
        if ui.checkbox(&mut shown, t(cx, "ui.shown")).changed() {
            cmds.push(Command::HideChannel {
                key: key.into(),
                hidden: !shown,
            });
        }
    });
    crate::panels::channel_fields(ui, cx, key);
    look::section(ui, &pal, t(cx, "detail.with_channel"));
    ui.horizontal_wrapped(|ui| {
        use wireskein_view::stats::PeriodCmd;
        if !c.analog {
            if ui.button(t(cx, "panel.periods")).clicked() {
                cmds.push(Command::Periods(PeriodCmd::Line(Some(key.to_string()))));
                cx.t.tabs_wanted.push(Tab::Periods);
            }
        } else if ui.button(t(cx, "panel.spectrum")).clicked() {
            cx.t.tabs_wanted.push(Tab::Spectrum);
        }
        if ui.button(t(cx, "panel.stats")).clicked() {
            cx.t.tabs_wanted.push(Tab::Stats);
        }
        if ui.button(t(cx, "panel.pattern")).clicked() {
            cx.t.tabs_wanted.push(Tab::Pattern);
        }
    });
    for c in cmds {
        cx.run(c);
    }
    measured(ui, cx);
}

fn bus(ui: &mut egui::Ui, cx: &mut Ctx, i: usize) {
    let pal = cx.u.pal;
    let mut act = None;
    let mut cmds = vec![];
    let hint_bus = cx.s.hints.len();
    look::section(ui, &pal, t(cx, "detail.with_bus"));
    ui.horizontal_wrapped(|ui| {
        if ui.button(t(cx, "detail.in_list")).clicked()
            && let Some(l) = cx.s.lists.first().map(|l| l.id)
        {
            cmds.push(Command::ListShow {
                list: l,
                claim: i,
                layer: 0,
            });
            cx.t.tabs_wanted.push(Tab::List(l.0));
        }
        if ui.button(t(cx, "ui.terminal")).clicked() {
            act = Some(ClaimAct::Terminal);
        }
        if ui
            .button(t(cx, "results.name_lines"))
            .on_hover_text(t(cx, "results.name_lines_tip"))
            .clicked()
        {
            cmds.push(Command::NameByRoles(i));
        }
        if ui.button(t(cx, "ui.as_group")).clicked() {
            cmds.push(Command::GroupClaim(i));
        }
        let mut shown = !cx.s.layout.hidden_claims.contains(&i);
        if ui.checkbox(&mut shown, t(cx, "ui.on_wave")).changed() {
            cmds.push(Command::HideClaim {
                claim: i,
                hidden: !shown,
            });
        }
    });
    // its rows on the waveform, a tick each (hidden: kept for this kind of bus)
    let rows = cx.s.bus_rows(i);
    if rows.len() > 1 {
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new(t(cx, "rows.title")).color(pal.dim));
            for r in &rows {
                let mut shown = r.shown;
                if ui.checkbox(&mut shown, &r.label).changed() {
                    cmds.push(Command::HideRow {
                        claim: i,
                        row: r.key.clone(),
                        hidden: !shown,
                    });
                }
            }
        });
    }
    look::section(ui, &pal, t(cx, "detail.wrong"));
    ui.horizontal_wrapped(|ui| {
        for (a, k, tip) in [
            (ClaimAct::Is, "detail.fix", "ui.hint_is_tip"),
            (ClaimAct::Not, "detail.not_this", "ui.not_this_tip"),
            (ClaimAct::OneBus, "ui.one_bus", "ui.one_bus_tip"),
        ] {
            if ui.button(t(cx, k)).on_hover_text(t(cx, tip)).clicked() {
                act = Some(a);
            }
        }
    });
    for c in cmds {
        cx.run(c);
    }
    if let Some(a) = act {
        crate::steer::act(cx, i, a);
        // read again with what was said of it: the claims may be others
        if cx.s.hints.len() != hint_bus {
            cx.run(Command::Choose(Subject::Recording));
        }
    }
}

fn marker(ui: &mut egui::Ui, cx: &mut Ctx, id: MarkerId) {
    let pal = cx.u.pal;
    let Some(m) = cx.s.doc.as_ref().and_then(|d| d.markers.get(id)).cloned() else {
        return;
    };
    let mut cmds = vec![];
    ui.add_space(6.0);
    ui.horizontal(|ui| {
        let mut c = m.color.map(rgba).unwrap_or(pal.marker);
        let r = ui.color_edit_button_srgba(&mut c);
        crate::panels::read_as(ui, &r, t(cx, "detail.colour"));
        if r.changed() {
            cmds.push(Command::SetMarkerColor {
                id,
                color: Some(to_rgba(c)),
            });
        }
        let mut name = m.name.clone();
        let r = ui.add(egui::TextEdit::singleline(&mut name).desired_width(f32::INFINITY));
        crate::panels::read_as(ui, &r, t(cx, "detail.name"));
        if r.changed() {
            cmds.push(Command::RenameMarker { id, name });
        }
    });
    let mut note = m.note.clone();
    let r = ui.add(
        egui::TextEdit::multiline(&mut note)
            .desired_rows(2)
            .hint_text(t(cx, "ui.note"))
            .desired_width(f32::INFINITY),
    );
    crate::panels::read_as(ui, &r, t(cx, "ui.note"));
    if r.changed() {
        cmds.push(Command::SetMarkerNote { id, note });
    }
    // the channel it is on: framed there alone
    ui.horizontal(|ui| {
        ui.label(t(cx, "marker.line"));
        let every = t(cx, "marker.every_line");
        let now = m.line.as_deref().map(|l| cx.s.layout.shown_name(l).to_string());
        let r = egui::ComboBox::from_id_salt(("marker-line", id.0))
            .selected_text(now.unwrap_or_else(|| every.to_string()))
            .show_ui(ui, |ui| {
                if ui.selectable_label(m.line.is_none(), every).clicked() {
                    cmds.push(Command::SetMarkerLine { id, line: None });
                }
                for (key, name) in cx.s.marker_lines() {
                    if ui.selectable_label(m.line.as_deref() == Some(&key), name).clicked() {
                        cmds.push(Command::SetMarkerLine { id, line: Some(key) });
                    }
                }
            });
        crate::panels::read_as(ui, &r.response, t(cx, "marker.line"));
    });
    ui.horizontal_wrapped(|ui| {
        if ui.button(t(cx, "ui.jump")).clicked() {
            cmds.push(Command::JumpMarker(id));
        }
        let zero = cx.s.time_base == TimeBase::Marker(id);
        if ui
            .add(egui::Button::selectable(zero, "t = 0"))
            .on_hover_text(t(cx, "tb.marker"))
            .clicked()
        {
            cmds.push(Command::SetTimeBase(if zero {
                TimeBase::Start
            } else {
                TimeBase::Marker(id)
            }));
        }
        if ui.button(t(cx, "ui.snap_now")).clicked() {
            cmds.push(Command::SnapMarker { id, line: None });
        }
        if ui.button(t(cx, "ui.remove")).clicked() {
            cmds.push(Command::RemoveMarker(id));
        }
    });
    for c in cmds {
        cx.run(c);
    }
}

fn range(ui: &mut egui::Ui, cx: &mut Ctx) {
    let pal = cx.u.pal;
    let Some((a, b)) = cx.s.selection else { return };
    let mut cmds = vec![];
    look::section(ui, &pal, t(cx, "detail.with_range"));
    ui.horizontal_wrapped(|ui| {
        // in the order of use (docs/design.md §6.1): look, narrow, analyze, keep, beside, cut
        for id in [
            "view.zoom_range",
            "range.narrow",
            "analysis.range",
            "export.range",
            "range.open_tab",
            "range.crop",
        ] {
            let name = wireskein_view::command::info(id)
                .map(|c| c.label(cx.s.lang))
                .unwrap_or(id);
            if ui.button(name).clicked()
                && let Some(c) = cx.s.command_for(id)
            {
                cmds.push(c);
            }
        }
        if ui.button(t(cx, "ui.span_marker")).clicked() {
            cmds.push(Command::AddSpanMarker {
                t0: a,
                t1: b,
                name: None,
            });
        }
        // the range between the cursors, its edges counted a line
        if ui.button(t(cx, "ui.cursors")).clicked() {
            cmds.push(Command::SetCursor { which: Cursor::A, t: a });
            cmds.push(Command::SetCursor { which: Cursor::B, t: b });
        }
        if ui.button(t(cx, "ui.clear")).clicked() {
            cmds.push(Command::ClearRange);
        }
    });
    for c in cmds {
        cx.run(c);
    }
    measured(ui, cx);
}
