//! The ribbon above the waveform (docs/design.md §6), drawn from what the core says is in it
//! (`wireskein_view::ribbon`: the tabs, each band's groups, each group's items): the row of tabs (the one a
//! selection belongs to marked, never switched to by itself), the band of the tab shown, a group that does not fit
//! folded to a button of its caption and its value (it opens below when pressed), and the panels that drop below
//! the band from a group ([`dropped`]). Folded, a tab pressed drops the band over the waveform for the moment.
//!
//! No width is fixed to a text: a group is as wide as what is in it, measured as it is drawn, and the groups that
//! do not fit the window fold from the right.

use crate::app::{Ctx, Tab};
use crate::look;
use crate::prefs::Ask;
use crate::shell::{Place, place};
use crate::theme::{rgba, to_rgba};
use eframe::egui::{self, Rect, RichText, Stroke, pos2, vec2};
use std::collections::HashMap;
use wireskein_view::bands::BandKind;
use wireskein_view::capture::{CaptureCmd, TrigMark};
use wireskein_view::chantable::{Bulk, ChanEdit, ChanTable};
use wireskein_view::command::{Command, info};
use wireskein_view::layout::{PALETTE, Radix};
use wireskein_view::plan::fill;
use wireskein_view::quick::{Quick, QuickKind};
use wireskein_view::ribbon::{Field, Group, Item, ItemKind, PanelPlace, RibbonTab};
use wireskein_view::text::tr;
use wireskein_view::time::TimeBase;

/// The row of tabs.
pub const TABS_H: f32 = 28.0;
/// The band under it: three rows of a group and its caption.
pub const BAND_H: f32 = 102.0;
const ROW_H: f32 = 22.0;
/// Between two groups (the line between them in it).
const GAP: f32 = 17.0;

fn t<'k>(cx: &Ctx, k: &'k str) -> &'k str {
    tr(k, cx.s.lang)
}

/// What the band needs worked out once a frame.
struct Models {
    quick: Vec<Quick>,
    table: Option<ChanTable>,
    bulk: Option<Bulk>,
}

/// The ribbon in the top of `area`: where what is under it begins.
pub fn show(ui: &mut egui::Ui, cx: &mut Ctx, area: Rect, salt: u64) -> f32 {
    let pal = cx.u.pal;
    let tabs = Rect::from_min_max(area.min, pos2(area.right(), area.top() + TABS_H));
    let folded = cx.s.screen.folded;
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(egui::Id::unique(("ribbon-tabs", salt)))
            .max_rect(tabs.shrink2(vec2(8.0, 2.0)))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    tabs_row(&mut child, cx);
    ui.painter()
        .hline(tabs.x_range(), tabs.bottom(), Stroke::new(1.0, pal.line));
    let open = !folded || cx.t.shell.popped;
    if !open {
        return tabs.bottom() + 1.0;
    }
    let band = Rect::from_min_max(
        pos2(area.left(), tabs.bottom() + 1.0),
        pos2(area.right(), tabs.bottom() + 1.0 + BAND_H),
    );
    if !folded {
        ui.painter().rect_filled(band, 0.0, pal.panel);
        let mut child = ui.new_child(
            egui::UiBuilder::new()
                .id_salt(egui::Id::unique(("ribbon-band", salt)))
                .max_rect(band.shrink2(vec2(8.0, 4.0)))
                .layout(egui::Layout::left_to_right(egui::Align::Min)),
        );
        child.set_clip_rect(band.intersect(ui.clip_rect()));
        band_ui(&mut child, cx, salt);
        ui.painter()
            .hline(band.x_range(), band.bottom(), Stroke::new(1.0, pal.line));
        return band.bottom() + 1.0;
    }
    // folded and dropped for the moment: over what is under it, gone at a click outside it
    let r = egui::Area::new(egui::Id::unique(("ribbon-popped", salt)))
        .order(egui::Order::Middle)
        .fixed_pos(band.min)
        .show(ui.ctx(), |ui| {
            egui::Frame::NONE
                .fill(pal.panel)
                .stroke(Stroke::new(1.0, pal.line))
                .inner_margin(egui::Margin::symmetric(8, 4))
                .show(ui, |ui| {
                    ui.set_width(band.width() - 16.0);
                    ui.set_height(BAND_H - 8.0);
                    ui.horizontal_top(|ui| band_ui(ui, cx, salt));
                });
        })
        .response;
    let outside = ui.input(|i| {
        i.pointer.any_pressed()
            && i.pointer
                .interact_pos()
                .is_some_and(|p| !r.rect.contains(p) && !tabs.contains(p))
    });
    let drop_open = cx.t.shell.drop.is_some();
    if outside && !egui::Popup::is_any_open(ui.ctx()) && !drop_open {
        cx.t.shell.popped = false;
    }
    tabs.bottom() + 1.0
}

/// The tabs, and at the right the band folded or kept open.
fn tabs_row(ui: &mut egui::Ui, cx: &mut Ctx) {
    let pal = cx.u.pal;
    let folded = cx.s.screen.folded;
    let now = cx.s.screen.tab;
    let marked = cx.s.ribbon_marked();
    let band_open = !folded || cx.t.shell.popped;
    for tab in RibbonTab::ALL {
        let on = tab == now && band_open;
        let name = t(cx, tab.text_key());
        let mut job = egui::text::LayoutJob::default();
        let font = egui::TextStyle::Body.resolve(ui.style());
        let ink = if tab == now { pal.text } else { pal.dim };
        job.append(name, 0.0, egui::text::TextFormat::simple(font.clone(), ink));
        // what is chosen belongs here: said on the tab, which is not switched to
        let mark = marked.as_ref().filter(|(m, _)| *m == tab).map(|(_, text)| text.clone());
        if let Some(m) = &mark {
            job.append(
                "●",
                8.0,
                egui::text::TextFormat::simple(egui::FontId::proportional(9.0), pal.accent),
            );
            job.append(m, 4.0, egui::text::TextFormat::simple(font, pal.text));
        }
        let r = ui.add(egui::Button::selectable(on, job));
        let said = match &mark {
            Some(m) => format!("{name} {m}"),
            None => name.to_string(),
        };
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, &said));
        if r.clicked() {
            if folded {
                cx.t.shell.popped = !(cx.t.shell.popped && tab == now);
            }
            if tab != now {
                cx.s.screen.tab = tab;
                cx.t.shell.drop = None;
            }
        }
    }
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let (key, mark) = if folded {
            ("rb.unfold", "▼")
        } else {
            ("rb.fold", "▲")
        };
        let r = ui.add(egui::Button::new(RichText::new(format!("{} {mark}", t(cx, key))).color(pal.dim)).frame(false));
        crate::panels::read_as(ui, &r, t(cx, key));
        if r.clicked() {
            cx.s.screen.folded = !folded;
            cx.t.shell.popped = false;
            cx.u.keep = true;
        }
    });
}

