//! A results list, apart from the waveform: one claim's layer as rows (only the rows in view are asked of the
//! session), its columns, filter, sort, radix, following the waveform or not, exported as CSV / JSON. As many lists
//! as wanted, in the dock or in a window of their own.

use crate::app::Ctx;
use eframe::egui::{self, Color32, RichText};
use egui_extras::{Column, TableBuilder};
use wireskein_view::ann::Status;
use wireskein_view::command::{Command, TableFormat};
use wireskein_view::layout::Radix;
use wireskein_view::list::ListId;
use wireskein_view::listpick::ListPick;
use wireskein_view::search::ItemRef;
use wireskein_view::session::RowView;

/// What a list keeps of its own: its filter as typed (sent when it changes), its columns' widths.
#[derive(Default)]
pub struct ListUi {
    filter: String,
    /// the words typed over the list of every bus (under "N more")
    pick_words: String,
    /// what the columns' widths were last fitted to (the claim, the layer, the headings, the radix, rows or none);
    /// fitted anew only when it changes
    fitted: Option<FitKey>,
    widths: Widths,
}

/// What a list's columns are fitted to: its claim, its layer, its headings, its radix, whether it has rows.
type FitKey = (usize, usize, Vec<String>, Option<Radix>, bool);

/// The widths of a list's columns: what their contents need of the rows seen so far (they grow as wider ones come
/// into view, and never shrink under them), or what the user dragged them to, kept by the column's name.
#[derive(Default)]
struct Widths {
    need: Vec<f32>,
    /// the columns set again in this frame's table
    fit: Vec<bool>,
    /// as last drawn (None: set again since)
    was: Vec<Option<f32>>,
    hand: std::collections::HashMap<String, f32>,
}

/// A column's text is given this much at most by itself (a long string's rest is cut; dragged, any).
const WIDEST: f32 = 420.0;

impl Widths {
    /// All set anew: the headings' widths (or the least) to begin with.
    fn reset(&mut self, need: Vec<f32>) {
        self.fit = vec![true; need.len()];
        self.was = vec![None; need.len()];
        self.need = need;
    }
    fn column(&self, i: usize, name: &str, least: f32) -> Column {
        let need = self.need[i].max(least);
        let c = Column::initial(need).clip(true).auto_size_this_frame(self.fit[i]);
        match (self.fit[i], self.hand.get(name)) {
            // (a width is set only in such a frame: from what is drawn in it, within these)
            (true, Some(w)) => c.range(*w..=*w),
            (true, None) => c.range(need..=need),
            (false, _) => c.at_least(least),
        }
    }
    /// The table drawn: each column's width as it was drawn and what its contents took. Whether one is set again.
    fn drawn(&mut self, names: &[String], drawn: &[(f32, f32)]) -> bool {
        let mut again = false;
        for (i, &(w, used)) in drawn.iter().enumerate().take(self.need.len()) {
            if std::mem::take(&mut self.fit[i]) {
                self.was[i] = None; // (drawn at it from the next frame on)
                again = true;
            } else {
                if w > 0.0 && self.was[i].is_some_and(|b| (b - w).abs() > 0.5) {
                    self.hand.insert(names[i].clone(), w);
                }
                if w > 0.0 {
                    self.was[i] = Some(w);
                }
            }
            let used = used.ceil().min(WIDEST);
            if used > self.need[i] {
                self.need[i] = used;
                if !self.hand.contains_key(&names[i]) {
                    self.fit[i] = true;
                    self.was[i] = None;
                    again = true;
                }
            }
        }
        again
    }
}

