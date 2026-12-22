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
use wireskein_view::search::ItemRef;
use wireskein_view::session::RowView;

/// What a list keeps of its own: its filter as typed (sent when it changes), what its columns were fitted to.
#[derive(Default)]
pub struct ListUi {
    filter: String,
    /// what the columns' widths were last fitted to (their contents: the claim, the layer, the columns, the radix,
    /// rows or none); fitted again only when it changes, kept (or as the user dragged them) between
    fitted: Option<FitKey>,
}

/// What a list's columns are fitted to: its claim, its layer, its columns, its radix, whether it has rows.
type FitKey = (usize, usize, Vec<String>, Option<Radix>, bool);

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
        fitted: None,
    });
    ui.horizontal_wrapped(|ui| {
        egui::ComboBox::from_id_salt(("claim", list.0))
            .width(84.0)
            .selected_text(format!(
                "{} · {}",
                wireskein_view::lane_info::protocol_name(&c.protocol),
                t(c.verdict.text_key())
            ))
            .show_ui(ui, |ui| {
                for (i, c) in a.claims.iter().enumerate() {
                    let label = format!("{} · {}", c.title(), t(c.verdict.text_key()));
                    if ui.selectable_label(claim == i, label).clicked() {
                        cmds.push(Command::ListShow {
                            list,
                            claim: i,
                            layer: 0,
                        });
                    }
                }
            });
        if let Some(l) = c.layers.get(model.layer) {
            egui::ComboBox::from_id_salt(("layer", list.0))
                .width(76.0)
                .selected_text(wireskein_view::lane_info::layer_name(&l.name, lang))
                .show_ui(ui, |ui| {
                    for (i, l) in c.layers.iter().enumerate() {
                        if ui
                            .selectable_label(
                                model.layer == i,
                                format!("{} ({})", wireskein_view::lane_info::layer_name(&l.name, lang), l.len()),
                            )
                            .clicked()
                        {
                            cmds.push(Command::ListShow { list, claim, layer: i });
                        }
                    }
                });
            ui.menu_button(t("ui.columns"), |ui| {
                for col in &l.columns {
                    let mut on = !model.hidden.contains(col);
                    if ui.checkbox(&mut on, col).changed() {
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
        let radix = model.radix;
        egui::ComboBox::from_id_salt(("radix", list.0))
            .selected_text(match radix {
                Some(r) => t(r.text_key()),
                None => t("ui.radix_default"),
            })
            .width(70.0)
            .show_ui(ui, |ui| {
                if ui.selectable_label(radix.is_none(), t("ui.radix_default")).clicked() {
                    cmds.push(Command::ListRadix { list, radix: None });
                }
                for r in Radix::ALL {
                    if ui.selectable_label(radix == Some(r), t(r.text_key())).clicked() {
                        cmds.push(Command::ListRadix { list, radix: Some(r) });
                    }
                }
            });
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
    // the columns fitted to the rows in view once their contents change (a frame measuring them), then kept: not
    // measured every frame; clipped, and resizable by the user
    let fit_key = (model.claim, model.layer, cols.clone(), model.radix, n > 0);
    let fit = st.fitted.as_ref() != Some(&fit_key);
    st.fitted = Some(fit_key);
    let column = |w: f32, min: f32| Column::initial(w).at_least(min).clip(true).auto_size_this_frame(fit);
    let mut tb = TableBuilder::new(ui)
        .id_salt(("list", list.0))
        .striped(true)
        .resizable(true)
        .sense(egui::Sense::click())
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
        .column(column(56.0, 40.0))
        .column(column(110.0, 60.0))
        .column(column(80.0, 50.0));
    for _ in cols.iter().skip(3) {
        tb = tb.column(column(60.0, 30.0));
    }
    tb = tb.column(Column::remainder());
    if let Some(r) = scroll {
        tb = tb.scroll_to_row(r, Some(egui::Align::Center));
    }
    let sort = model.sort.clone();
    let mut clicked: Option<usize> = None;
    let mut sort_by: Option<(String, bool)> = None;
    let heads: Vec<String> = cols
        .iter()
        .enumerate()
        .map(|(i, c)| match i {
            0 => t("col.index").to_string(),
            1 => t("col.time").to_string(),
            2 => t("col.duration").to_string(),
            _ => wireskein_view::text::field_title(c, cx.s.lang)
                .map(String::from)
                .unwrap_or_else(|| c.clone()),
        })
        .collect();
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
                if ui
                    .add(egui::Label::new(RichText::new(format!("{name}{mark}")).strong()).sense(egui::Sense::click()))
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
