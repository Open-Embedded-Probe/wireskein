//! What the sides, the details and the settings are drawn with, so that the same thing looks the same everywhere: a
//! side's title, a section's head, a row of a name and its value, a line with a dot, an item of a list (its name, a
//! dimmer line under it, a value at its end), a folded part with what is in it said on its head, and the icons of
//! the bar on the left.

use crate::shell::Side;
use crate::theme::Pal;
use eframe::egui::{self, Align2, Color32, FontId, Pos2, Rect, Response, RichText, Sense, Shape, Stroke, pos2, vec2};

/// A side's (or the details') title.
pub fn title(ui: &mut egui::Ui, text: &str) {
    ui.label(RichText::new(text).size(17.0).strong());
}

/// A section's head: dimmer than the text, with room above it.
pub fn section(ui: &mut egui::Ui, pal: &Pal, text: &str) {
    ui.add_space(10.0);
    ui.label(RichText::new(text).color(pal.dim).strong());
}

/// A line of help: dim, small.
pub fn hint(ui: &mut egui::Ui, pal: &Pal, text: &str) {
    ui.label(RichText::new(text).color(pal.dim).small());
}

/// A name and its value, the value to the right (wrapped when it is long).
pub fn row(ui: &mut egui::Ui, pal: &Pal, name: &str, value: &str) {
    ui.spacing_mut().interact_size.y = 18.0;
    ui.horizontal_top(|ui| {
        let w = ui.available_width();
        let label = ui.add(egui::Label::new(RichText::new(name).color(pal.dim)).truncate());
        let left = (w - label.rect.width() - 12.0).max(40.0);
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
            ui.set_max_width(left);
            ui.add(egui::Label::new(value).wrap().halign(egui::Align::RIGHT));
        });
    });
}

/// A dot of a colour (a verdict, a level), as high as a line of text.
pub fn dot(ui: &mut egui::Ui, c: Color32) {
    let (r, _) = ui.allocate_exact_size(vec2(10.0, ui.spacing().interact_size.y.min(20.0)), Sense::hover());
    ui.painter().circle_filled(r.center(), 4.0, c);
}

/// A line with a dot before it, wrapped; given `link`, a click on it goes somewhere. True when clicked.
pub fn said(ui: &mut egui::Ui, c: Color32, text: &str, link: bool) -> bool {
    ui.horizontal_top(|ui| {
        dot(ui, c);
        let l = egui::Label::new(text).wrap();
        if link {
            ui.add(l.sense(Sense::click()))
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .clicked()
        } else {
            ui.add(l);
            false
        }
    })
    .inner
}

/// A text cut to a width with "…".
fn cut(ui: &egui::Ui, text: &str, font: FontId, color: Color32, width: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width.max(8.0));
    ui.fonts_mut(|f| f.layout_job(job))
}

/// An item of a list.
#[derive(Clone, Copy, Default)]
pub struct Item<'a> {
    pub on: bool,
    /// a dot before it, or (`bar`) a strip of the colour (a channel's)
    pub dot: Option<Color32>,
    pub bar: bool,
    /// one of several, of which one is set: a ring before it, filled where `on` (told by its form, not a colour)
    pub radio: bool,
    pub name: &'a str,
    pub detail: &'a str,
    pub value: &'a str,
    pub value_color: Option<Color32>,
    /// under the detail, in the colour of something to look at
    pub warn: Option<&'a str>,
}

impl Item<'_> {
    /// Drawn over the width there is; a click on it is the response's.
    pub fn show(self, ui: &mut egui::Ui, pal: &Pal) -> Response {
        let body = egui::TextStyle::Body.resolve(ui.style());
        let small = egui::TextStyle::Small.resolve(ui.style());
        let w = ui.available_width();
        let left = if self.dot.is_some() || self.radio { 22.0 } else { 8.0 };
        let value = cut(
            ui,
            self.value,
            body.clone(),
            self.value_color.unwrap_or(pal.dim),
            (w * 0.6).max(40.0),
        );
        let name = cut(ui, self.name, body, pal.text, w - left - value.size().x - 20.0);
        let detail = (!self.detail.is_empty()).then(|| cut(ui, self.detail, small.clone(), pal.dim, w - left - 8.0));
        let warn = self.warn.map(|t| cut(ui, t, small, pal.alert, w - left - 8.0));
        let mut h = name.size().y + 8.0;
        for g in [&detail, &warn].into_iter().flatten() {
            h += g.size().y + 1.0;
        }
        let elided = name.elided || detail.as_ref().is_some_and(|g| g.elided) || value.elided;
        let (rect, r) = ui.allocate_exact_size(vec2(w, h), Sense::click());
        let whole = [self.name, self.detail, self.value, self.warn.unwrap_or("")]
            .into_iter()
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, self.on, &whole));
        if ui.is_rect_visible(rect) {
            let p = ui.painter();
            if self.on {
                p.rect_filled(rect, 5.0, pal.on);
            } else if r.hovered() || r.has_focus() {
                p.rect_filled(rect, 5.0, pal.raise);
            }
            let mut y = rect.top() + 4.0;
            if self.radio {
                let c = pos2(rect.left() + 12.0, y + name.size().y / 2.0);
                let ink = if self.on { pal.text } else { pal.dim };
                p.circle_stroke(c, 5.0, egui::Stroke::new(1.5, ink));
                if self.on {
                    p.circle_filled(c, 2.8, ink);
                }
            } else if let Some(c) = self.dot {
                let cy = y + name.size().y / 2.0;
                if self.bar {
                    p.rect_filled(
                        Rect::from_center_size(pos2(rect.left() + 12.0, cy), vec2(4.0, 15.0)),
                        1.0,
                        c,
                    );
                } else {
                    p.circle_filled(pos2(rect.left() + 12.0, cy), 4.0, c);
                }
            }
            p.galley(
                pos2(rect.right() - 8.0 - value.size().x, y),
                value,
                self.value_color.unwrap_or(pal.dim),
            );
            let x = rect.left() + left;
            let step = name.size().y + 1.0;
            p.galley(pos2(x, y), name, pal.text);
            y += step;
            for (g, c) in [(detail, pal.dim), (warn, pal.alert)] {
                if let Some(g) = g {
                    let s = g.size().y + 1.0;
                    p.galley(pos2(x, y), g, c);
                    y += s;
                }
            }
        }
        if elided { r.on_hover_text(whole) } else { r }
    }
}