/// The steps a list is chosen by, in a row: the switch between the buses read for sure and the candidates (when
/// there are both), the buses of that side as chips (as on the line of results; those that find no room under "N
/// more", which lists every bus and narrows them by words), the layers of the bus chosen as buttons, and then how
/// it is read: as a table of rows, or as text (each side says what it is). Each press is the command the core gives
/// with it.
fn pick_ui(
    ui: &mut egui::Ui,
    pal: crate::theme::Pal,
    lang: wireskein_view::text::Lang,
    p: &ListPick,
    st: &mut ListUi,
    cmds: &mut Vec<Command>,
) {
    let t = |k: &'static str| wireskein_view::text::tr(k, lang);
    let text_w = |ui: &egui::Ui, text: &str| {
        let font = egui::TextStyle::Body.resolve(ui.style());
        ui.painter()
            .layout_no_wrap(text.to_string(), font, Color32::WHITE)
            .size()
            .x
    };
    let pad = ui.spacing().button_padding.x * 2.0 + ui.spacing().item_spacing.x;
    let chip_text = |b: &wireskein_view::listpick::PickBus| match &b.warn {
        Some(_) => format!("⚠ {}", b.chip),
        None => b.chip.clone(),
    };
    let layer_text = |l: &wireskein_view::listpick::PickLayer| format!("{} {}", l.name, l.count);
    ui.horizontal_wrapped(|ui| {
        for s in &p.sides {
            let r = ui.add(egui::Button::selectable(s.on, &s.label));
            if r.clicked() {
                cmds.push(s.cmd.clone());
            }
        }
        if !p.sides.is_empty() {
            ui.separator();
        }
        // the layers and the switch between table and text come after the chips: their room is kept, the chips take
        // the rest
        let layers_w: f32 = p.layers.iter().map(|l| text_w(ui, &layer_text(l)) + pad).sum::<f32>()
            + p.modes.iter().map(|m| text_w(ui, &m.label) + pad).sum::<f32>()
            + 28.0;
        let row = p.row();
        let widths: Vec<f32> = row
            .iter()
            .map(|i| text_w(ui, &chip_text(&p.buses[*i])) + pad + 6.0)
            .collect();
        let more_w = text_w(ui, &format!("{} ▼", p.more_text(99))) + pad;
        let on = row.iter().position(|i| p.buses[*i].on);
        // (a row with no room for the chip chosen, "N more" and the layers: the layers on a row of their own)
        let least = on.map(|k| widths[k]).unwrap_or(0.0) + if row.len() > 1 { more_w } else { 0.0 };
        let below = ui.available_width() - layers_w < least;
        let room = (ui.available_width() - if below { 0.0 } else { layers_w }).max(0.0);
        let (shown, more) = wireskein_view::listpick::fit_chips(room, &widths, more_w, on);
        for b in shown.iter().map(|k| &p.buses[row[*k]]) {
            let text = RichText::new(chip_text(b));
            let c = egui::Button::new(if b.on { text.strong().color(pal.text) } else { text })
                .fill(if b.on { pal.on } else { Color32::TRANSPARENT })
                .stroke(egui::Stroke::new(1.0, if b.on { pal.accent } else { pal.line }))
                .corner_radius(10.0);
            let r = ui.add(c);
            let said = format!("{}: {}", t("pick.buses"), b.chip);
            r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, b.on, &said));
            let tip = match &b.warn {
                Some(w) => format!("{} · {w}", b.lines),
                None => b.lines.clone(),
            };
            if r.on_hover_text(tip).clicked() {
                cmds.push(b.cmd.clone());
            }
        }
        if more > 0 {
            let r = ui.button(format!("{} ▼", p.more_text(more)));
            if r.clicked() {
                st.pick_words.clear();
            }
            egui::Popup::menu(&r)
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show(|ui| {
                    ui.set_min_width(320.0);
                    let edit = ui.add(
                        egui::TextEdit::singleline(&mut st.pick_words)
                            .hint_text(&p.filter_hint)
                            .desired_width(f32::INFINITY),
                    );
                    crate::panels::read_as(ui, &edit, p.filter_hint.clone());
                    let found = p.matching(&st.pick_words);
                    egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                        for b in found.iter().map(|i| &p.buses[*i]) {
                            let mut job = egui::text::LayoutJob::default();
                            let font = egui::TextStyle::Body.resolve(ui.style());
                            let small = egui::TextStyle::Small.resolve(ui.style());
                            job.append(&chip_text(b), 0.0, egui::text::TextFormat::simple(font, pal.text));
                            job.append(&b.lines, 10.0, egui::text::TextFormat::simple(small, pal.dim));
                            if ui.selectable_label(b.on, job).clicked() {
                                cmds.push(b.cmd.clone());
                                ui.close();
                            }
                        }
                        if found.is_empty() {
                            ui.label(RichText::new(t("pick.none")).color(pal.dim).small());
                        }
                    });
                });
        }
        if below {
            ui.end_row();
        } else {
            ui.separator();
        }
        for l in &p.layers {
            let mut job = egui::text::LayoutJob::default();
            let font = egui::TextStyle::Body.resolve(ui.style());
            let small = egui::TextStyle::Small.resolve(ui.style());
            let ink = if l.on { pal.text } else { ui.visuals().text_color() };
            job.append(&l.name, 0.0, egui::text::TextFormat::simple(font, ink));
            job.append(
                &l.count.to_string(),
                5.0,
                egui::text::TextFormat::simple(small, pal.dim),
            );
            // (read as text, the bus's bytes are all one: the layers wait)
            let on = l.on && !p.text;
            let r = ui.add_enabled(!p.text, egui::Button::selectable(on, job));
            let said = format!("{}: {} ({})", t("pick.layers"), l.name, l.count);
            r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, !p.text, on, &said));
            if r.clicked() {
                cmds.push(l.cmd.clone());
            }
        }
        // then how it is read
        ui.separator();
        for m in &p.modes {
            let r = ui.add_enabled(m.enabled, egui::Button::selectable(m.on, &m.label));
            let said = format!("{}: {}", t("mode.title"), m.label);
            r.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, m.enabled, m.on, &said));
            if r.on_hover_text(&m.tip).on_disabled_hover_text(&m.tip).clicked() {
                cmds.push(m.cmd.clone());
            }
        }
    });
}

