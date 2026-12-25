//! The channels' table and the buses' table among the lists below the waveform (docs/design.md §6; the core's
//! `chantable` and `bustable`). The channels': a row a channel, every field a column; the rows ticked are changed
//! together by the row at the top. The buses': the buses found and what was said by hand; a row pressed goes to its
//! bus, and what can be done with it is at the lists' right (the details of what is chosen).

use crate::app::Ctx;
use crate::look;
use crate::panels::read_as;
use crate::theme::{rgba, to_rgba};
use eframe::egui::{self, RichText};
use wireskein_view::bustable::{BusFrom, BusTool};
use wireskein_view::capture::TrigMark;
use wireskein_view::chantable::{ChanEdit, ChanRow, ChanTable, Col};
use wireskein_view::command::Command;
use wireskein_view::detail::Subject;
use wireskein_view::plan::fill;
use wireskein_view::summary::Target;
use wireskein_view::text::tr;

fn t<'k>(cx: &Ctx, k: &'k str) -> &'k str {
    tr(k, cx.s.lang)
}

/// A cell typed and sent when it is left (`cur`: None where the rows differ).
fn typed(
    ui: &mut egui::Ui,
    cx: &Ctx,
    id: egui::Id,
    name: String,
    cur: Option<&str>,
    hint: &str,
    w: f32,
) -> Option<String> {
    let mut out = None;
    let shown = cur.unwrap_or("");
    let mut text: String = ui.data(|d| d.get_temp(id)).unwrap_or_else(|| shown.to_string());
    let hint = if cur.is_none() { t(cx, "rb.mixed") } else { hint };
    let r = ui.add(egui::TextEdit::singleline(&mut text).hint_text(hint).desired_width(w));
    read_as(ui, &r, name);
    if r.changed() {
        ui.data_mut(|d| d.insert_temp(id, text.clone()));
    }
    if r.lost_focus() {
        ui.data_mut(|d| d.remove::<String>(id));
        if text.trim() != shown {
            out = Some(text);
        }
    }
    out
}

/// The trigger's mark as a button that opens the marks to choose from.
fn mark_cell(
    ui: &mut egui::Ui,
    cx: &Ctx,
    table: &ChanTable,
    now: Option<TrigMark>,
    name: &str,
    can: bool,
) -> Option<TrigMark> {
    let pal = cx.u.pal;
    let mut out = None;
    let glyph = now.map(|m| m.glyph()).unwrap_or("…");
    let on = now.is_some_and(|m| m != TrigMark::None);
    let text = RichText::new(glyph)
        .color(if on { pal.alert } else { pal.dim })
        .strong();
    let r = ui.add_enabled(
        can && !table.marks.is_empty(),
        egui::Button::new(text).min_size(egui::vec2(22.0, 0.0)),
    );
    let said = fill(
        t(cx, "trig.mark"),
        &[
            ("line", name.to_string()),
            ("mark", now.map(|m| t(cx, m.text_key())).unwrap_or("").to_string()),
        ],
    );
    read_as(ui, &r, said);
    let r = if table.marks.is_empty() {
        r.on_disabled_hover_text(t(cx, "trig.no_device"))
    } else {
        r
    };
    egui::Popup::menu(&r).show(|ui| {
        for m in &table.marks {
            let label = format!("{}  {}", m.glyph(), t(cx, m.text_key()));
            if ui.selectable_label(now == Some(*m), label).clicked() {
                out = Some(*m);
                ui.close();
            }
        }
    });
    out
}

