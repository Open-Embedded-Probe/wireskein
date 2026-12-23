//! A picture of a panel drawn away from the window (the view as PNG: the automation API's `GET /api/screenshot`,
//! Export PNG): egui run in a context of its own on a surface of the size asked, its shapes tessellated and the
//! triangles filled on the CPU. It needs no window and no GPU, so it works while the window is hidden or
//! minimised, in a window of its own and in the tests.

use eframe::egui::{self, Color32, TextureId, epaint};
use std::collections::HashMap;

/// A context of its own with the textures it made (its font atlas).
pub struct Offscreen {
    pub ctx: egui::Context,
    tex: HashMap<TextureId, Texture>,
    fonts: bool,
    /// the pointer held there in the runs (points on the surface; None: no pointer)
    pub pointer: Option<egui::Pos2>,
    /// more input for the next run (a click that opens a menu)
    pub events: Vec<egui::Event>,
}

struct Texture {
    w: usize,
    h: usize,
    px: Vec<[f32; 4]>,
}

impl Texture {
    /// The texel at (u, v) (0..1), between the four nearest (premultiplied, 0..1).
    fn sample(&self, u: f32, v: f32) -> [f32; 4] {
        let x = (u * self.w as f32 - 0.5).clamp(0.0, (self.w - 1) as f32);
        let y = (v * self.h as f32 - 0.5).clamp(0.0, (self.h - 1) as f32);
        let (x0, y0) = (x.floor() as usize, y.floor() as usize);
        let (x1, y1) = ((x0 + 1).min(self.w - 1), (y0 + 1).min(self.h - 1));
        let (fx, fy) = (x - x0 as f32, y - y0 as f32);
        let p = |x: usize, y: usize| self.px[y * self.w + x];
        let (a, b, c, d) = (p(x0, y0), p(x1, y0), p(x0, y1), p(x1, y1));
        let mut o = [0.0; 4];
        for i in 0..4 {
            let top = a[i] + (b[i] - a[i]) * fx;
            let bot = c[i] + (d[i] - c[i]) * fx;
            o[i] = top + (bot - top) * fy;
        }
        o
    }
}

impl Default for Offscreen {
    fn default() -> Self {
        Offscreen::new()
    }
}

impl Offscreen {
    pub fn new() -> Offscreen {
        Offscreen {
            ctx: egui::Context::default(),
            tex: HashMap::new(),
            pointer: None,
            events: vec![],
            fonts: false,
        }
    }