pub fn show(ui: &mut egui::Ui, cx: &mut Ctx, list: ListId) {
    let pal = cx.u.pal;
    let lang = cx.s.lang;
    let t = |k: &'static str| wireskein_view::text::tr(k, lang);
    profiling::function_scope!();
    // (as filtered: the core works the rows out once)
    let shown = cx.s.list_len(list);
    let Some(model) = cx.s.list(list).cloned() else {
        ui.label(t("msg.no_analysis"));
        return;
    };
    let Some(a) = cx.s.analysis() else {
        let msg = if cx.s.busy() {
            t("msg.analysing")
        } else {
            t("msg.no_analysis")
        };
        ui.centered_and_justified(|ui| ui.label(msg));
        return;
    };
    if let Some(e) = &a.error {
        ui.colored_label(pal.fail, e);
    }
    if a.claims.is_empty() {
        ui.label(t("msg.no_claims"));
        return;
    }
    let mut cmds: Vec<Command> = vec![];
    let claim = model.claim.min(a.claims.len() - 1);
    let c = &a.claims[claim];
    let mut st = cx.t.lists.remove(&list.0).unwrap_or_else(|| ListUi {
        filter: model.filter.clone(),
        ..ListUi::default()
    });
    // what the list shows, chosen in steps (the core's `listpick`): confirmed or candidates (only when there are
    // both), the bus as a chip, its layer as a button. There was one drop-down of every bus and one of its layers
    let mut text_term = None;
    if let Some(p) = cx.s.list_pick(list) {
        pick_ui(ui, pal, lang, &p, &mut st, &mut cmds);
        text_term = p.term.filter(|_| p.text);
    }
    // read as text: the list's own terminal in the table's place (the same bus, no choice of a bus of its own)
    if let Some(term) = text_term {
        cx.t.lists.insert(list.0, st);
        for c in cmds.drain(..) {
            cx.run(c);
        }
        crate::steer::terminal(ui, cx, term.0);
        return;
    }
    ui.horizontal_wrapped(|ui| {
        if let Some(l) = c.layers.get(model.layer) {
            ui.menu_button(t("ui.columns"), |ui| {
                for col in &l.columns {
                    let mut on = !model.hidden.contains(col);
                    if ui
                        .checkbox(&mut on, wireskein_view::list::column_title(col, lang))
                        .changed()
                    {
                        cmds.push(Command::ListColumn {
                            list,
                            column: col.clone(),
                            shown: on,
                        });
                    }
                }
            });
        }
        let r = ui.add(
            egui::TextEdit::singleline(&mut st.filter)
                .hint_text(t("ui.filter"))
                .desired_width(84.0),
        );
        if r.changed() {
            cmds.push(Command::ListFilter {
                list,
                query: st.filter.clone(),
            });
        }
        // the radix it is shown in now; the layout's chosen: the list follows that one again
        let layout = cx.s.layout.radix;
        let radix = model.radix.unwrap_or(layout);
        let does = cx.s.list_in_radix(list);
        ui.add_enabled_ui(does, |ui| {
            ui.label(t("list.radix"));
            let r = egui::ComboBox::from_id_salt(("radix", list.0))
                .selected_text(t(radix.text_key()))
                .width(70.0)
                .show_ui(ui, |ui| {
                    for r in Radix::ALL {
                        if ui.selectable_label(radix == r, t(r.text_key())).clicked() {
                            let radix = (r != layout).then_some(r);
                            cmds.push(Command::ListRadix { list, radix });
                        }
                    }
                })
                .response;
            crate::panels::read_as(ui, &r, t("list.radix"));
            r.on_hover_text(t("list.radix_tip"))
                .on_disabled_hover_text(t("list.radix_none"));
        });
        let copy = ui.button(t("list.copy_short")).on_hover_text(t("list.copy_tip"));
        if copy.clicked() {
            cmds.push(Command::CopyTable { list });
        }
        let mut follow = model.follow;
        if ui.checkbox(&mut follow, t("msg.follow")).changed() {
            cmds.push(Command::ListFollow { list, on: follow });
        }
        ui.menu_button(t("ui.export"), |ui| {
            if ui.button("CSV").clicked() {
                cmds.push(Command::ExportTable {
                    list,
                    format: TableFormat::Csv,
                });
                ui.close();
            }
            if ui.button("JSON").clicked() {
                cmds.push(Command::ExportTable {
                    list,
                    format: TableFormat::Json,
                });
                ui.close();
            }
        });
        if ui.small_button("▣").on_hover_text(t("ui.detach")).clicked() {
            cx.t.detach.push(list.0);
        }
        ui.label(
            RichText::new(format!("{shown} {}", t("ui.rows")))
                .color(pal.dim)
                .small(),
        );
    });
    for c in cmds.drain(..) {
        cx.run(c);
    }
    let n = cx.s.list_len(list);
    let cols = cx.s.list_columns(list);
    let scroll = cx.s.take_scroll(list);
    let row_h = 19.0;
    let font = egui::TextStyle::Monospace.resolve(ui.style());
    let heads: Vec<String> = cols
        .iter()
        .map(|c| wireskein_view::list::column_title(c, cx.s.lang))
        .collect();
    // each column as wide as its heading and the values seen in it
    let head_w = |text: &str| {
        let font = egui::TextStyle::Body.resolve(ui.style());
        let g = ui
            .painter()
            .layout_no_wrap(text.to_string(), font, Color32::PLACEHOLDER);
        g.size().x
    };
    let fit_key = (model.claim, model.layer, heads.clone(), model.radix, n > 0);
    if st.fitted.as_ref() != Some(&fit_key) {
        st.widths.reset(heads.iter().map(|h| head_w(h)).collect());
        st.fitted = Some(fit_key);
    }
    let mut drawn: Vec<(f32, f32)> = vec![(0.0, 0.0); cols.len()];
    let ctx = ui.ctx().clone();
    let mut tb = TableBuilder::new(ui)
        .id_salt(("list", list.0))
        .striped(true)
        .resizable(true)
        .sense(egui::Sense::click())
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center));
    for (i, c) in cols.iter().enumerate() {
        tb = tb.column(st.widths.column(i, c, 30.0));
    }
    tb = tb.column(Column::remainder());
    if let Some(r) = scroll {
        tb = tb.scroll_to_row(r, Some(egui::Align::Center));
    }
    let sort = model.sort.clone();
    let mut clicked: Option<usize> = None;
    let mut sort_by: Option<(String, bool)> = None;
    // what is said of the list's claim from a row's menu ("not this", "it is…", "one bus", its terminal)
    let claim_title =
        cx.s.analysis()
            .and_then(|a| a.claims.get(claim))
            .map(|c| c.title())
            .unwrap_or_default();
    let mut menu_act = None;
    let mut batch: (usize, Vec<RowView>) = (usize::MAX, vec![]);
    let s = &mut *cx.s;
    tb.header(20.0, |mut h| {
        for (i, name) in heads.iter().enumerate() {
            h.col(|ui| {
                let key = &cols[i];
                drawn[i].0 = ui.max_rect().width();
                let mark = match &sort {
                    Some((k, d)) if k == key => {
                        if *d {
                            " ▼"
                        } else {
                            " ▲"
                        }
                    }
                    _ => "",
                };
                let title = format!("{name}{mark}");
                let font = egui::TextStyle::Body.resolve(ui.style());
                let g = ui.painter().layout_no_wrap(title.clone(), font, Color32::PLACEHOLDER);
                drawn[i].1 = g.size().x;
                if ui
                    .add(egui::Label::new(RichText::new(title).strong()).sense(egui::Sense::click()))
                    .clicked()
                {
                    let desc = matches!(&sort, Some((k, false)) if k == key);
                    sort_by = Some((key.clone(), desc));
                }
            });
        }
        h.col(|_| {});
    })
    .body(|body| {
        body.rows(row_h, n, |mut row| {
            let i = row.index();
            if !(batch.0..batch.0 + batch.1.len()).contains(&i) {
                batch = (i, s.list_rows(list, i, 64));
            }
            let Some(r) = batch.1.get(i - batch.0) else { return };
            row.set_selected(r.selected);
            let mark = match r.status {
                Status::Error => Some(pal.fail),
                Status::Warn => Some(pal.warn),
                Status::Note => Some(pal.verdict(Status::Note)),
                Status::Unread => Some(pal.unread),
                Status::Ok => None,
            };
            for (k, cell) in r.cells.iter().enumerate() {
                row.col(|ui| {
                    let left = ui.cursor().min.x;
                    if k == 0
                        && let Some(c) = mark
                    {
                        let (rr, _) = ui.allocate_exact_size(egui::vec2(4.0, 14.0), egui::Sense::hover());
                        ui.painter().rect_filled(rr, 1.0, c);
                    }
                    // the text as egui's cache has it laid out (in no colour: painted in the row's), where a label
                    // would be, without a label's work; its size kept for the column's width
                    let g = ui
                        .painter()
                        .layout_no_wrap(cell.clone(), font.clone(), Color32::PLACEHOLDER);
                    let color = if r.hit { pal.accent } else { ui.visuals().text_color() };
                    let (rect, resp) = ui.allocate_exact_size(g.size(), egui::Sense::hover());
                    // its text for screen readers (and tests), as a label gives
                    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, g.text()));
                    ui.painter().galley(rect.min, g, color);
                    if let Some(d) = drawn.get_mut(k) {
                        d.1 = d.1.max(rect.right() - left);
                    }
                });
            }
            row.col(|_| {});
            if row.response().clicked() {
                clicked = Some(r.row);
            }
            row.response().context_menu(|ui| {
                if let Some(a) = crate::steer::claim_menu(ui, lang, &claim_title) {
                    menu_act = Some(a);
                }
            });
        });
    });
    if st.widths.drawn(&cols, &drawn) {
        ctx.request_repaint();
    }
    if let Some((column, desc)) = sort_by {
        cx.run(Command::ListSort {
            list,
            column: Some(column),
            desc,
        });
    }
    if let Some(row) = clicked {
        let m = cx.s.list(list).cloned();
        if let Some(m) = m {
            cx.run(Command::SelectItem {
                item: ItemRef {
                    claim: m.claim,
                    layer: m.layer,
                    row,
                },
                from: Some(list),
            });
        }
    }
    if let Some(a) = menu_act {
        crate::steer::act(cx, claim, a);
    }
    cx.t.lists.insert(list.0, st);
}