/// The channels' table.
pub fn channels(ui: &mut egui::Ui, cx: &mut Ctx) {
    let pal = cx.u.pal;
    let table = cx.s.chan_table();
    let mut edits: Vec<(Vec<String>, ChanEdit)> = vec![];
    let mut pick: Option<Vec<String>> = None;
    let mut choose: Option<String> = None;
    let capturing = cx.s.capture.capturing();
    // one row over the table: the words its rows are narrowed to, what it says, how several are ticked
    let mut sort: Option<Command> = None;
    let mut filter: Option<String> = None;
    ui.horizontal(|ui| {
        let mut words = table.filter.clone();
        let r = ui
            .add(
                egui::TextEdit::singleline(&mut words)
                    .hint_text(t(cx, "ct.filter"))
                    .desired_width(130.0),
            )
            .on_hover_text(t(cx, "ct.filter_tip"));
        read_as(ui, &r, t(cx, "ct.filter"));
        if r.changed() {
            filter = Some(words);
        }
        ui.label(RichText::new(&table.note).color(pal.dim));
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if !table.rows.is_empty() {
                look::hint(ui, &pal, t(cx, "ct.many_hint"));
            }
        });
    });
    if let Some(words) = filter {
        cx.run(Command::FilterChannels(words));
    }
    if table.rows.is_empty() {
        return;
    }
    let ticked: Vec<String> = table.rows.iter().filter(|r| r.picked).map(|r| r.key.clone()).collect();
    let shown: Vec<&ChanRow> = table.shown_rows().collect();
    egui::ScrollArea::both()
        .id_salt("chan-table")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            egui::Grid::new("chan-table-grid")
                .striped(true)
                .spacing([14.0, 3.0])
                .min_row_height(22.0)
                .show(ui, |ui| {
                    // the head, one row (the rows have the room): every row shown ticked or none; each column's
                    // name, pressed for the table in its order; what a run of columns is about before its first
                    let all = !shown.is_empty() && shown.iter().all(|r| r.picked);
                    let mut on = all;
                    let some = shown.iter().any(|r| r.picked);
                    let r = ui.add(egui::Checkbox::without_text(&mut on).indeterminate(!all && some));
                    read_as(ui, &r, t(cx, "ct.pick_all"));
                    if r.changed() {
                        pick = Some(if on {
                            shown.iter().map(|r| r.key.clone()).collect()
                        } else {
                            vec![]
                        });
                    }
                    for c in &table.cols {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 5.0;
                            if c.first {
                                ui.label(RichText::new(&c.section_title).color(pal.dim).small());
                            }
                            let title = match c.sorted {
                                Some(false) => format!("{} ▲", c.title),
                                Some(true) => format!("{} ▼", c.title),
                                None => c.title.clone(),
                            };
                            match &c.sort_next {
                                Some(cmd) => {
                                    let r = ui
                                        .add(egui::Button::new(RichText::new(title).strong()).frame(false))
                                        .on_hover_text(&c.sort_said);
                                    if r.clicked() {
                                        sort = Some(cmd.clone());
                                    }
                                }
                                None => {
                                    ui.label(RichText::new(title).strong());
                                }
                            }
                        });
                    }
                    ui.end_row();
                    // the rows ticked, changed together
                    if let Some(b) = &table.bulk {
                        ui.label(RichText::new("↓").color(pal.accent))
                            .on_hover_text(t(cx, "ct.bulk"));
                        let keys = || b.keys.clone();
                        let id = |what: &str| egui::Id::unique(("ct-bulk", what, &b.keys));
                        let name = |c: Col| format!("{}: {}", t(cx, "ct.bulk"), t(cx, c.text_key()));
                        for c in &table.cols {
                            match c.col {
                                Col::Name => {
                                    ui.label(
                                        RichText::new(fill(t(cx, "rb.n_channels"), &[("n", b.n.to_string())]))
                                            .color(pal.accent),
                                    );
                                }
                                Col::Color => {
                                    let mut col = b.color.map(rgba).unwrap_or(pal.dim);
                                    let r = ui
                                        .add_enabled_ui(b.look, |ui| ui.color_edit_button_srgba(&mut col))
                                        .inner;
                                    read_as(ui, &r, name(c.col));
                                    if r.changed() {
                                        edits.push((keys(), ChanEdit::Color(to_rgba(col))));
                                    }
                                }
                                Col::Shown => {
                                    let mut on = b.shown.unwrap_or(true);
                                    let w = egui::Checkbox::without_text(&mut on).indeterminate(b.shown.is_none());
                                    let r = ui.add_enabled(b.look, w);
                                    read_as(ui, &r, name(c.col));
                                    if r.changed() {
                                        edits.push((keys(), ChanEdit::Shown(on)));
                                    }
                                }
                                Col::Role => {
                                    ui.label(RichText::new(b.role.clone().unwrap_or_default()).color(pal.dim));
                                }
                                Col::Group => {
                                    let cur = b.group.as_deref();
                                    if let Some(g) = typed(ui, cx, id("group"), name(c.col), cur, "–", 70.0) {
                                        edits.push((keys(), ChanEdit::Group(Some(g).filter(|g| !g.trim().is_empty()))));
                                    }
                                }
                                Col::Height => {
                                    let mut h = b.height.unwrap_or(wireskein_view::layout::DIGITAL_H);
                                    let r = ui.add_enabled(b.look, egui::DragValue::new(&mut h).range(8.0..=600.0));
                                    read_as(ui, &r, name(c.col));
                                    if r.changed() {
                                        edits.push((keys(), ChanEdit::Height(h)));
                                    }
                                }
                                Col::Use => {
                                    let mut on = b.used.unwrap_or(true);
                                    let w = egui::Checkbox::without_text(&mut on).indeterminate(b.used.is_none());
                                    let r = ui.add_enabled(b.lines && !capturing, w);
                                    read_as(ui, &r, name(c.col));
                                    if r.changed() {
                                        edits.push((keys(), ChanEdit::Use(on)));
                                    }
                                }
                                Col::Threshold => {
                                    ui.label(RichText::new(&table.threshold).color(pal.dim));
                                }
                                Col::Trigger => {
                                    // a device has one trigger line: the first of them
                                    let can = b.lines && !capturing;
                                    if let Some(m) = mark_cell(ui, cx, &table, b.trigger, &b.keys[0], can) {
                                        edits.push((vec![b.keys[0].clone()], ChanEdit::Trigger(m)));
                                    }
                                }
                                Col::Glitch => {
                                    ui.add_enabled_ui(b.look && b.any_digital, |ui| {
                                        let cur = b.glitch.as_deref();
                                        if let Some(w) = typed(ui, cx, id("glitch"), name(c.col), cur, "50 ns", 60.0) {
                                            edits.push((keys(), ChanEdit::Glitch(w)));
                                        }
                                    });
                                }
                                Col::Range | Col::Probe | Col::Offset | Col::Unit | Col::Digitised => {
                                    let (what, cur, make): (&str, _, fn(String) -> ChanEdit) = match c.col {
                                        Col::Range => ("range", &b.range, ChanEdit::Range),
                                        Col::Probe => ("probe", &b.probe, ChanEdit::Probe),
                                        Col::Offset => ("offset", &b.offset, ChanEdit::Offset),
                                        Col::Unit => ("unit", &b.unit, ChanEdit::Unit),
                                        _ => ("digit", &b.digitised, ChanEdit::Digitise),
                                    };
                                    ui.add_enabled_ui(b.look && b.any_analog, |ui| {
                                        if let Some(v) = typed(ui, cx, id(what), name(c.col), cur.as_deref(), "", 60.0)
                                        {
                                            edits.push((keys(), make(v)));
                                        }
                                    });
                                }
                            }
                        }
                        ui.end_row();
                    }
                    for (i, row) in shown.iter().copied().enumerate() {
                        let mut on = row.picked;
                        let r = ui.checkbox(&mut on, "");
                        read_as(ui, &r, fill(t(cx, "ct.pick"), &[("line", row.name.clone())]));
                        if r.changed() {
                            // with Shift: every row from the one ticked last to this one
                            let from = ticked.last().and_then(|k| shown.iter().position(|r| r.key == *k));
                            let mut keys = ticked.clone();
                            match (ui.input(|i| i.modifiers.shift), from) {
                                (true, Some(a)) if on => {
                                    let (lo, hi) = (a.min(i), a.max(i));
                                    for r in &shown[lo..=hi] {
                                        if !keys.contains(&r.key) {
                                            keys.push(r.key.clone());
                                        }
                                    }
                                }
                                _ if on => keys.push(row.key.clone()),
                                _ => keys.retain(|k| *k != row.key),
                            }
                            pick = Some(keys);
                        }
                        for c in &table.cols {
                            cell(ui, cx, &table, row, c.col, capturing, &mut edits, &mut choose);
                        }
                        ui.end_row();
                    }
                });
            ui.add_space(6.0);
            crate::panels::channels_more(ui, cx);
        });
    if let Some(cmd) = sort {
        cx.run(cmd);
    }
    if let Some(keys) = pick {
        cx.run(Command::PickChannels { keys });
    }
    if let Some(k) = choose {
        // (pressed again: let go)
        let now = Subject::Channel(k);
        let on = cx.s.subject() == now;
        cx.run(Command::Choose(if on { Subject::Recording } else { now }));
    }
    for (keys, edit) in edits {
        cx.run(Command::EditChannels { keys, edit });
    }
}