/// The width a group folded takes: its caption over its value, and the mark that it opens.
fn folded_width(ui: &egui::Ui, g: &Group) -> f32 {
    let w = |text: &str, style: egui::TextStyle| {
        let font = style.resolve(ui.style());
        ui.painter()
            .layout_no_wrap(text.to_string(), font, egui::Color32::WHITE)
            .size()
            .x
    };
    w(&g.caption, egui::TextStyle::Small).max(w(&g.value, egui::TextStyle::Body)) + 30.0
}

/// How a group is shown in the band's room.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fit {
    /// as it is
    Open,
    /// a button of its caption and its value, that opens it
    Folded,
    /// under the button at the band's end ("»"), with the others that found no room even folded
    Over,
}

/// The room the button at the band's end takes.
const MORE_W: f32 = 34.0;

/// How each group is shown so that the band fits `room`: folded from the right, "Capture" itself and what is
/// chosen last; when all folded are still too many, those at the right go under the button at the end.
fn folds(groups: &[Group], known: &HashMap<String, f32>, fold_w: &[f32], room: f32) -> Vec<Fit> {
    let need = |i: usize| known.get(groups[i].id).copied().unwrap_or(150.0);
    let mut out = vec![Fit::Open; groups.len()];
    let mut total: f32 = (0..groups.len()).map(|i| need(i) + GAP).sum();
    let last = |g: &Group| matches!(g.id, "go" | "target");
    let order = || {
        (0..groups.len())
            .rev()
            .filter(|i| !last(&groups[*i]))
            .chain((0..groups.len()).rev().filter(|i| last(&groups[*i])))
    };
    for i in order() {
        if total <= room {
            break;
        }
        if fold_w[i] < need(i) {
            total -= need(i) - fold_w[i];
            out[i] = Fit::Folded;
        }
    }
    if total > room {
        total += MORE_W + GAP;
        for i in order() {
            if total <= room {
                break;
            }
            total -= GAP + if out[i] == Fit::Folded { fold_w[i] } else { need(i) };
            out[i] = Fit::Over;
        }
    }
    // what was folded on the way and fits in the room left after all: unfolded again, from the left
    for i in 0..groups.len() {
        if out[i] == Fit::Folded && total + need(i) - fold_w[i] <= room {
            total += need(i) - fold_w[i];
            out[i] = Fit::Open;
        }
    }
    out
}

/// The band of the tab shown: its groups left to right, those that do not fit folded.
fn band_ui(ui: &mut egui::Ui, cx: &mut Ctx, salt: u64) {
    let pal = cx.u.pal;
    let tab = cx.s.screen.tab;
    let band = cx.s.band(tab);
    let m = Models {
        quick: if tab == RibbonTab::Capture {
            cx.s.quick()
        } else {
            vec![]
        },
        table: (tab == RibbonTab::Channels).then(|| cx.s.chan_table()),
        bulk: (tab == RibbonTab::Channels).then(|| cx.s.chan_bulk()).flatten(),
    };
    // each group's width as it was drawn last (by the language: another's texts are other widths)
    let key = egui::Id::unique(("ribbon-widths", salt, tab, cx.s.lang.code()));
    let mut known: HashMap<String, f32> = ui.data(|d| d.get_temp(key)).unwrap_or_default();
    let room = ui.available_width();
    let fold_w: Vec<f32> = band.groups.iter().map(|g| folded_width(ui, g)).collect();
    let fits = folds(&band.groups, &known, &fold_w, room);
    let left = ui.cursor().left();
    ui.spacing_mut().item_spacing.x = 6.0;
    let rule = |ui: &mut egui::Ui| {
        let (r, _) = ui.allocate_exact_size(vec2(GAP - 12.0, BAND_H - 10.0), egui::Sense::hover());
        ui.painter().vline(
            r.center().x,
            r.y_range(),
            Stroke::new(1.0, pal.line.gamma_multiply(0.7)),
        );
    };
    // a group's width unfolded, as it would be drawn now: what tells whether it fits again
    let unseen = |ui: &mut egui::Ui, cx: &mut Ctx, g: &Group| {
        let at = Rect::from_min_size(ui.max_rect().min, vec2(4000.0, BAND_H));
        let mut hidden = ui.new_child(egui::UiBuilder::new().max_rect(at).invisible());
        hidden.horizontal_top(|ui| group_ui(ui, cx, &m, g, 2)).inner
    };
    let mut drawn = 0;
    for (i, g) in band.groups.iter().enumerate() {
        let w = match fits[i] {
            Fit::Open => {
                if drawn > 0 {
                    rule(ui);
                }
                drawn += 1;
                group_ui(ui, cx, &m, g, 0)
            }
            Fit::Folded => {
                if drawn > 0 {
                    rule(ui);
                }
                drawn += 1;
                folded_group(ui, cx, &m, g);
                unseen(ui, cx, g)
            }
            Fit::Over => unseen(ui, cx, g),
        };
        known.insert(g.id.to_string(), w);
    }
    // those that found no room: under one button at the end, each opening as a folded one does
    if fits.contains(&Fit::Over) {
        if drawn > 0 {
            rule(ui);
        }
        let r = ui.add(
            egui::Button::new(RichText::new("»").strong())
                .stroke(Stroke::new(1.0, pal.line))
                .min_size(vec2(MORE_W - 8.0, ROW_H * 2.0)),
        );
        crate::panels::read_as(ui, &r, t(cx, "rb.more_groups"));
        let r = r.on_hover_text(t(cx, "rb.more_groups"));
        egui::Popup::menu(&r)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                for (i, g) in band.groups.iter().enumerate() {
                    if fits[i] != Fit::Over {
                        continue;
                    }
                    let name = format!("{} {}", g.caption, g.value);
                    ui.menu_button(name.trim(), |ui| {
                        ui.horizontal_top(|ui| group_ui(ui, cx, &m, g, 1));
                    });
                }
            });
    }
    cx.t.shell.band = crate::shell::BandFit {
        room,
        used: ui.min_rect().right() - left,
        groups: fits.len(),
        folded: fits.iter().filter(|f| **f != Fit::Open).count(),
    };
    // measured otherwise than assumed, so that what folds is another set: drawn again at once, not seen so
    if folds(&band.groups, &known, &fold_w, room) != fits {
        ui.ctx().request_discard("the ribbon's groups measured");
    }
    ui.data_mut(|d| d.insert_temp(key, known));
}

