//! The ribbon above the waveform (docs/design.md §6), drawn from what the core says is in it
//! (`wireskein_view::ribbon`: the tabs, each band's groups, each group's items): the row of tabs, the band of the
//! tab shown, a group that does not fit
//! folded to a button of its caption and its value (it opens below when pressed), "More ▼" at the band's end (the
//! rest of the tab: `Band::more`, and the groups that find no room even folded), and the panels that drop below
//! the band from a group ([`dropped`]). Every control says what a press does under the pointer (`Item::tip`), and
//! one that cannot be used now says why (`Item::why`). Folded, a tab pressed unfolds the band. A channel's settings are not a tab's:
//! they are the card at its lane's label (`crate::chancard`), whose rows are drawn by this module's `item_ui`.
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
use wireskein_view::capture::{CaptureCmd, TrigMark};
use wireskein_view::chantable::ChanEdit;
use wireskein_view::command::Command;
use wireskein_view::fields::{Act, Choice, FieldCx, FieldModel};
use wireskein_view::layout::PALETTE;
use wireskein_view::plan::fill;
use wireskein_view::quick::{Quick, QuickKind};
use wireskein_view::ribbon::{Field, Fit, Group, GroupRoom, Item, ItemKind, PanelPlace, RibbonTab, ScreenCmd};
use wireskein_view::text::tr;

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

/// What the band needs worked out once a frame: the core's (`fields::FieldCx`).
type Models = FieldCx;

/// The ribbon in the top of `area`: where what is under it begins, and the room at the right of its tabs that the
/// line of results can have (None: too little, `LINE_BESIDE_TABS`).
pub fn show(ui: &mut egui::Ui, cx: &mut Ctx, area: Rect, salt: u64) -> (f32, Option<Rect>) {
    let pal = cx.u.pal;
    let tabs = Rect::from_min_max(area.min, pos2(area.right(), area.top() + TABS_H));
    // a capture asked for that could not start (F5) while a recording is open: the Capture tab's band shown (with
    // nothing open the start screen shows the step to put right)
    let nudge = cx.s.capture.nudge;
    let nudged = ui.data_mut(|d| {
        let id = egui::Id::unique(("rb-nudge", salt));
        let was: Option<u32> = d.get_temp(id);
        d.insert_temp(id, nudge);
        was.is_some_and(|was| was != nudge)
    });
    if nudged && cx.s.doc.is_some() {
        cx.s.screen.apply(ScreenCmd::Tab(RibbonTab::Capture));
        cx.s.screen.apply(ScreenCmd::Fold(false));
    }
    let folded = cx.s.screen.folded;
    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .id_salt(egui::Id::unique(("ribbon-tabs", salt)))
            .max_rect(tabs.shrink2(vec2(8.0, 2.0)))
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
    );
    let free = tabs_row(&mut child, cx);
    let line = Rect::from_x_y_ranges(free, tabs.y_range());
    let line = (line.width() >= wireskein_view::results::LINE_BESIDE_TABS).then_some(line);
    ui.painter()
        .hline(tabs.x_range(), tabs.bottom(), Stroke::new(1.0, pal.line));
    // folded: the tabs' row alone (a tab pressed unfolds the band: `ScreenCmd::Press`; it is never laid over what
    // is under it)
    if folded {
        return (tabs.bottom() + 1.0, line);
    }
    let band = Rect::from_min_max(
        pos2(area.left(), tabs.bottom() + 1.0),
        pos2(area.right(), tabs.bottom() + 1.0 + BAND_H),
    );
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
    (band.bottom() + 1.0, line)
}

/// The tabs, and at the right the band folded or kept open; the room left between them.
fn tabs_row(ui: &mut egui::Ui, cx: &mut Ctx) -> egui::Rangef {
    let pal = cx.u.pal;
    let folded = cx.s.screen.folded;
    let now = cx.s.screen.tab;
    for tab in RibbonTab::ALL {
        let on = tab == now && !folded;
        let name = t(cx, tab.text_key());
        let mut job = egui::text::LayoutJob::default();
        let font = egui::TextStyle::Body.resolve(ui.style());
        let ink = if tab == now { pal.text } else { pal.dim };
        job.append(name, 0.0, egui::text::TextFormat::simple(font, ink));
        let r = ui.add(egui::Button::selectable(on, job));
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Tab, true, on, name));
        if r.clicked() {
            // folded: unfolded at this tab; the one shown pressed again: folded; another: switched to
            if tab != now {
                cx.t.shell.drop = None;
            }
            cx.s.screen.apply(ScreenCmd::Press(tab));
            cx.u.keep = true;
        }
    }
    let left = ui.cursor().left() + 8.0;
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
            cx.u.keep = true;
        }
        egui::Rangef::new(left, r.rect.left() - 8.0)
    })
    .inner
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