/// A cell of a channel's row.
#[allow(clippy::too_many_arguments)]
fn cell(
    ui: &mut egui::Ui,
    cx: &Ctx,
    table: &ChanTable,
    row: &ChanRow,
    col: Col,
    capturing: bool,
    edits: &mut Vec<(Vec<String>, ChanEdit)>,
    choose: &mut Option<String>,
) {
    let pal = cx.u.pal;
    let key = || vec![row.key.clone()];
    let id = |what: &str| egui::Id::unique(("ct", what, &row.key));
    let name = |c: Col| {
        fill(
            t(cx, "ct.of"),
            &[("what", t(cx, c.text_key()).to_string()), ("line", row.name.clone())],
        )
    };
    match col {
        Col::Name => {
            ui.horizontal(|ui| {
                // its own name: pressed, the channel is chosen (its lane marked, the ribbon's tab about it)
                let text = RichText::new(&row.key).color(rgba(row.color)).strong().monospace();
                let b = egui::Button::selectable(row.chosen, text).frame_when_inactive(false);
                if ui.add_enabled(row.look, b).clicked() {
                    *choose = Some(row.key.clone());
                }
                if let Some(n) = typed(ui, cx, id("name"), name(col), Some(&row.named), "–", 70.0) {
                    edits.push((key(), ChanEdit::Name(n)));
                }
            });
        }
        Col::Color => {
            let mut c = rgba(row.color);
            let r = ui
                .add_enabled_ui(row.look, |ui| ui.color_edit_button_srgba(&mut c))
                .inner;
            read_as(ui, &r, name(col));
            if r.changed() {
                edits.push((key(), ChanEdit::Color(to_rgba(c))));
            }
        }
        Col::Shown => {
            let mut on = row.shown;
            let r = ui.add_enabled(row.look, egui::Checkbox::without_text(&mut on));
            read_as(ui, &r, name(col));
            if r.changed() {
                edits.push((key(), ChanEdit::Shown(on)));
            }
        }
        Col::Role => {
            ui.horizontal(|ui| {
                if row.role.is_empty() {
                    ui.label(RichText::new("–").color(pal.dim));
                } else {
                    ui.label(&row.role);
                }
                if row.hinted {
                    ui.label(RichText::new("*").color(pal.dim))
                        .on_hover_text(t(cx, "bt.by_hand"));
                }
                if let Some(w) = &row.warn {
                    ui.label(RichText::new(format!("⚠ {w}")).color(pal.alert));
                }
            });
        }
        Col::Group => {
            ui.add_enabled_ui(row.look, |ui| {
                if let Some(g) = typed(ui, cx, id("group"), name(col), Some(&row.group), "–", 70.0) {
                    edits.push((key(), ChanEdit::Group(Some(g).filter(|g| !g.trim().is_empty()))));
                }
            });
        }
        Col::Height => {
            let mut h = row.height;
            let r = ui.add_enabled(row.look, egui::DragValue::new(&mut h).range(8.0..=600.0));
            read_as(ui, &r, name(col));
            if r.changed() {
                edits.push((key(), ChanEdit::Height(h)));
            }
        }
        Col::Use => {
            let mut on = row.used;
            let r = ui.add_enabled(row.line.is_some() && !capturing, egui::Checkbox::without_text(&mut on));
            read_as(ui, &r, name(col));
            if r.changed() {
                edits.push((key(), ChanEdit::Use(on)));
            }
        }
        Col::Threshold => {
            let text = if row.line.is_some() { &table.threshold } else { "–" };
            ui.label(RichText::new(text).color(pal.dim));
        }
        Col::Trigger => {
            let can = row.line.is_some() && !capturing && !row.analog;
            if let Some(m) = mark_cell(ui, cx, table, Some(row.trigger), &row.name, can) {
                edits.push((key(), ChanEdit::Trigger(m)));
            }
        }
        Col::Glitch => {
            ui.add_enabled_ui(row.look && !row.analog, |ui| {
                if let Some(w) = typed(ui, cx, id("glitch"), name(col), Some(&row.glitch), "–", 60.0) {
                    edits.push((key(), ChanEdit::Glitch(w)));
                }
            });
        }
        Col::Range | Col::Probe | Col::Offset | Col::Unit | Col::Digitised => {
            if !row.analog {
                ui.label("");
                return;
            }
            let (what, cur, make): (&str, _, fn(String) -> ChanEdit) = match col {
                Col::Range => ("range", &row.range, ChanEdit::Range),
                Col::Probe => ("probe", &row.probe, ChanEdit::Probe),
                Col::Offset => ("offset", &row.offset, ChanEdit::Offset),
                Col::Unit => ("unit", &row.unit, ChanEdit::Unit),
                _ => ("digit", &row.digitised, ChanEdit::Digitise),
            };
            if let Some(v) = typed(ui, cx, id(what), name(col), Some(cur), "–", 60.0) {
                edits.push((key(), make(v)));
            }
        }
    }
}