/// A group folded: a button of its caption and its value now; pressed, the group opens below it.
fn folded_group(ui: &mut egui::Ui, cx: &mut Ctx, m: &Models, g: &Group) {
    let pal = cx.u.pal;
    let mut job = egui::text::LayoutJob::default();
    let small = egui::TextStyle::Small.resolve(ui.style());
    let body = egui::TextStyle::Body.resolve(ui.style());
    job.append(&g.caption, 0.0, egui::text::TextFormat::simple(small.clone(), pal.dim));
    job.append("\n", 0.0, egui::text::TextFormat::simple(small.clone(), pal.dim));
    job.append(
        if g.value.is_empty() { "…" } else { &g.value },
        0.0,
        egui::text::TextFormat::simple(body, pal.text),
    );
    job.append(" ▼", 0.0, egui::text::TextFormat::simple(small, pal.dim));
    let r = ui.add(
        egui::Button::new(job)
            .stroke(Stroke::new(1.0, pal.line))
            .min_size(vec2(0.0, ROW_H * 2.0)),
    );
    crate::panels::read_as(ui, &r, format!("{} {}", g.caption, g.value).trim().to_string());
    egui::Popup::menu(&r)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| {
            ui.horizontal_top(|ui| {
                group_ui(ui, cx, m, g, 1);
            });
        });
}

/// A group: what is in it, three rows high, and its caption under it; never narrower than its caption. Its width.
/// `kind`: 0 in the band, 1 opened from its button, 2 drawn unseen for its width.
fn group_ui(ui: &mut egui::Ui, cx: &mut Ctx, m: &Models, g: &Group, kind: u8) -> f32 {
    let pal = cx.u.pal;
    let tab = cx.s.screen.tab;
    let r = ui
        .push_id(("group", g.id, kind), |ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.spacing_mut().interact_size.y = ROW_H - 2.0;
                let caption = ui
                    .painter()
                    .layout_no_wrap(
                        g.caption.clone(),
                        egui::TextStyle::Small.resolve(ui.style()),
                        egui::Color32::WHITE,
                    )
                    .size()
                    .x;
                let body = ui.horizontal_top(|ui| {
                    ui.set_min_height(ROW_H * 3.0 + 4.0);
                    ui.set_min_width(caption);
                    body_ui(ui, cx, m, tab, g);
                });
                let w = body.response.rect.width();
                ui.allocate_ui_with_layout(vec2(w, 14.0), egui::Layout::top_down(egui::Align::Center), |ui| {
                    ui.add(egui::Label::new(RichText::new(&g.caption).color(pal.dim).small()).extend());
                });
            })
            .response
            .rect
        })
        .inner;
    r.width()
}

/// A group's items in columns of three rows.
fn columns(ui: &mut egui::Ui, cx: &mut Ctx, m: &Models, items: &[Item]) {
    for col in items.chunks(3) {
        ui.vertical(|ui| {
            for it in col {
                ui.horizontal(|ui| item_ui(ui, cx, m, it));
            }
        });
    }
}

fn body_ui(ui: &mut egui::Ui, cx: &mut Ctx, m: &Models, tab: RibbonTab, g: &Group) {
    match (tab, g.id) {
        (RibbonTab::Capture, "go") => {
            ui.vertical(|ui| {
                for it in &g.items {
                    item_ui(ui, cx, m, it);
                }
            });
        }
        (RibbonTab::Channels, _) if g.id != "target" && m.bulk.is_none() => {
            // nothing chosen: said once, in the first group's place
            if g.id == "basic" {
                ui.vertical(|ui| {
                    ui.label(t(cx, "rb.no_target"));
                    look::hint(ui, &cx.u.pal, t(cx, "rb.no_target_hint"));
                });
            } else {
                ui.add_enabled_ui(false, |ui| columns(ui, cx, m, &g.items));
            }
        }
        _ => columns(ui, cx, m, &g.items),
    }
}

/// An item: a command's button, a panel's, or a field by what it is.
fn item_ui(ui: &mut egui::Ui, cx: &mut Ctx, m: &Models, it: &Item) {
    match it.kind {
        ItemKind::Command(id) => {
            let key =
                cx.s.keymap
                    .keys_of(id)
                    .first()
                    .map(|k| k.to_string())
                    .unwrap_or_default();
            let b = egui::Button::new(&it.label);
            let r = ui.add_enabled(it.enabled, b);
            let r = if key.is_empty() { r } else { r.on_hover_text(key) };
            if r.clicked()
                && let Some(c) = cx.s.command_for(id)
            {
                cx.run(c);
            }
        }
        ItemKind::Panel { name, place: at } => {
            let Some(tab) = Tab::from_api_name(name) else { return };
            let on = match at {
                PanelPlace::Drop => cx.t.shell.drop.as_ref() == Some(&tab),
                PanelPlace::Below => cx.t.shell.tools.contains(&tab),
                PanelPlace::Settings => false,
            };
            let r = ui.add_enabled(it.enabled, egui::Button::selectable(on, &it.label));
            if r.clicked() {
                open_panel(cx, tab, r.rect.left());
            }
        }
        ItemKind::Field(f) => {
            ui.add_enabled_ui(it.enabled, |ui| field_ui(ui, cx, m, f, &it.label));
        }
    }
}