/// "More ▼" at the band's end, as it is written.
fn more_text(band: &wireskein_view::ribbon::Band) -> String {
    format!("{} ▼", band.more_label)
}

/// The room "More ▼" takes.
fn more_width(ui: &egui::Ui, band: &wireskein_view::ribbon::Band) -> f32 {
    let font = egui::TextStyle::Button.resolve(ui.style());
    ui.painter()
        .layout_no_wrap(more_text(band), font, egui::Color32::WHITE)
        .size()
        .x
        + 2.0 * ui.spacing().button_padding.x
        + 4.0
}

/// How each group is shown so that the band fits `room` (the core's `ribbon::folds`: the same on the web), from
/// each group's width as it was drawn last and its width folded.
fn folds(groups: &[Group], known: &HashMap<String, f32>, fold_w: &[f32], room: f32) -> Vec<Fit> {
    let rooms: Vec<GroupRoom> = groups
        .iter()
        .zip(fold_w)
        .map(|(g, f)| GroupRoom {
            open: known.get(g.id).copied().unwrap_or(150.0),
            folded: *f,
            keep: g.keep,
        })
        .collect();
    // ("More" is always at the band's end: `room` is what is left of it)
    wireskein_view::ribbon::folds(&rooms, room, GAP, 0.0)
}

/// The band of the tab shown: its groups left to right, those that do not fit folded.
fn band_ui(ui: &mut egui::Ui, cx: &mut Ctx, salt: u64) {
    let pal = cx.u.pal;
    let tab = cx.s.screen.tab;
    let band = cx.s.band(tab);
    let m = cx.s.field_cx(tab);
    // each group's width as it was drawn last (by the language: another's texts are other widths)
    let key = egui::Id::unique(("ribbon-widths", salt, tab, cx.s.lang.code()));
    let mut known: HashMap<String, f32> = ui.data(|d| d.get_temp(key)).unwrap_or_default();
    let more_w = more_width(ui, &band);
    let whole = ui.available_width();
    let room = whole - more_w - GAP;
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
    // the rest of the tab, at the band's end: the groups that found no room on the band, each opening as a folded
    // one does, then what is used less often, in groups with captions, as a menu
    if !band.more.is_empty() || fits.contains(&Fit::Over) {
        // (at the band's right end: the same place on every tab)
        let gap = ui.available_width() - more_w;
        if gap > 0.0 {
            ui.add_space(gap);
        } else if drawn > 0 {
            rule(ui);
        }
        let r = ui.add(
            egui::Button::new(more_text(&band))
                .stroke(Stroke::new(1.0, pal.line))
                .min_size(vec2(more_w - 4.0, ROW_H * 2.0)),
        );
        crate::panels::read_as(ui, &r, &band.more_label);
        let r = r.on_hover_text(&band.more_tip);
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
                for (i, g) in band.more.iter().enumerate() {
                    if i > 0 || fits.contains(&Fit::Over) {
                        ui.separator();
                    }
                    ui.label(RichText::new(&g.caption).color(pal.dim).small());
                    ui.push_id(("more", g.id), |ui| {
                        for it in &g.items {
                            // (a command or a panel pressed: the menu goes; a field stays to be set)
                            if ui.horizontal(|ui| item_ui(ui, cx, &m, it)).inner {
                                ui.close();
                            }
                        }
                    });
                }
            });
    }
    cx.t.shell.band = crate::shell::BandFit {
        room: whole,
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

/// A group folded: a button of its caption and its value now (of its caption alone: nothing in it has one); pressed,
/// the group opens below it.
fn folded_group(ui: &mut egui::Ui, cx: &mut Ctx, m: &Models, g: &Group) {
    let pal = cx.u.pal;
    let mut job = egui::text::LayoutJob::default();
    let small = egui::TextStyle::Small.resolve(ui.style());
    let body = egui::TextStyle::Body.resolve(ui.style());
    let mut said = &g.caption;
    if !g.value.is_empty() {
        let dim = egui::text::TextFormat::simple(small.clone(), pal.dim);
        job.append(&format!("{}\n", g.caption), 0.0, dim);
        said = &g.value;
    }
    job.append(said, 0.0, egui::text::TextFormat::simple(body, pal.text));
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
        _ => columns(ui, cx, m, &g.items),
    }
}