/// The buses' table.
pub fn buses(ui: &mut egui::Ui, cx: &mut Ctx) {
    let pal = cx.u.pal;
    let table = cx.s.bus_table();
    let mut cmds: Vec<Command> = vec![];
    let mut go: Option<usize> = None;
    let mut act: Option<(usize, crate::steer::ClaimAct)> = None;
    if let Some(n) = &table.note {
        look::hint(ui, &pal, n);
    }
    // what was said by hand, each let go by its ×
    crate::steer::hint_chips(ui, cx);
    egui::ScrollArea::both()
        .id_salt("bus-table")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            if !table.rows.is_empty() {
                egui::Grid::new("bus-table-grid")
                    .striped(true)
                    .spacing([16.0, 3.0])
                    .min_row_height(22.0)
                    .show(ui, |ui| {
                        for (_, title) in &table.cols {
                            ui.label(RichText::new(title).strong());
                        }
                        ui.label(RichText::new(t(cx, "bt.tools")).strong());
                        ui.end_row();
                        for row in &table.rows {
                            ui.horizontal(|ui| {
                                look::dot(ui, pal.level(row.level));
                                match row.from {
                                    BusFrom::Claim(i) => {
                                        let b =
                                            egui::Button::selectable(row.chosen, RichText::new(&row.protocol).strong());
                                        if ui.add(b).clicked() {
                                            go = Some(i);
                                        }
                                    }
                                    BusFrom::Hint(_) => {
                                        ui.label(&row.protocol);
                                    }
                                }
                            });
                            let lines = row
                                .roles
                                .iter()
                                .map(|(r, l)| if r.is_empty() { l.clone() } else { format!("{r} {l}") })
                                .collect::<Vec<_>>()
                                .join("  ");
                            ui.label(lines);
                            ui.label(&row.speed);
                            ui.label(&row.count);
                            ui.horizontal(|ui| {
                                ui.label(&row.verdict);
                                if let Some(w) = &row.warn {
                                    ui.label(RichText::new(format!("⚠ {w}")).color(pal.alert));
                                }
                            });
                            ui.label(RichText::new(&row.settings).color(pal.dim));
                            match (row.shown, &row.from) {
                                (Some(mut on), BusFrom::Claim(i)) => {
                                    let r = ui.add(egui::Checkbox::without_text(&mut on));
                                    read_as(ui, &r, format!("{} {}", row.protocol, t(cx, "ui.on_wave")));
                                    if r.changed() {
                                        cmds.push(Command::HideClaim { claim: *i, hidden: !on });
                                    }
                                }
                                _ => {
                                    ui.label("");
                                }
                            }
                            ui.horizontal(|ui| {
                                for tool in &row.tools {
                                    // (the rest: with the bus chosen, at the lists' right)
                                    let here = matches!(
                                        (&row.from, tool),
                                        (BusFrom::Hint(_), BusTool::Remove)
                                            | (BusFrom::Claim(_), BusTool::InList | BusTool::AsText)
                                    );
                                    if !here || !ui.small_button(t(cx, tool.text_key())).clicked() {
                                        continue;
                                    }
                                    match (&row.from, tool) {
                                        (BusFrom::Hint(i), BusTool::Remove) => cmds.push(Command::RemoveHint(*i)),
                                        (BusFrom::Claim(i), BusTool::InList) => go = Some(*i),
                                        (BusFrom::Claim(i), _) => act = Some((*i, crate::steer::ClaimAct::Terminal)),
                                        _ => {}
                                    }
                                }
                            });
                            ui.end_row();
                        }
                    });
            }
            crate::panels::reference_claims(ui, cx);
        });
    if let Some(i) = go
        && cx.run(Command::ShowSummaryTarget(Target::Bus { claim: i }))
    {
        cx.t.shell.detail_open = true;
    }
    for c in cmds {
        cx.run(c);
    }
    if let Some((i, a)) = act {
        crate::steer::act(cx, i, a);
    }
}