/// A panel opened from a group: dropped below the band at the group's place (again: closed), or among the lists.
pub(crate) fn open_panel(cx: &mut Ctx, tab: Tab, x: f32) {
    if matches!(place(&tab), Place::Drop(_)) {
        if cx.t.shell.drop.as_ref() == Some(&tab) {
            cx.t.shell.drop = None;
            return;
        }
        cx.t.shell.drop_x = x;
    }
    cx.t.tabs_wanted.push(tab);
}

fn run_cap(cx: &mut Ctx, c: CaptureCmd) {
    cx.run(Command::Capture(c));
}

fn edit(cx: &mut Ctx, e: ChanEdit) {
    cx.run(Command::EditChannels { keys: vec![], edit: e });
}

/// A field typed and sent when it is left. `cur`: its value (None: the rows differ, said in its place).
fn typed(ui: &mut egui::Ui, cx: &Ctx, id: egui::Id, name: &str, cur: Option<&str>, hint: &str) -> Option<String> {
    let mut out = None;
    let shown = cur.unwrap_or("");
    let mut text: String = ui.data(|d| d.get_temp(id)).unwrap_or_else(|| shown.to_string());
    let hint = if cur.is_none() { t(cx, "rb.mixed") } else { hint };
    let w = ui
        .painter()
        .layout_no_wrap(
            if text.is_empty() {
                hint.to_string()
            } else {
                text.clone()
            },
            egui::TextStyle::Body.resolve(ui.style()),
            egui::Color32::WHITE,
        )
        .size()
        .x;
    let r = ui.add(
        egui::TextEdit::singleline(&mut text)
            .hint_text(hint)
            .desired_width((w + 14.0).clamp(54.0, 160.0)),
    );
    crate::panels::read_as(ui, &r, name);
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

/// A setting of the capture as a list that opens (the core's `quick`).
fn quick_combo(ui: &mut egui::Ui, cx: &mut Ctx, q: &Quick) {
    let pal = cx.u.pal;
    let mut picked = None;
    let r = egui::ComboBox::from_id_salt(("rb-quick", q.kind))
        .selected_text(&q.value)
        .width(0.0)
        .height(420.0)
        .show_ui(ui, |ui| {
            ui.set_min_width(250.0);
            for c in &q.choices {
                let r = look::Item {
                    on: c.on,
                    radio: true,
                    name: &c.label,
                    detail: &c.detail,
                    ..Default::default()
                }
                .show(ui, &pal);
                if r.clicked() {
                    picked = Some(c.cmd.clone());
                    ui.close();
                }
            }
            if let Some(n) = &q.note {
                look::hint(ui, &pal, n);
            }
        });
    crate::panels::read_as(ui, &r.response, format!("{} {}", q.name, q.value));
    // (the devices are looked for as the list opens)
    if r.response.clicked() && q.kind == QuickKind::Device && !cx.s.capture.capturing() {
        run_cap(cx, CaptureCmd::Refresh);
    }
    if let Some(c) = picked {
        run_cap(cx, c);
        if q.kind == QuickKind::Device {
            // its settings are on the band now: F5 starts
            run_cap(cx, CaptureCmd::Shown);
        }
    }
}

fn field_ui(ui: &mut egui::Ui, cx: &mut Ctx, m: &Models, f: Field, label: &str) {
    let pal = cx.u.pal;
    let quick = |k: QuickKind| m.quick.iter().find(|q| q.kind == k);
    let capturing = cx.s.capture.capturing();
    let dim = |text: &str| RichText::new(text).color(pal.dim);
    if !label.is_empty() && !matches!(f, Field::Shown | Field::Use | Field::Glitch) {
        ui.label(dim(label));
    }
    let b = m.bulk.as_ref();
    match f {
        // ---- capture
        Field::Device => {
            let Some(q) = quick(QuickKind::Device) else { return };
            ui.vertical(|ui| {
                ui.add_enabled_ui(q.enabled && !capturing, |ui| quick_combo(ui, cx, q));
                let rows = wireskein_view::start::device_rows(cx.s);
                let row = rows.iter().find(|d| d.chosen);
                ui.horizontal(|ui| {
                    let open = row.is_some_and(|d| d.open);
                    look::dot(ui, if open { pal.pass } else { pal.dim });
                    let text = match row {
                        Some(d) if !d.detail.is_empty() => d.detail.clone(),
                        Some(_) => t(cx, if open { "rb.connected" } else { "rb.not_connected" }).to_string(),
                        None => q.note.clone().unwrap_or_else(|| t(cx, "rb.not_connected").to_string()),
                    };
                    ui.label(dim(&text).small());
                });
                if ui
                    .add_enabled(!capturing, egui::Button::new(t(cx, "rb.rescan")).small())
                    .clicked()
                {
                    run_cap(cx, CaptureCmd::Refresh);
                }
            });
        }
        Field::Lines => {
            let Some(q) = quick(QuickKind::Channels) else { return };
            ui.vertical(|ui| {
                ui.add_enabled_ui(q.enabled && !capturing, |ui| {
                    let r = ui.button(format!("{} {} ▼", t(cx, "rb.lines"), q.value));
                    crate::panels::read_as(ui, &r, format!("{} {}", q.name, q.value));
                    let mut cmds = vec![];
                    egui::Popup::menu(&r)
                        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                        .width(340.0)
                        .show(|ui| {
                            ui.set_width(340.0);
                            ui.strong(t(cx, "rb.lines_title"));
                            crate::capture::channels(ui, cx.s, &pal, &mut cmds);
                            look::hint(ui, &pal, t(cx, "rb.lines_hint"));
                        });
                    ui.horizontal(|ui| {
                        for c in &q.choices {
                            if ui.add(egui::Button::selectable(c.on, &c.label)).clicked() {
                                cmds.push(c.cmd.clone());
                            }
                        }
                    });
                    for c in cmds {
                        run_cap(cx, c);
                    }
                });
                if let Some(n) = &q.note {
                    ui.label(dim(n).small());
                }
            });
        }
        Field::How => {
            let Some(q) = quick(QuickKind::How) else { return };
            ui.add_enabled_ui(q.enabled && !capturing, |ui| {
                let mut picked = None;
                for col in q.choices.chunks(3) {
                    ui.vertical(|ui| {
                        for c in col {
                            ui.horizontal(|ui| {
                                if ui.radio(c.on, &c.label).clicked() {
                                    picked = Some(c.cmd.clone());
                                }
                                ui.label(dim(&c.detail).small());
                            });
                        }
                    });
                }
                if q.choices.is_empty() {
                    ui.label(dim(q.note.as_deref().unwrap_or(&q.value)));
                }
                if let Some(c) = picked {
                    run_cap(cx, c);
                }
            });
        }
        Field::Trigger => {
            let Some(q) = quick(QuickKind::Trigger) else { return };
            ui.vertical(|ui| {
                ui.add_enabled_ui(q.enabled && !capturing, |ui| quick_combo(ui, cx, q));
                if let Some(n) = q.note.as_ref().filter(|_| !q.enabled) {
                    ui.label(dim(n).small());
                } else {
                    ui.label(dim(t(cx, "rb.trigger_hint")).small());
                }
            });
        }
        Field::Optional => {
            let given = wireskein_view::plan::given(&cx.s.capture.settings, cx.s.lang);
            ui.vertical(|ui| {
                match &given {
                    Some(g) => ui.label(RichText::new(g).color(pal.alert)),
                    None => ui.label(dim(t(cx, "rb.find_auto"))),
                };
                let r = ui.button(format!("{}…", t(cx, "cap.optional")));
                if r.clicked() {
                    cx.t.capture.open_optional = true;
                    cx.t.shell.drop = None;
                    open_panel(cx, Tab::Capture, r.rect.left());
                }
                if given.is_some() && ui.small_button(t(cx, "cap.forget")).clicked() {
                    run_cap(cx, CaptureCmd::Forget);
                }
            });
        }
        Field::Go => {
            let key = |id: &str| {
                cx.s.keymap
                    .keys_of(id)
                    .first()
                    .map(|k| k.to_string())
                    .unwrap_or_default()
            };
            if capturing {
                let text = format!("■ {}\n{}", t(cx, "quick.stop"), key("capture.stop"));
                let b = look::stop_button(&text, &pal).min_size(vec2(84.0, ROW_H * 2.0));
                let r = ui.add(b);
                crate::panels::read_as(ui, &r, format!("{} {}", t(cx, "quick.stop"), key("capture.stop")));
                if r.clicked() {
                    run_cap(cx, CaptureCmd::Stop);
                }
            } else {
                let text = format!("● {}\n{}", t(cx, "quick.capture"), key("capture.start"));
                let b = look::go_button(&text, &pal).min_size(vec2(84.0, ROW_H * 2.0));
                let r = ui.add(b);
                crate::panels::read_as(ui, &r, format!("{} {}", t(cx, "quick.capture"), key("capture.start")));
                if r.clicked() {
                    capture_now(cx);
                }
            }
        }
        // ---- the channels chosen
        Field::Target => {
            let targets = cx.s.chan_targets();
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    if targets.is_empty() {
                        ui.label(dim(t(cx, "rb.no_target")));
                    }
                    for k in targets.iter().take(4) {
                        let c = cx.s.layout.style(k).map(|c| rgba(c.color)).unwrap_or(pal.text);
                        ui.label(RichText::new(cx.s.layout.shown_name(k)).color(c).strong().size(17.0));
                    }
                    if targets.len() > 4 {
                        ui.label(RichText::new(format!("+{}", targets.len() - 4)).strong().size(17.0));
                    }
                });
                let about = match (targets.len(), b) {
                    (0, _) => t(cx, "rb.no_target_hint").to_string(),
                    (1, Some(b)) => b.role.clone().unwrap_or_default(),
                    (n, _) => fill(t(cx, "rb.n_same"), &[("n", n.to_string())]),
                };
                ui.label(dim(&about).small());
                ui.horizontal(|ui| {
                    // the channel before and after, in the lanes' order
                    for (glyph, key, step) in [("◀", "rb.prev", -1i64), ("▶", "rb.next", 1)] {
                        let r = ui.small_button(glyph).on_hover_text(t(cx, key));
                        crate::panels::read_as(ui, &r, t(cx, key));
                        if r.clicked()
                            && let Some(rows) = m.table.as_ref().map(|t| &t.rows)
                            && !rows.is_empty()
                        {
                            let at = targets.last().and_then(|k| rows.iter().position(|r| r.key == *k));
                            let n = rows.len() as i64;
                            let to = match at {
                                Some(i) => (i as i64 + step).rem_euclid(n),
                                None if step > 0 => 0,
                                None => n - 1,
                            };
                            let key = rows[to as usize].key.clone();
                            cx.run(Command::PickChannels { keys: vec![key] });
                        }
                    }
                    if ui
                        .add_enabled(!targets.is_empty(), egui::Button::new(t(cx, "rb.unchoose")).small())
                        .clicked()
                    {
                        cx.run(Command::PickChannels { keys: vec![] });
                        cx.run(Command::Choose(wireskein_view::detail::Subject::Recording));
                    }
                });
            });
        }
        Field::Name => {
            let Some(b) = b else { return };
            if b.n == 1 {
                let key = &b.keys[0];
                let id = egui::Id::unique(("rb-name", key));
                if let Some(name) = typed(ui, cx, id, label, b.named.as_deref(), key) {
                    edit(cx, ChanEdit::Name(name));
                }
            } else {
                ui.label(dim(t(cx, "rb.each_name")));
            }
        }
        Field::Color => {
            let Some(b) = b else { return };
            ui.spacing_mut().item_spacing.x = 3.0;
            for c in PALETTE.iter().take(8) {
                let on = b.color == Some(*c);
                let (r, resp) = ui.allocate_exact_size(vec2(15.0, 15.0), egui::Sense::click());
                ui.painter().rect_filled(r, 3.0, rgba(*c));
                if on {
                    ui.painter()
                        .rect_stroke(r, 3.0, Stroke::new(2.0, pal.text), egui::StrokeKind::Outside);
                }
                let hex = c.hex();
                resp.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, format!("{label} {hex}")));
                if resp.clicked() {
                    edit(cx, ChanEdit::Color(*c));
                }
            }
            if let Some(c) = b.color {
                let mut col = rgba(c);
                let r = ui.color_edit_button_srgba(&mut col);
                crate::panels::read_as(ui, &r, label);
                if r.changed() {
                    edit(cx, ChanEdit::Color(to_rgba(col)));
                }
            }
        }
        Field::Shown => {
            let Some(b) = b else { return };
            let mut on = b.shown.unwrap_or(true);
            if ui
                .add(egui::Checkbox::new(&mut on, label).indeterminate(b.shown.is_none()))
                .changed()
            {
                edit(cx, ChanEdit::Shown(on));
            }
        }
        Field::Height => {
            let Some(b) = b else { return };
            let mut h = b.height.unwrap_or(wireskein_view::layout::DIGITAL_H);
            let r = ui.add_enabled(b.look, egui::DragValue::new(&mut h).range(8.0..=600.0).suffix(" px"));
            crate::panels::read_as(ui, &r, label);
            if r.changed() {
                edit(cx, ChanEdit::Height(h));
            }
        }
        Field::Group => {
            let Some(b) = b else { return };
            let names: Vec<String> = cx.s.layout.groups.iter().map(|g| g.name.clone()).collect();
            let now = match b.group.as_deref() {
                None => t(cx, "rb.mixed").to_string(),
                Some("") => t(cx, "rb.no_group").to_string(),
                Some(g) => g.to_string(),
            };
            let mut to: Option<Option<String>> = None;
            let r = egui::ComboBox::from_id_salt("rb-group")
                .selected_text(now)
                .width(0.0)
                .show_ui(ui, |ui| {
                    if ui
                        .selectable_label(b.group.as_deref() == Some(""), t(cx, "rb.no_group"))
                        .clicked()
                    {
                        to = Some(None);
                    }
                    for n in &names {
                        if ui.selectable_label(b.group.as_deref() == Some(n), n).clicked() {
                            to = Some(Some(n.clone()));
                        }
                    }
                    if ui.selectable_label(false, t(cx, "rb.new_group")).clicked() {
                        to = Some(Some(format!("{} {}", t(cx, "ui.group"), names.len() + 1)));
                    }
                });
            crate::panels::read_as(ui, &r.response, label);
            if let Some(g) = to {
                edit(cx, ChanEdit::Group(g));
            }
        }
        Field::Order => {
            let Some(b) = b else { return };
            for (up, glyph, key) in [(true, "↑", "rb.up"), (false, "↓", "rb.down")] {
                let r = ui.add_enabled(b.look, egui::Button::new(glyph).small());
                crate::panels::read_as(ui, &r, t(cx, key));
                if r.on_hover_text(t(cx, key)).clicked() {
                    cx.run(Command::MoveChannels {
                        keys: b.keys.clone(),
                        up,
                    });
                }
            }
        }
        Field::Role => {
            let Some(b) = b else { return };
            let rows: Vec<_> = m
                .table
                .iter()
                .flat_map(|t| &t.rows)
                .filter(|r| b.keys.contains(&r.key))
                .collect();
            ui.vertical(|ui| {
                let text = match (b.n, rows.first()) {
                    (1, Some(r)) if r.role.is_empty() => t(cx, "rb.role_none").to_string(),
                    (1, Some(r)) => fill(
                        t(cx, if r.hinted { "rb.role_given" } else { "rb.role_found" }),
                        &[("role", r.role.clone())],
                    ),
                    _ => match &b.role {
                        Some(r) if !r.is_empty() => r.clone(),
                        _ => t(cx, "rb.role_each").to_string(),
                    },
                };
                ui.label(text);
                ui.horizontal(|ui| {
                    let key = if b.n == 1 { "rb.add_bus_here" } else { "rb.read_as_bus" };
                    let r = ui.add_enabled(b.look, egui::Button::new(t(cx, key)));
                    if r.clicked() {
                        cx.t.shell.drop = None;
                        open_panel(cx, Tab::Decode, r.rect.left());
                    }
                    // the reading that is not it refused: read again without it
                    if let Some(claim) = rows
                        .first()
                        .filter(|_| b.n == 1)
                        .and_then(|r| r.claims.first())
                        .copied()
                        && ui
                            .button(t(cx, "detail.not_this"))
                            .on_hover_text(t(cx, "ui.not_this_tip"))
                            .clicked()
                    {
                        crate::steer::act(cx, claim, crate::steer::ClaimAct::Not);
                    }
                    if b.n > 1
                        && ui
                            .add_enabled(b.look, egui::Button::new(t(cx, "ui.one_bus")))
                            .on_hover_text(t(cx, "ui.one_bus_tip"))
                            .clicked()
                    {
                        let mut lines = b.keys.clone();
                        lines.sort();
                        cx.run(Command::AddHint(wireskein_view::hints::Hint::Group { lines }));
                    }
                });
                ui.label(dim(t(cx, "rb.role_fix_hint")).small());
            });
        }
        Field::Use => {
            let Some(b) = b else { return };
            let mut on = b.used.unwrap_or(true);
            let c = egui::Checkbox::new(&mut on, label).indeterminate(b.used.is_none());
            if ui.add_enabled(b.lines && !capturing, c).changed() {
                edit(cx, ChanEdit::Use(on));
            }
        }
        Field::Threshold => {
            if let Some(table) = &m.table {
                ui.label(&table.threshold);
            }
        }
        Field::TrigMark => {
            let (Some(b), Some(table)) = (b, &m.table) else {
                return;
            };
            if table.marks.is_empty() {
                ui.label(dim(t(cx, "trig.no_device")).small());
                return;
            }
            trig_marks(ui, cx, &table.marks, b.trigger, b.lines && !capturing, &b.keys[0]);
        }
        Field::Glitch => {
            let Some(b) = b else { return };
            let has = b.glitch.as_deref().is_some_and(|g| !g.is_empty());
            let mut on = has;
            let can = b.look && b.any_digital;
            let c = egui::Checkbox::new(&mut on, t(cx, "rb.hide_short")).indeterminate(b.glitch.is_none());
            if ui.add_enabled(can, c).changed() {
                edit(cx, ChanEdit::Glitch(if on { "50ns".into() } else { String::new() }));
            }
            ui.add_enabled_ui(can, |ui| {
                let id = egui::Id::unique(("rb-glitch", &b.keys));
                if let Some(w) = typed(ui, cx, id, label, b.glitch.as_deref(), "50 ns") {
                    edit(cx, ChanEdit::Glitch(w));
                }
            });
        }
        Field::Analog => {
            let Some(b) = b else { return };
            // (id, name, value now, hint, the edit of what is typed)
            type AnalogField<'a> = (&'a str, &'a str, Option<&'a str>, &'a str, fn(String) -> ChanEdit);
            let fields: [AnalogField; 5] = [
                (
                    "range",
                    "ui.analog_range",
                    b.range.as_deref(),
                    "0..3.3",
                    ChanEdit::Range,
                ),
                ("probe", "ui.analog_probe", b.probe.as_deref(), "×1", ChanEdit::Probe),
                ("offset", "ui.analog_offset", b.offset.as_deref(), "0", ChanEdit::Offset),
                ("unit", "ui.analog_unit", b.unit.as_deref(), "V", ChanEdit::Unit),
                (
                    "digit",
                    "ct.digitised",
                    b.digitised.as_deref(),
                    "1.65",
                    ChanEdit::Digitise,
                ),
            ];
            for col in fields.chunks(3) {
                ui.vertical(|ui| {
                    for (what, key, cur, hint, make) in col {
                        ui.horizontal(|ui| {
                            ui.label(dim(t(cx, key)));
                            let id = egui::Id::unique(("rb-analog", what, &b.keys));
                            if let Some(text) = typed(ui, cx, id, t(cx, key), *cur, hint) {
                                edit(cx, make(text));
                            }
                        });
                    }
                    if col.len() < 3
                        && ui
                            .button(t(cx, "ui.analog_fit"))
                            .on_hover_text(t(cx, "ui.analog_fit_hint"))
                            .clicked()
                    {
                        for k in &b.keys {
                            cx.run(Command::FitAnalog { key: k.clone() });
                        }
                    }
                });
            }
        }
        // ---- analysis
        Field::Headline => {
            let r = wireskein_view::results::Results::of(cx.s);
            ui.vertical(|ui| {
                ui.set_max_width(260.0);
                look::said(ui, pal.level(r.level), &r.headline, false);
            });
        }
        // ---- tools
        Field::GoTo => {
            ui.menu_button(format!("{} ▼", t(cx, "menu.goto")), |ui| {
                for id in [
                    "error.next",
                    "error.prev",
                    "marker.next",
                    "marker.prev",
                    "pattern.next",
                    "pattern.prev",
                    "run.next_ng",
                    "run.prev_ng",
                    "stats.next_fail",
                    "stats.prev_fail",
                    "periods.next_outlier",
                ] {
                    let name = info(id).map(|c| c.label(cx.s.lang)).unwrap_or(id);
                    if ui.button(name).clicked() {
                        if let Some(c) = cx.s.command_for(id) {
                            cx.run(c);
                        }
                        ui.close();
                    }
                }
            });
        }
        // ---- view
        Field::TimeBase => {
            let now = cx.s.time_base;
            let all = [
                ("time.start", now == TimeBase::Start),
                ("time.trigger", now == TimeBase::Trigger),
                ("time.marker", matches!(now, TimeBase::Marker(_))),
                ("time.clock", now == TimeBase::Clock),
                ("time.wall", now == TimeBase::Wall),
            ];
            let name = |id: &str| info(id).map(|c| c.label(cx.s.lang)).unwrap_or_default().to_string();
            let cur = all
                .iter()
                .find(|(_, on)| *on)
                .map(|(id, _)| name(id))
                .unwrap_or_default();
            let mut go = None;
            let r = egui::ComboBox::from_id_salt("rb-timebase")
                .selected_text(cur)
                .width(0.0)
                .show_ui(ui, |ui| {
                    for (id, on) in all {
                        if ui.selectable_label(on, name(id)).clicked() {
                            go = Some(id);
                        }
                    }
                });
            crate::panels::read_as(ui, &r.response, t(cx, "menu.time_base"));
            if let Some(c) = go.and_then(|id| cx.s.command_for(id)) {
                cx.run(c);
            }
        }
        Field::Radix => {
            let now = cx.s.layout.radix;
            let mut to = None;
            let r = egui::ComboBox::from_id_salt("rb-radix")
                .selected_text(t(cx, now.text_key()))
                .width(0.0)
                .show_ui(ui, |ui| {
                    for r in Radix::ALL {
                        if ui.selectable_label(now == r, t(cx, r.text_key())).clicked() {
                            to = Some(r);
                        }
                    }
                });
            crate::panels::read_as(ui, &r.response, label);
            if let Some(r) = to {
                cx.run(Command::SetRadix(r));
            }
        }
        Field::AnnLayers => {
            let mut n = cx.s.layout.ann_layers;
            let r = ui.add(egui::DragValue::new(&mut n).range(0..=8));
            crate::panels::read_as(ui, &r, label);
            if r.changed() {
                cx.run(Command::SetAnnLayers(n));
            }
        }
        Field::CsvEvery => {
            let cur = cx.s.csv_every.map(wireskein_view::time::fmt_time).unwrap_or_default();
            if let Some(every) = typed(ui, cx, egui::Id::unique("rb-csv-every"), label, Some(&cur), "1 ms") {
                cx.run(Command::SetCsvEvery { every });
            }
        }
        Field::LaneScale => {
            ui.vertical(|ui| {
                if ui
                    .add(egui::Button::selectable(
                        cx.s.layout.lane_scale.is_none(),
                        t(cx, "rb.lanes_fit"),
                    ))
                    .clicked()
                {
                    cx.run(Command::SetLaneScale { scale: None });
                }
                for id in ["view.lanes_taller", "view.lanes_shorter"] {
                    let name = info(id).map(|c| c.label(cx.s.lang)).unwrap_or(id);
                    if ui.button(name).clicked()
                        && let Some(c) = cx.s.command_for(id)
                    {
                        cx.run(c);
                    }
                }
            });
        }
        Field::Bands => {
            ui.menu_button(format!("{} ▼", t(cx, "bands.title")), |ui| {
                for k in BandKind::ALL {
                    let mut on = cx.s.bands.get(k);
                    if ui.checkbox(&mut on, t(cx, k.text_key())).clicked() {
                        cx.run(Command::SetBands { kind: k, on });
                    }
                }
            });
        }
        Field::Arrangement => {
            ui.vertical(|ui| {
                ui.menu_button(format!("{} ▼", t(cx, "menu.arrange")), |ui| arrangement_menu(ui, cx));
                let mut on = cx.u.fixed;
                if ui
                    .checkbox(&mut on, t(cx, "arrange.fixed"))
                    .on_hover_text(t(cx, "arrange.fixed_tip"))
                    .clicked()
                {
                    cx.u.asks.push(Ask::Fixed(on));
                }
                if ui.button(t(cx, "arrange.reset")).clicked() {
                    cx.u.asks.push(Ask::Reset);
                }
            });
        }
    }
}