    fn apply(&mut self, d: &epaint::textures::TexturesDelta) {
        for (id, deltas) in &d.set {
            for delta in deltas.iter() {
                let epaint::ImageData::Color(img) = &delta.image;
                let [w, h] = img.resolution();
                let px: Vec<[f32; 4]> = img
                    .pixels()
                    .iter()
                    .map(|c| c.to_array().map(|x| x as f32 / 255.0))
                    .collect();
                match delta.pos {
                    None => {
                        self.tex.insert(*id, Texture { w, h, px });
                    }
                    Some([x0, y0]) => {
                        if let Some(t) = self.tex.get_mut(id) {
                            for y in 0..h {
                                for x in 0..w {
                                    if x0 + x < t.w && y0 + y < t.h {
                                        t.px[(y0 + y) * t.w + x0 + x] = px[y * w + x];
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        for id in &d.free {
            self.tex.remove(id);
        }
    }

    /// `draw` run on a surface of `size` points at `ppp` pixels a point, in the theme given; `passes` times (the
    /// first lays out what the next ones measure), the last one's output given back with its textures applied.
    pub fn run(
        &mut self,
        size: egui::Vec2,
        ppp: f32,
        dark: bool,
        passes: usize,
        mut draw: impl FnMut(&mut egui::Ui, usize),
    ) -> egui::FullOutput {
        if !std::mem::replace(&mut self.fonts, true) {
            crate::theme::install_fonts(&self.ctx, false);
            self.ctx.all_styles_mut(|s| {
                s.animation_time = 0.0;
                s.visuals.text_cursor.blink = false;
            });
        }
        self.ctx
            .set_theme(if dark { egui::Theme::Dark } else { egui::Theme::Light });
        let mut input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            ..Default::default()
        };
        if let Some(v) = input.viewports.get_mut(&egui::ViewportId::ROOT) {
            v.native_pixels_per_point = Some(ppp);
        }
        // the pointer held where asked, else gone: one held for an earlier picture is not drawn in this one
        input.events.push(match self.pointer {
            Some(p) => egui::Event::PointerMoved(p),
            None => egui::Event::PointerGone,
        });
        input.events.append(&mut self.events);
        let mut last = None;
        for pass in 0..passes.max(1) {
            let mut out = self.ctx.run_ui(input.clone(), |ui| draw(ui, pass));
            // (what was done is done once)
            input.events.clear();
            self.apply(&out.textures_delta);
            out.textures_delta.clear();
            last = Some(out);
        }
        last.expect("a pass was run")
    }

    /// The output's shapes as RGBA pixels (`w` × `h`, straight alpha) over `bg`.
    pub fn paint(&mut self, out: egui::FullOutput, w: usize, h: usize, bg: Color32) -> Vec<u8> {
        let ppp = out.pixels_per_point;
        let prims = self.ctx.tessellate(out.shapes, ppp);
        let bgf = bg.to_array().map(|x| x as f32 / 255.0);
        let mut buf: Vec<[f32; 4]> = vec![[bgf[0], bgf[1], bgf[2], 1.0]; w * h];
        for p in &prims {
            let epaint::Primitive::Mesh(m) = &p.primitive else {
                continue;
            };
            let clip = [
                (p.clip_rect.min.x * ppp).floor().max(0.0) as i64,
                (p.clip_rect.min.y * ppp).floor().max(0.0) as i64,
                ((p.clip_rect.max.x * ppp).ceil() as i64).min(w as i64),
                ((p.clip_rect.max.y * ppp).ceil() as i64).min(h as i64),
            ];
            if clip[0] >= clip[2] || clip[1] >= clip[3] {
                continue;
            }
            let tex = self.tex.get(&m.texture_id);
            for &[a, b, c] in m.indices.as_chunks::<3>().0 {
                let v = [
                    &m.vertices[a as usize],
                    &m.vertices[b as usize],
                    &m.vertices[c as usize],
                ];
                fill(&mut buf, w, clip, ppp, v, tex);
            }
        }
        buf.iter()
            .flat_map(|c| {
                let a = c[3].clamp(0.0, 1.0);
                let un = |x: f32| {
                    if a > 0.0 {
                        ((x / a).clamp(0.0, 1.0) * 255.0).round() as u8
                    } else {
                        0
                    }
                };
                [un(c[0]), un(c[1]), un(c[2]), (a * 255.0).round() as u8]
            })
            .collect()
    }
}

/// Whether an edge from a to b is a top or a left one (the pixels on it are filled by this triangle alone).
fn top_left(a: egui::Pos2, b: egui::Pos2, ccw: bool) -> bool {
    let (dx, dy) = if ccw {
        (b.x - a.x, b.y - a.y)
    } else {
        (a.x - b.x, a.y - b.y)
    };
    (dy == 0.0 && dx < 0.0) || dy > 0.0
}

/// One triangle filled into `buf` (premultiplied colours, blended over).
fn fill(buf: &mut [[f32; 4]], w: usize, clip: [i64; 4], ppp: f32, v: [&epaint::Vertex; 3], tex: Option<&Texture>) {
    let p = [v[0].pos * ppp, v[1].pos * ppp, v[2].pos * ppp];
    let edge = |a: egui::Pos2, b: egui::Pos2, c: egui::Pos2| (b.x - a.x) * (c.y - a.y) - (b.y - a.y) * (c.x - a.x);
    let area = edge(p[0], p[1], p[2]);
    if area.abs() < 1e-6 {
        return;
    }
    let ccw = area > 0.0;
    let x0 = (p[0].x.min(p[1].x).min(p[2].x).floor() as i64).max(clip[0]);
    let y0 = (p[0].y.min(p[1].y).min(p[2].y).floor() as i64).max(clip[1]);
    let x1 = (p[0].x.max(p[1].x).max(p[2].x).ceil() as i64).min(clip[2]);
    let y1 = (p[0].y.max(p[1].y).max(p[2].y).ceil() as i64).min(clip[3]);
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let col = v.map(|x| x.color.to_array().map(|c| c as f32 / 255.0));
    let same_uv = v[0].uv == v[1].uv && v[1].uv == v[2].uv;
    let flat_tex = match tex {
        None => Some([1.0; 4]),
        Some(t) if same_uv => Some(t.sample(v[0].uv.x, v[0].uv.y)),
        _ => None,
    };
    let same_col = col[0] == col[1] && col[1] == col[2];
    let tl = [
        top_left(p[1], p[2], ccw),
        top_left(p[2], p[0], ccw),
        top_left(p[0], p[1], ccw),
    ];
    let inv = 1.0 / area;
    for y in y0..y1 {
        let py = y as f32 + 0.5;
        for x in x0..x1 {
            let q = egui::pos2(x as f32 + 0.5, py);
            let mut b = [
                edge(p[1], p[2], q) * inv,
                edge(p[2], p[0], q) * inv,
                edge(p[0], p[1], q) * inv,
            ];
            let inside = (0..3).all(|i| b[i] > 0.0 || (b[i] == 0.0 && tl[i]));
            if !inside {
                continue;
            }
            let s = b[0] + b[1] + b[2];
            for k in &mut b {
                *k /= s;
            }
            let c = if same_col {
                col[0]
            } else {
                let mut c = [0.0; 4];
                for (i, ci) in c.iter_mut().enumerate() {
                    *ci = col[0][i] * b[0] + col[1][i] * b[1] + col[2][i] * b[2];
                }
                c
            };
            let t = match (flat_tex, tex) {
                (Some(t), _) => t,
                (None, Some(t)) => {
                    let u = v[0].uv.x * b[0] + v[1].uv.x * b[1] + v[2].uv.x * b[2];
                    let vv = v[0].uv.y * b[0] + v[1].uv.y * b[1] + v[2].uv.y * b[2];
                    t.sample(u, vv)
                }
                (None, None) => [1.0; 4],
            };
            let src = [c[0] * t[0], c[1] * t[1], c[2] * t[2], c[3] * t[3]];
            if src[3] <= 0.0 && src[0] <= 0.0 && src[1] <= 0.0 && src[2] <= 0.0 {
                continue;
            }
            let d = &mut buf[y as usize * w + x as usize];
            let k = 1.0 - src[3].clamp(0.0, 1.0);
            for i in 0..4 {
                d[i] = src[i] + d[i] * k;
            }
        }
    }
}

/// A picture of a waveform view asked for: which view (the focused one by default), the ticks [t0, t1) it shows
/// (as the view shows now by default), its size in points (as drawn now, else 1200 × 600) and pixels a point (the
/// window's).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ViewShot {
    pub view: Option<u32>,
    pub range: Option<(wireskein_view::Tick, wireskein_view::Tick)>,
    pub size: Option<(f32, f32)>,
    pub scale: Option<f32>,
    /// the pointer held at (x, y) points from the view's top left: what it shows there drawn as the screen draws
    /// it (the time under it in the ruler, an item's or a lane name's tip)
    pub pointer: Option<(f32, f32)>,
}

/// The largest side of a picture, in pixels.
pub const MAX_SIDE: f32 = 8192.0;

/// A waveform view of a tab drawn on its own from the tab's parts (its session and `TabUi`, the app's `Ui`), as RGBA
/// pixels (straight alpha) with its width and height; `ppp`: the window's pixels a point. A view of its own is made
/// for it in that session (the user's views stay as they are) and let go after.
pub fn view_image_in(
    cx: &mut crate::app::Ctx,
    off: &mut Offscreen,
    window_ppp: f32,
    ask: &ViewShot,
) -> Result<(Vec<u8>, u32, u32), String> {
    use wireskein_view::command::{Command, ViewId};
    if cx.s.doc.is_none() {
        return Err("no recording open".into());
    }
    let view = ViewId(ask.view.unwrap_or(cx.s.focus.0));
    let vp = cx.s.view_by(view).ok_or(format!("no view {}", view.0))?.vp;
    let shown = cx.t.wave_rects.get(&view.0).map(|r| (r.width(), r.height()));
    let (w, h) = ask.size.or(shown).unwrap_or((1200.0, 600.0));
    let ppp = ask.scale.unwrap_or(window_ppp).clamp(0.5, 4.0);
    let w = w.clamp(crate::wave::LABEL_W + 40.0, MAX_SIDE / ppp);
    let h = h.clamp(80.0, MAX_SIDE / ppp);
    let (t0, t1) = match ask.range {
        Some((a, b)) => (a as f64, b as f64),
        None => (vp.t0, vp.t1()),
    };
    // a view of its own, unlinked, showing the range across the plot's width
    let focus = cx.s.focus;
    cx.s.apply(Command::FocusView(view))?;
    cx.s.apply(Command::AddView)?;
    let tmp = cx.s.focus;
    let plot_w = (w - crate::wave::LABEL_W).max(10.0);
    let _ = cx.s.apply(Command::ResizeView {
        view: tmp,
        width: plot_w,
    });
    let _ =
        cx.s.apply(Command::SetViewport(wireskein_view::Viewport::showing(t0, t1, plot_w)));
    let _ = cx.s.apply(Command::FocusView(focus));
    let dark = cx.u.pal.dark;
    let draw = |cx: &mut crate::app::Ctx, off: &mut Offscreen, hh: f32, passes: usize| {
        off.run(egui::vec2(w, hh), ppp, dark, passes, |ui, _| {
            let mut c = crate::app::Ctx {
                s: &mut *cx.s,
                u: &mut *cx.u,
                t: &mut *cx.t,
            };
            crate::wave::show(ui, &mut c, tmp);
        })
    };
    // the view's bar above it: measured first, then the surface made that much taller
    let _ = draw(cx, off, h + 60.0, 1);
    let top = cx.t.wave_rects.get(&tmp.0).map(|r| r.top()).unwrap_or(0.0);
    // the pointer, held over the view as asked (the first of the passes moves the session's hover there)
    let left = cx.t.wave_rects.get(&tmp.0).map(|r| r.left()).unwrap_or(0.0);
    off.pointer = ask.pointer.map(|(x, y)| egui::pos2(left + x, top + y));
    let out = draw(cx, off, h + top, if ask.pointer.is_some() { 3 } else { 2 });
    if off.pointer.take().is_some() {
        let _ = cx.s.apply(Command::HoverEnd);
    }
    let rect = cx.t.wave_rects.get(&tmp.0).copied();
    let (sw, sh) = ((w * ppp).round() as usize, ((h + top) * ppp).round() as usize);
    let bg = cx.u.pal.bg;
    let px = off.paint(out, sw, sh, bg);
    cx.t.waves.remove(&tmp.0);
    cx.t.wave_rects.remove(&tmp.0);
    let _ = cx.s.apply(Command::CloseView(tmp));
    let _ = cx.s.apply(Command::FocusView(focus));
    let r = rect.ok_or("the view was not drawn")?;
    let x0 = ((r.left() * ppp).max(0.0) as usize).min(sw);
    let y0 = ((r.top() * ppp).max(0.0) as usize).min(sh);
    let cw = ((r.width() * ppp).round() as usize).min(sw - x0);
    let ch = ((r.height() * ppp).round() as usize).min(sh - y0);
    if cw == 0 || ch == 0 {
        return Err("the view was not drawn".into());
    }
    Ok((crate::png::crop(&px, sw, x0, y0, cw, ch), cw as u32, ch as u32))
}

/// A panel of a tab (a tool's: the persistence, XY, ...) drawn on its own from the tab's parts at `w` × `h` points
/// and `ppp` pixels a point, as RGBA pixels (straight alpha) with its width and height: what the panel draws, without
/// a window. Three passes: the first lays it out, the textures it makes (the persistence's grid) are there for the
/// last. The commands its controls send on the way are run, as in the window.
pub fn panel_image_in(
    cx: &mut crate::app::Ctx,
    off: &mut Offscreen,
    tab: &crate::app::Tab,
    (w, h): (f32, f32),
    ppp: f32,
) -> (Vec<u8>, u32, u32) {
    let ppp = ppp.clamp(0.5, 4.0);
    let (w, h) = (w.clamp(40.0, MAX_SIDE / ppp), h.clamp(40.0, MAX_SIDE / ppp));
    let (dark, bg) = (cx.u.pal.dark, cx.u.pal.bg);
    let out = off.run(egui::vec2(w, h), ppp, dark, 3, |ui, _| {
        let mut c = crate::app::Ctx {
            s: &mut *cx.s,
            u: &mut *cx.u,
            t: &mut *cx.t,
        };
        egui::Frame::new()
            .inner_margin(8.0)
            .show(ui, |ui| crate::panels::panel(ui, &mut c, tab));
    });
    let (sw, sh) = ((w * ppp).round() as usize, (h * ppp).round() as usize);
    let px = off.paint(out, sw, sh, bg);
    (px, sw as u32, sh as u32)
}

impl crate::App {
    /// A waveform view of the tab in front drawn on its own (`view_image_at`).
    pub fn view_image(&mut self, ask: &ViewShot) -> Result<(Vec<u8>, u32, u32), String> {
        self.view_image_at(self.active_tab(), ask)
    }

    /// A waveform view of tab i drawn on its own from its parts, whether in front or not (`view_image_in`): no
    /// tab brought to the front.
    pub fn view_image_at(&mut self, i: usize, ask: &ViewShot) -> Result<(Vec<u8>, u32, u32), String> {
        let mut off = self.offscreen.take().unwrap_or_default();
        let ppp = self.ppp;
        let r = match self.tab_parts(i) {
            Some((mut cx, _)) => view_image_in(&mut cx, &mut off, ppp, ask),
            None => Err(format!("no tab {i}")),
        };
        self.offscreen = Some(off);
        r
    }

    /// The whole window drawn away from it at `w` × `h` points and `ppp` pixels a point, as RGBA pixels with their
    /// width and height (the tests' pictures of the screen): `passes` frames run, the last one painted. `work`: the
    /// work behind done before each as in the window (`frame`); without it only drawn, so that a state that passes
    /// (a capture just begun) stays to be pictured.
    pub fn window_image(&mut self, (w, h): (f32, f32), ppp: f32, passes: usize, work: bool) -> (Vec<u8>, u32, u32) {
        let mut off = self.offscreen.take().unwrap_or_default();
        let (dark, bg) = (self.u.pal.dark, self.u.pal.bg);
        let out = off.run(egui::vec2(w, h), ppp, dark, passes.max(2), |ui, _| {
            if work { self.frame(ui) } else { self.draw(ui) }
        });
        let (sw, sh) = ((w * ppp).round() as usize, (h * ppp).round() as usize);
        let px = off.paint(out, sw, sh, bg);
        self.offscreen = Some(off);
        (px, sw as u32, sh as u32)
    }

    /// A panel of the tab in front drawn on its own (`panel_image_at`; the tests' pictures).
    pub fn panel_image(&mut self, tab: &crate::app::Tab, size: (f32, f32), ppp: f32) -> (Vec<u8>, u32, u32) {
        self.panel_image_at(self.active_tab(), tab, size, ppp)
    }

    /// A panel of tab i drawn on its own from its parts (`panel_image_in`), no tab brought to the front.
    pub fn panel_image_at(
        &mut self,
        i: usize,
        tab: &crate::app::Tab,
        size: (f32, f32),
        ppp: f32,
    ) -> (Vec<u8>, u32, u32) {
        let mut off = self.offscreen.take().unwrap_or_default();
        let r = match self.tab_parts(i) {
            Some((mut cx, _)) => panel_image_in(&mut cx, &mut off, tab, size, ppp),
            None => (vec![], 0, 0),
        };
        self.offscreen = Some(off);
        r
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_red_square_on_grey() {
        let mut o = Offscreen::new();
        let out = o.run(egui::vec2(40.0, 30.0), 1.0, true, 1, |ui, _| {
            ui.painter().rect_filled(
                egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(10.0, 10.0)),
                0.0,
                Color32::RED,
            );
            ui.painter().text(
                egui::pos2(22.0, 5.0),
                egui::Align2::LEFT_TOP,
                "W",
                egui::FontId::monospace(14.0),
                Color32::WHITE,
            );
        });
        let px = o.paint(out, 40, 30, Color32::from_gray(40));
        let at = |x: usize, y: usize| &px[(y * 40 + x) * 4..(y * 40 + x) * 4 + 4];
        assert_eq!(at(15, 15), &[255, 0, 0, 255]);
        assert_eq!(at(2, 2), &[40, 40, 40, 255]);
        // the letter drawn from the font atlas: some bright pixels right of the square
        let bright = (0..30)
            .flat_map(|y| (22..40).map(move |x| (x, y)))
            .filter(|&(x, y)| at(x, y)[0] > 150)
            .count();
        assert!(bright > 5, "{bright}");
        // twice the pixels a point
        let out = o.run(egui::vec2(40.0, 30.0), 2.0, true, 1, |ui, _| {
            ui.painter().rect_filled(
                egui::Rect::from_min_size(egui::pos2(10.0, 10.0), egui::vec2(10.0, 10.0)),
                0.0,
                Color32::RED,
            );
        });
        let px = o.paint(out, 80, 60, Color32::BLACK);
        assert_eq!(&px[(30 * 80 + 30) * 4..(30 * 80 + 30) * 4 + 4], &[255, 0, 0, 255]);
        assert_eq!(&px[(10 * 80 + 10) * 4..(10 * 80 + 10) * 4 + 4], &[0, 0, 0, 255]);
    }
}
