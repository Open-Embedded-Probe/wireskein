//! The card of the channels chosen (docs/design.md §6; the core's `wireskein_view::chancard`): a channel's settings
//! in rows with a caption each, opened at the channel's lane label by a press on its name, over the waveform at the
//! right of the labels' column. One channel or several: the same rows, a change going to all. It closes at Escape,
//! at its × and at a press outside it, and stays while something is edited in it (a list or a colour opened from
//! it is part of it).
//!
//! What a row holds is drawn by what draws the ribbon's bands (`ribbon::item_ui`): one implementation.

use crate::app::Ctx;
use crate::look;
use crate::theme::rgba;
use eframe::egui::{self, Rect, RichText, pos2};
use wireskein_view::command::Command;
use wireskein_view::fields::{Act, Choice};
use wireskein_view::ribbon::ScreenCmd;

/// The card's width.
const W: f32 = 372.0;

/// The card, when the core says it is open, at `at` (the top of the first chosen channel's label, where the plot
/// begins) inside `bounds` (the waveform's panel).
pub fn show(ctx: &egui::Context, cx: &mut Ctx, at: egui::Pos2, bounds: Rect, salt: u64) {
    let Some(card) = cx.s.chan_card() else { return };
    let pal = cx.u.pal;
    let m = cx.s.card_cx();
    let mut close = false;
    let run = |cx: &mut Ctx, c: &Choice| match &c.act {
        Act::Cmds(v) => {
            for c in v {
                cx.run(c.clone());
            }
        }
        Act::Id(id) => {
            if let Some(c) = cx.s.command_for(id) {
                cx.run(c);
            }
        }
        _ => {}
    };
    // inside the window whatever the lane's place: as high as it can be shown, no lower than leaves it room
    let x = at.x.min(bounds.right() - W - 24.0).max(bounds.left() + 4.0);
    let y =
        at.y.clamp(bounds.top() + 4.0, (bounds.bottom() - 260.0).max(bounds.top() + 4.0));
    let title = wireskein_view::plan::fill(
        wireskein_view::text::tr("card.title", cx.s.lang),
        &[("name", card.title.clone())],
    );
    let shown = egui::Area::new(egui::Id::unique(("chan-card", salt)))
        .order(egui::Order::Foreground)
        .fixed_pos(pos2(x, y))
        .constrain_to(ctx.content_rect())
        .show(ctx, |ui| {
            egui::Frame::window(ui.style()).fill(pal.panel).show(ui, |ui| {
                ui.set_width(W);
                ui.spacing_mut().item_spacing.y = 4.0;
                // its head: the names in their colours, the channel before and after, what is chosen let go, ×
                ui.horizontal(|ui| {
                    for n in &card.head.names {
                        let c = wireskein_view::layout::Rgba::from_hex(&n.color)
                            .map(rgba)
                            .unwrap_or(pal.text);
                        ui.label(RichText::new(&n.name).color(c).strong().size(16.0));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let r = ui.add(egui::Button::new("×").frame(false));
                        crate::panels::read_as(ui, &r, &card.close);
                        if r.on_hover_text(&card.close).clicked() {
                            close = true;
                        }
                        for c in card.head.actions.iter().rev() {
                            let r = ui.add_enabled(c.enabled, egui::Button::new(&c.label).small());
                            let r = if c.tip.is_empty() {
                                r
                            } else {
                                crate::panels::read_as(ui, &r, &c.tip);
                                r.on_hover_text(&c.tip)
                            };
                            if r.clicked() {
                                run(cx, c);
                            }
                        }
                    });
                });
                if let Some(n) = card.head.notes.first().filter(|n| !n.is_empty()) {
                    ui.label(RichText::new(n).color(pal.dim).small());
                }
                ui.separator();
                egui::ScrollArea::vertical()
                    .max_height((bounds.bottom() - y - 96.0).max(140.0))
                    .show(ui, |ui| {
                        egui::Grid::new(("chan-card-rows", salt))
                            .num_columns(2)
                            .spacing([10.0, 7.0])
                            .show(ui, |ui| {
                                for g in &card.rows {
                                    ui.vertical(|ui| {
                                        ui.set_max_width(96.0);
                                        ui.add(
                                            egui::Label::new(RichText::new(&g.caption).color(pal.dim).small()).wrap(),
                                        );
                                    });
                                    ui.push_id(("card-row", g.id), |ui| {
                                        ui.horizontal_wrapped(|ui| {
                                            ui.set_max_width(W - 112.0);
                                            ui.spacing_mut().item_spacing.x = 6.0;
                                            for it in &g.items {
                                                // (a panel a row opens goes below: the card gives way to it)
                                                let panel =
                                                    matches!(it.kind, wireskein_view::ribbon::ItemKind::Panel { .. });
                                                let before = cx.t.tabs_wanted.len();
                                                ui.horizontal(|ui| crate::ribbon::item_ui(ui, cx, &m, it));
                                                if panel && cx.t.tabs_wanted.len() != before {
                                                    close = true;
                                                }
                                            }
                                        });
                                    });
                                    ui.end_row();
                                }
                            });
                    });
                ui.separator();
                // its foot: all the channels at once are the table below
                if look::said(ui, pal.accent, &card.table.label, true) {
                    run(cx, &card.table);
                }
            });
        });
    shown
        .response
        .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Window, true, &title));
    // Escape and a press outside close it, unless a list or a colour opened from it is what the press or the key
    // is for (one thing a press)
    let key = egui::Id::unique(("chan-card-popup", salt));
    let popup = egui::Popup::is_any_open(ctx);
    let was = ctx.data(|d| d.get_temp::<bool>(key)).unwrap_or(false);
    ctx.data_mut(|d| d.insert_temp(key, popup));
    let quiet = !popup && !was;
    let outside = ctx.input(|i| {
        i.pointer.any_pressed()
            && i.pointer
                .interact_pos()
                .is_some_and(|p| !shown.response.rect.expand(2.0).contains(p))
    });
    let typing = ctx.memory(|m| m.focused().is_some());
    let esc = ctx.input(|i| i.key_pressed(egui::Key::Escape)) && !typing;
    if close || quiet && (outside || esc) {
        cx.run(Command::Screen(ScreenCmd::Card(false)));
    }
}