/// The arrangements to choose from: the app's, those kept, the one there is kept by a name.
pub(crate) fn arrangement_menu(ui: &mut egui::Ui, cx: &mut Ctx) {
    for (k, name) in [
        ("standard", "layout.standard"),
        ("list", "arrange.list"),
        ("two", "layout.two"),
    ] {
        if ui.button(t(cx, name)).clicked() {
            cx.u.asks.push(Ask::Arrange(k.into()));
            ui.close();
        }
    }
    for name in cx.u.kept_layouts.clone() {
        if ui.button(format!("★ {name}")).clicked() {
            cx.u.asks.push(Ask::Arrange(format!("kept:{name}")));
            ui.close();
        }
    }
    if ui.button(t(cx, "ui.keep_layout")).clicked() {
        cx.u.asks.push(Ask::KeepLayout);
        ui.close();
    }
}

/// The marks a line's trigger can be given, as buttons side by side; the one set is on. `line`: the line's key.
pub(crate) fn trig_marks(
    ui: &mut egui::Ui,
    cx: &mut Ctx,
    marks: &[TrigMark],
    now: Option<TrigMark>,
    can: bool,
    line: &str,
) {
    ui.spacing_mut().item_spacing.x = 1.0;
    for mark in marks {
        let text = if *mark == TrigMark::None {
            t(cx, "trig.none_short")
        } else {
            mark.glyph()
        };
        let on = now == Some(*mark);
        let r = ui.add_enabled(can, egui::Button::selectable(on, text));
        let said = fill(
            t(cx, "trig.mark"),
            &[("line", line.to_string()), ("mark", t(cx, mark.text_key()).to_string())],
        );
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, can, on, &said));
        if r.on_hover_text(t(cx, mark.text_key())).clicked() {
            cx.run(Command::EditChannels {
                keys: vec![line.to_string()],
                edit: ChanEdit::Trigger(*mark),
            });
        }
    }
}