/// A folded part: its head says what is in it while it is folded (`what`). `open`: unfolded now.
pub fn folded<R>(
    ui: &mut egui::Ui,
    pal: &Pal,
    id: &str,
    name: &str,
    what: Option<&str>,
    open: bool,
    body: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    ui.add_space(6.0);
    let mut head = egui::text::LayoutJob::default();
    let font = egui::TextStyle::Body.resolve(ui.style());
    head.append(name, 0.0, egui::text::TextFormat::simple(font, pal.text));
    if let Some(w) = what.filter(|w| !w.is_empty()) {
        let small = egui::TextStyle::Small.resolve(ui.style());
        head.append(w, 10.0, egui::text::TextFormat::simple(small, pal.alert));
    }
    egui::CollapsingHeader::new(head)
        .id_salt(id)
        .default_open(false)
        .open(open.then_some(true))
        .show(ui, body)
        .body_returned
}

/// The green button.
pub fn go_button<'a>(text: &str, pal: &Pal) -> egui::Button<'a> {
    egui::Button::new(RichText::new(text).color(Color32::WHITE).strong()).fill(pal.go)
}

/// The red one that stops what the green one started.
pub fn stop_button<'a>(text: &str, pal: &Pal) -> egui::Button<'a> {
    egui::Button::new(RichText::new(text).color(Color32::WHITE).strong()).fill(pal.fail.gamma_multiply(0.85))
}

/// An icon of the bar on the left (None: the settings'), drawn in a square of 24 units.
pub fn icon(p: &egui::Painter, r: Rect, side: Option<Side>, c: Color32) {
    let k = r.width() / 24.0;
    let at = |x: f32, y: f32| pos2(r.left() + x * k, r.top() + y * k);
    let st = Stroke::new(1.7 * k.max(0.8), c);
    let line = |v: &[(f32, f32)]| {
        let pts: Vec<Pos2> = v.iter().map(|(x, y)| at(*x, *y)).collect();
        p.add(Shape::line(pts, st));
    };
    match side {
        // a record button
        Some(Side::Capture) => {
            p.circle_stroke(at(12.0, 12.0), 8.0 * k, st);
            p.circle_filled(at(12.0, 12.0), 3.6 * k, c);
        }
        // a tick
        Some(Side::Results) => line(&[(4.0, 12.0), (9.0, 17.0), (20.0, 6.0)]),
        // a square wave
        Some(Side::Channels) => line(&[
            (2.0, 16.0),
            (6.0, 16.0),
            (6.0, 8.0),
            (11.0, 8.0),
            (11.0, 16.0),
            (16.0, 16.0),
            (16.0, 8.0),
            (22.0, 8.0),
        ]),
        // a glass
        Some(Side::Find) => {
            p.circle_stroke(at(10.5, 10.5), 6.0 * k, st);
            line(&[(15.0, 15.0), (21.0, 21.0)]);
        }
        // a ruler
        Some(Side::Measure) => {
            line(&[(3.0, 17.0), (17.0, 3.0), (21.0, 7.0), (7.0, 21.0), (3.0, 17.0)]);
            line(&[(8.0, 12.0), (10.0, 14.0)]);
            line(&[(11.0, 9.0), (13.0, 11.0)]);
            line(&[(14.0, 6.0), (16.0, 8.0)]);
        }
        // a wheel
        None => {
            p.circle_stroke(at(12.0, 12.0), 5.4 * k, st);
            p.circle_filled(at(12.0, 12.0), 1.8 * k, c);
            for i in 0..8 {
                let a = std::f32::consts::TAU * i as f32 / 8.0;
                let v = vec2(a.cos(), a.sin());
                p.line_segment([at(12.0, 12.0) + v * 5.8 * k, at(12.0, 12.0) + v * 9.0 * k], st);
            }
        }
    }
}

/// An item of the bar on the left: its icon over its word.
pub fn rail_button(ui: &mut egui::Ui, pal: &Pal, side: Option<Side>, text: &str, on: bool) -> Response {
    let font = FontId::proportional(crate::theme::TEXT_SMALL);
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 52.0), Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, on, text));
    let c = if on || r.hovered() { pal.text } else { pal.dim };
    let p = ui.painter();
    if on {
        p.rect_filled(rect, 6.0, pal.on);
    } else if r.hovered() || r.has_focus() {
        p.rect_filled(rect, 6.0, pal.raise);
    }
    icon(
        p,
        Rect::from_center_size(pos2(rect.center().x, rect.top() + 18.0), vec2(21.0, 21.0)),
        side,
        c,
    );
    p.text(
        pos2(rect.center().x, rect.bottom() - 11.0),
        Align2::CENTER_CENTER,
        text,
        font,
        c,
    );
    r
}