#[cfg(test)]
mod tests {
    use super::Widths;

    /// Wider values coming into view widen their column; one dragged by hand stays, whatever comes, and comes back
    /// when the list shows it again.
    #[test]
    fn columns_grow_with_their_contents_and_a_width_set_by_hand_stays() {
        let names = ["time".to_string(), "clock".to_string()];
        let mut w = Widths::default();
        w.reset(vec![30.0, 40.0]);
        assert!(w.drawn(&names, &[(30.0, 50.0), (40.0, 40.0)]));
        assert_eq!(w.need, [50.0, 40.0]);
        assert!(w.drawn(&names, &[(30.0, 50.0), (40.0, 40.0)]), "set in this frame");
        assert!(!w.drawn(&names, &[(50.0, 50.0), (40.0, 40.0)]), "at rest");
        // scrolled to a longer time
        assert!(w.drawn(&names, &[(50.0, 81.5), (40.0, 40.0)]));
        assert_eq!(w.need[0], 82.0);
        w.drawn(&names, &[(50.0, 81.5), (40.0, 40.0)]);
        w.drawn(&names, &[(82.0, 60.0), (40.0, 40.0)]);
        assert!(w.hand.is_empty());
        // the clock's dragged narrower, then a longer value in it
        w.drawn(&names, &[(82.0, 60.0), (35.0, 40.0)]);
        assert_eq!(w.hand["clock"], 35.0);
        assert!(!w.drawn(&names, &[(82.0, 60.0), (35.0, 90.0)]));
        w.reset(vec![30.0, 40.0]);
        assert_eq!((w.hand.get("clock"), w.hand.get("time")), (Some(&35.0), None));
    }
}