/// "Capture" pressed: started with what is set, or, with nothing to capture from yet or something wrong, the
/// settings shown (the Capture tab, the first problem said).
pub(crate) fn capture_now(cx: &mut Ctx) {
    if cx.s.quick_ready() {
        run_cap(cx, CaptureCmd::Shown);
        run_cap(cx, CaptureCmd::Start);
    } else {
        cx.run(Command::NewCapture {
            source: None,
            preset: None,
        });
    }
}

/// The panel dropped below the band from a group (`Shell::drop`), over the waveform, until closed. `below`: the
/// room under the band.
pub fn dropped(ui: &mut egui::Ui, cx: &mut Ctx, below: Rect, salt: u64) {
    let Some(tab) = cx.t.shell.drop.clone() else { return };
    let Place::Drop(rt) = place(&tab) else {
        cx.t.shell.drop = None;
        return;
    };
    if rt != cx.s.screen.tab || (cx.s.screen.folded && !cx.t.shell.popped) {
        return;
    }
    let pal = cx.u.pal;
    let w = match tab {
        Tab::Capture | Tab::Decode | Tab::Compare => 440.0_f32,
        _ => 380.0,
    }
    .min(below.width() - 16.0);
    let top = below.top() + if cx.s.screen.folded { BAND_H } else { 0.0 } + 2.0;
    let x =
        cx.t.shell
            .drop_x
            .clamp(below.left() + 8.0, (below.right() - w - 24.0).max(below.left() + 8.0));
    let mut open = true;
    let name = t(cx, tab.text_key()).to_string();
    egui::Window::new(RichText::new(name).size(15.0))
        .id(egui::Id::unique(("ribbon-drop", salt, format!("{tab:?}"))))
        .open(&mut open)
        .collapsible(false)
        .resizable(false)
        .fixed_pos(pos2(x, top))
        .frame(egui::Frame::window(ui.style()).fill(pal.panel))
        .show(ui.ctx(), |ui| {
            ui.set_width(w);
            egui::ScrollArea::vertical()
                .max_height((below.bottom() - top - 70.0).max(160.0))
                .show(ui, |ui| {
                    ui.set_width(w - 12.0);
                    crate::app::panel_ui(ui, cx, &tab);
                });
        });
    // Esc closes it, unless it has just closed a list opened over it (one thing a press)
    let key = egui::Id::unique("ribbon-drop-popup");
    let popup = egui::Popup::is_any_open(ui.ctx());
    let was = ui.data(|d| d.get_temp::<bool>(key)).unwrap_or(false);
    ui.data_mut(|d| d.insert_temp(key, popup));
    if !open || ui.input(|i| i.key_pressed(egui::Key::Escape)) && !popup && !was {
        cx.t.shell.drop = None;
    }
}