/// What an item says under the pointer: what a press does, and, while it cannot be pressed, why.
fn said(r: egui::Response, it: &Item) -> egui::Response {
    let r = if it.tip.is_empty() { r } else { r.on_hover_text(&it.tip) };
    if it.why.is_empty() {
        r
    } else {
        r.on_disabled_hover_text(&it.why)
    }
}

/// An item: a command's button, a panel's, or a field by what it is. Whether a command was run or a panel opened
/// by it (a menu it is in closes then).
pub(crate) fn item_ui(ui: &mut egui::Ui, cx: &mut Ctx, m: &Models, it: &Item) -> bool {
    match it.kind {
        ItemKind::Command(id) => {
            let b = egui::Button::new(&it.label);
            let r = said(ui.add_enabled(it.enabled, b), it);
            if r.clicked()
                && let Some(c) = cx.s.command_for(id)
            {
                cx.run(c);
                return true;
            }
        }
        ItemKind::Panel { name, place: at } => {
            let Some(tab) = Tab::from_api_name(name) else {
                return false;
            };
            let on = match at {
                PanelPlace::Drop => cx.t.shell.drop.as_ref() == Some(&tab),
                PanelPlace::Below => crate::shell::tools_open(cx.s).contains(&tab),
                PanelPlace::Settings => false,
            };
            let r = said(ui.add_enabled(it.enabled, egui::Button::selectable(on, &it.label)), it);
            if r.clicked() {
                open_panel(cx, tab, r.rect.left());
                return true;
            }
        }
        ItemKind::Field(f) => {
            let r = ui
                .add_enabled_ui(it.enabled, |ui| field_ui(ui, cx, m, f, &it.label, &it.tip))
                .response;
            said(r, it);
        }
    }
    false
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

/// What a press of a field's choice does (`fields::Act`). `x`: where along the band a panel it opens drops from.
fn run_act(cx: &mut Ctx, act: &Act, x: f32) {
    match act {
        Act::Cmds(cmds) => {
            for c in cmds {
                cx.run(c.clone());
            }
        }
        Act::Id(id) => {
            if let Some(c) = cx.s.command_for(id) {
                cx.run(c);
            }
        }
        Act::Panel(name) => {
            if let Some(tab) = Tab::from_api_name(name) {
                cx.t.shell.drop = None;
                open_panel(cx, tab, x);
            }
        }
        Act::Ui(what) => match what.as_str() {
            "capture" => capture_now(cx),
            "optional" => {
                cx.t.capture.open_optional = true;
                cx.t.shell.drop = None;
                open_panel(cx, Tab::Capture, x);
            }
            "keep_layout" => cx.u.asks.push(Ask::KeepLayout),
            "reset_layout" => cx.u.asks.push(Ask::Reset),
            w => {
                if let Some(k) = w.strip_prefix("arrange:") {
                    cx.u.asks.push(Ask::Arrange(k.into()));
                }
            }
        },
    }
}

/// A field's choices as a list that opens, the one set shown (`fields::Shape::List`).
fn choice_combo(ui: &mut egui::Ui, cx: &mut Ctx, salt: &str, fm: &FieldModel, name: &str) {
    let mut go: Option<&Choice> = None;
    let r = egui::ComboBox::from_id_salt(salt)
        .selected_text(fm.value.as_deref().unwrap_or_default())
        .width(0.0)
        .show_ui(ui, |ui| {
            for c in &fm.choices {
                if ui.selectable_label(c.on, &c.label).clicked() {
                    go = Some(c);
                }
            }
        });
    crate::panels::read_as(ui, &r.response, name);
    if let Some(c) = go {
        run_act(cx, &c.act, r.response.rect.left());
    }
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
            // (the trigger: every line taken with the conditions the device can wait for)
            if !q.rows.is_empty() {
                ui.separator();
                ui.strong(t(cx, "start.trigger_lines"));
                look::hint(ui, &pal, t(cx, "start.trigger_tip"));
                if let Some(c) = trigger_rows(ui, &q.rows) {
                    picked = Some(c);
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

fn field_ui(ui: &mut egui::Ui, cx: &mut Ctx, m: &Models, f: Field, label: &str, tip: &str) {
    let pal = cx.u.pal;
    let quick = |k: QuickKind| m.quick.iter().find(|q| q.kind == k);
    let capturing = cx.s.capture.capturing();
    let dim = |text: &str| RichText::new(text).color(pal.dim);
    if !label.is_empty() && !matches!(f, Field::Shown | Field::Use | Field::Glitch) {
        let r = ui.label(dim(label));
        if !tip.is_empty() {
            r.on_hover_text(tip);
        }
    }
    // what a field's own button says under the pointer: what the field is for; greyed, why
    let hover = |r: egui::Response, why: &str| {
        let r = if tip.is_empty() { r } else { r.on_hover_text(tip) };
        if why.is_empty() {
            r
        } else {
            r.on_disabled_hover_text(why)
        }
    };
    let b = m.bulk.as_ref();
    match f {
        // ---- capture
        Field::Device => {
            let Some(q) = quick(QuickKind::Device) else { return };
            ui.vertical(|ui| {
                ui.add_enabled_ui(q.enabled && !capturing, |ui| quick_combo(ui, cx, q));
                let fm = cx.s.field_model(f, m);
                ui.horizontal(|ui| {
                    let open = fm.level == Some(wireskein_view::summary::Level::Ok);
                    look::dot(ui, if open { pal.pass } else { pal.dim });
                    ui.label(dim(fm.notes.first().map(String::as_str).unwrap_or_default()).small());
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
                let fm = cx.s.field_model(f, m);
                ui.add_enabled_ui(q.enabled && !capturing, |ui| {
                    let r = ui.button(format!("{} {} ▼", t(cx, "rb.lines"), q.value));
                    crate::panels::read_as(ui, &r, format!("{} {}", q.name, q.value));
                    let r = hover(r, &fm.why);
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
                // (that no device is open is said at the device, once; here under the pointer)
                if let Some(n) = fm.notes.first() {
                    ui.label(dim(n).small());
                }
            });
        }
        // how it is taken: the way set as a list's value, the ways with what each is for in the list (side by side
        // with what they say they took the room of two groups: the band folded one at 1366 px)
        Field::How => {
            let Some(q) = quick(QuickKind::How) else { return };
            let fm = cx.s.field_model(f, m);
            ui.vertical(|ui| {
                let r = ui.add_enabled_ui(q.enabled && !capturing && !q.choices.is_empty(), |ui| {
                    quick_combo(ui, cx, q)
                });
                hover(r.response, &fm.why);
                if let Some(n) = fm.notes.first() {
                    ui.label(dim(n).small());
                }
            });
        }
        Field::Trigger => {
            let Some(q) = quick(QuickKind::Trigger) else { return };
            let fm = cx.s.field_model(f, m);
            ui.vertical(|ui| {
                let r = ui.add_enabled_ui(q.enabled && !capturing, |ui| quick_combo(ui, cx, q));
                hover(r.response, &fm.why);
                if let Some(n) = fm.notes.first() {
                    ui.label(dim(n).small());
                }
            });
        }
        Field::Optional => {
            let fm = cx.s.field_model(f, m);
            ui.vertical(|ui| {
                match (&fm.alert, fm.notes.first()) {
                    (Some(g), _) => ui.label(RichText::new(g).color(pal.alert)),
                    (None, n) => ui.label(dim(n.map(String::as_str).unwrap_or_default())),
                };
                for (i, c) in fm.actions.iter().enumerate() {
                    let b = egui::Button::new(&c.label);
                    let r = ui.add(if i == 0 { b } else { b.small() });
                    if r.clicked() {
                        run_act(cx, &c.act, r.rect.left());
                    }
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
                // greyed until a capture can start: why under it and under the pointer
                let blocked = cx.s.capture_blocked();
                let key = key("capture.start");
                ui.vertical(|ui| {
                    let text = format!("● {}\n{key}", t(cx, "quick.capture"));
                    let b = look::go_button(&text, &pal).min_size(vec2(84.0, ROW_H * 2.0));
                    let r = ui.add_enabled(blocked.is_none(), b);
                    crate::panels::read_as(ui, &r, format!("{} {key}", t(cx, "quick.capture")));
                    let r = match &blocked {
                        Some(b) => r.on_disabled_hover_text(&b.text),
                        None => r,
                    };
                    if r.clicked() {
                        capture_now(cx);
                    }
                    if let Some(b) = &blocked {
                        ui.set_max_width(170.0);
                        ui.add(egui::Label::new(RichText::new(&b.text).color(pal.alert).small()).wrap());
                    }
                });
            }
        }
        // ---- the channels chosen
        Field::Target => {
            let fm = cx.s.field_model(f, m);
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    if fm.names.is_empty() {
                        ui.label(dim(t(cx, "rb.no_target")));
                    }
                    for n in &fm.names {
                        let c = wireskein_view::layout::Rgba::from_hex(&n.color)
                            .map(rgba)
                            .unwrap_or(pal.text);
                        ui.label(RichText::new(&n.name).color(c).strong().size(17.0));
                    }
                });
                ui.label(dim(fm.notes.first().map(String::as_str).unwrap_or_default()).small());
                ui.horizontal(|ui| {
                    // the channel before and after, in the lanes' order; then what is chosen let go
                    for c in &fm.actions {
                        let r = ui.add_enabled(c.enabled || !c.tip.is_empty(), egui::Button::new(&c.label).small());
                        let r = if c.tip.is_empty() {
                            r
                        } else {
                            crate::panels::read_as(ui, &r, &c.tip);
                            r.on_hover_text(&c.tip)
                        };
                        if r.clicked() {
                            run_act(cx, &c.act, r.rect.left());
                        }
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
            if b.is_none() {
                return;
            }
            let fm = cx.s.field_model(f, m);
            choice_combo(ui, cx, "rb-group", &fm, label);
        }
        Field::Order => {
            if b.is_none() {
                return;
            }
            let fm = cx.s.field_model(f, m);
            for c in &fm.actions {
                let r = ui.add_enabled(c.enabled, egui::Button::new(&c.label).small());
                crate::panels::read_as(ui, &r, &c.tip);
                if r.on_hover_text(&c.tip).clicked() {
                    run_act(cx, &c.act, 0.0);
                }
            }
        }
        Field::Role => {
            if b.is_none() {
                return;
            }
            let fm = cx.s.field_model(f, m);
            ui.vertical(|ui| {
                ui.label(fm.value.as_deref().unwrap_or_default());
                ui.horizontal(|ui| {
                    for c in &fm.actions {
                        let r = ui.add_enabled(c.enabled, egui::Button::new(&c.label));
                        let r = if c.tip.is_empty() { r } else { r.on_hover_text(&c.tip) };
                        if r.clicked() {
                            run_act(cx, &c.act, r.rect.left());
                        }
                    }
                });
                for n in &fm.notes {
                    ui.label(dim(n).small());
                }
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
                edit(
                    cx,
                    ChanEdit::Glitch(if on {
                        wireskein_view::fields::GLITCH_DEFAULT.into()
                    } else {
                        String::new()
                    }),
                );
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
            let fm = cx.s.field_model(f, m);
            let r = ui.menu_button(format!("{} ▼", t(cx, "menu.goto")), |ui| {
                for c in &fm.choices {
                    if ui.button(&c.label).clicked() {
                        run_act(cx, &c.act, 0.0);
                        ui.close();
                    }
                }
            });
            hover(r.response, "");
        }
        // ---- view
        // what else is done with the range: each says what it does, or why it cannot be used now
        Field::RangeMore => {
            let fm = cx.s.field_model(f, m);
            let name = format!("{} ▼", fm.value.clone().unwrap_or_default());
            let r = ui.menu_button(name, |ui| {
                for c in &fm.choices {
                    let r = ui.add_enabled(c.enabled, egui::Button::new(&c.label));
                    let r = r.on_hover_text(&c.tip).on_disabled_hover_text(&c.tip);
                    if r.clicked() {
                        run_act(cx, &c.act, 0.0);
                        ui.close();
                    }
                }
            });
            hover(r.response, "");
        }
        Field::TimeBase => {
            let fm = cx.s.field_model(f, m);
            choice_combo(ui, cx, "rb-timebase", &fm, t(cx, "menu.time_base"));
        }
        Field::Radix => {
            let fm = cx.s.field_model(f, m);
            choice_combo(ui, cx, "rb-radix", &fm, label);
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
            for c in lane_height_ui(ui, cx.s, "band") {
                cx.run(c);
            }
        }
        Field::Bands => {
            let fm = cx.s.field_model(f, m);
            let r = ui.menu_button(format!("{} ▼", t(cx, "bands.title")), |ui| {
                for c in &fm.checks {
                    let mut on = c.on.unwrap_or(false);
                    if ui.checkbox(&mut on, &c.label).clicked() {
                        cx.run(if on { c.set.clone() } else { c.unset.clone() });
                    }
                }
            });
            hover(r.response, "");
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

/// The lanes' height (the core's `Session::lane_height`): lower, the scale now in a field of a width of its own
/// (typed: set by hand), taller, and "Auto" shown pressed while the lanes are fitted to the view. The field is there
/// fitted or not, so what stands beside it does not move. `salt`: where it is drawn ("bar", "band"). The commands
/// its presses send.
pub(crate) fn lane_height_ui(ui: &mut egui::Ui, s: &wireskein_view::Session, salt: &str) -> Vec<Command> {
    let fm = s.lane_height();
    let mut cmds = vec![];
    let act = |c: &Choice, cmds: &mut Vec<Command>| match &c.act {
        Act::Cmds(v) => cmds.extend(v.iter().cloned()),
        Act::Id(id) => cmds.extend(s.command_for(id)),
        _ => {}
    };
    let step = |ui: &mut egui::Ui, c: &Choice, cmds: &mut Vec<Command>| {
        let r = ui.add(egui::Button::new(&c.label).small());
        crate::panels::read_as(ui, &r, &c.tip);
        if r.on_hover_text(&c.tip).clicked() {
            act(c, cmds);
        }
    };
    ui.spacing_mut().item_spacing.x = 3.0;
    if let Some(c) = fm.actions.first() {
        step(ui, c, &mut cmds);
    }
    if let Some(ty) = fm.typed.first() {
        let id = egui::Id::unique(("lane-height", salt));
        let shown = ty.value.clone().unwrap_or_default();
        let mut text: String = ui.data(|d| d.get_temp(id)).unwrap_or_else(|| shown.clone());
        ui.label(RichText::new(ty.suffix).weak());
        let r = ui.add(egui::TextEdit::singleline(&mut text).desired_width(34.0));
        crate::panels::read_as(ui, &r, &ty.label);
        if r.changed() {
            ui.data_mut(|d| d.insert_temp(id, text.clone()));
        }
        if r.lost_focus() {
            ui.data_mut(|d| d.remove::<String>(id));
            if text.trim() != shown {
                cmds.extend(s.typed_command(ty.edit, &text));
            }
        }
    }
    if let Some(c) = fm.actions.get(1) {
        step(ui, c, &mut cmds);
    }
    for c in &fm.choices {
        let r = ui.add(egui::Button::selectable(c.on, &c.label).small());
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, c.on, &c.label));
        if r.on_hover_text(&c.tip).clicked() {
            act(c, &mut cmds);
        }
    }
    cmds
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

/// "Capture" pressed: started with what is set. It never shows a panel instead: with nothing to capture from yet
/// or something wrong its buttons are greyed with why (`Session::capture_blocked`), and one asked for anyway (F5)
/// is refused in the same words by the core, which has the screen show the setting to put right
/// (`CaptureModel::nudge`).
pub(crate) fn capture_now(cx: &mut Ctx) {
    run_cap(cx, CaptureCmd::Start);
}

/// A line and the conditions it can be given, a row each (the trigger's: ↑ ↓ H L), two rows side by side; the one
/// set marked, pressed again off. What was pressed.
pub(crate) fn trigger_rows(ui: &mut egui::Ui, rows: &[wireskein_view::quick::QuickRow]) -> Option<CaptureCmd> {
    let mut picked = None;
    egui::Grid::new("trigger-rows")
        .num_columns(4)
        .spacing([10.0, 2.0])
        .show(ui, |ui| {
            for (i, r) in rows.iter().enumerate() {
                ui.label(RichText::new(&r.name).monospace());
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    for c in &r.choices {
                        let b = ui.add(egui::Button::selectable(c.on, &c.label).small());
                        b.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, c.on, &c.detail));
                        if b.on_hover_text(&c.detail).clicked() {
                            picked = Some(c.cmd.clone());
                        }
                    }
                });
                if i % 2 == 1 {
                    ui.end_row();
                }
            }
        });
    picked
}

/// The panel dropped below the band from a group (`Shell::drop`), over the waveform, until closed. `below`: the
/// room under the band.
pub fn dropped(ui: &mut egui::Ui, cx: &mut Ctx, below: Rect, salt: u64) {
    let Some(tab) = cx.t.shell.drop.clone() else { return };
    let Place::Drop(rt) = place(&tab) else {
        cx.t.shell.drop = None;
        return;
    };
    if rt != cx.s.screen.tab || cx.s.screen.folded {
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
