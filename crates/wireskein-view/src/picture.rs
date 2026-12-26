//! The waveform alone as a picture in a file (SVG): the ruler, the lanes with their names, the buses read, the markers
//! and callouts the recording keeps, drawn from the same display list as the apps' waveform (`paint`), with no window,
//! no GPU and no browser. For a document, a report or a web page: sharp at any size, its texts as text.
//!
//! Both command lines (`image`) call `file`, so they give the same bytes; an app gives what a view shows (`of`).
//!
//! The colours are the apps' (`DARK`, `LIGHT`), greys for print (`MONO`), or both in one file (`Theme::Auto`: the reader's system decides). The
//! texts are in the reader's own fonts: their widths are estimated here, so a text's room is left a little loose.

use crate::Session;
#[cfg(feature = "native")]
use crate::command::Command;
use crate::command::ViewId;
use crate::paint::{self, Areas, Paint, PointerView, Text, pal};
use crate::scene::LaneContent;
use crate::text::Lang;
use std::fmt::Write;

/// The theme's colours, in the order of `paint::pal`.
pub type Palette = [&'static str; pal::N];

/// The apps' dark theme (web/src/gpu.ts `DARK`).
pub const DARK: Palette = [
    "#15171c", "#1a1d23", "#2a2e36", "#dde1e8", "#8a93a3", "#6cb4ff", "#ffd14a", "#ff6bd6", "#5fe3ff", "#f2a63b",
    "#2f5d8c", "#8a6d1f", "#a0561a", "#b0303a", "#5a5a66", "#ffffff", "#3fb950", "#f04a4a", "#e3b341", "#f07a3a",
    "#e39a2a", "#a48cf5",
];
/// The apps' light theme (web/src/gpu.ts `LIGHT`).
pub const LIGHT: Palette = [
    "#fbfbfc", "#f1f3f6", "#dce0e6", "#1d222b", "#6a7280", "#1d6fd6", "#c27a00", "#d02fa8", "#008eb0", "#c86a00",
    "#c9dcf2", "#f3e1a6", "#f6c699", "#f2aeb3", "#c8c8d0", "#101010", "#1e8e3e", "#d02424", "#e3b341", "#f07a3a",
    "#e39a2a", "#6a4fd0",
];
/// For print, with no colour: white paper, the waves and the texts black, the boxes in greys a black text is read on
/// (the worse the box, the darker), no stripes under the lanes.
pub const MONO: Palette = [
    "#ffffff", "none", "#c8c8c8", "#000000", "#505050", "#000000", "#404040", "#404040", "#707070", "#404040",
    "#e2e2e2", "#d2d2d2", "#bebebe", "#a0a0a0", "#d0d0d0", "#000000", "#404040", "#000000", "#909090", "#606060",
    "#707070", "#707070",
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Light,
    Dark,
    /// black and greys on white, for print
    Mono,
    /// light, and dark where the reader's system is dark
    Auto,
}

impl Theme {
    pub fn named(s: &str) -> Option<Theme> {
        Some(match s {
            "light" => Theme::Light,
            "dark" => Theme::Dark,
            "mono" => Theme::Mono,
            "auto" => Theme::Auto,
            _ => return None,
        })
    }
}

pub const WIDTH: f32 = 1000.0;
/// The least and the most a side may be.
pub const SIDE: (f32, f32) = (200.0, 8192.0);
/// A character's width in the monospace font of 11 px the boxes' texts are in.
const CHAR_PX: f32 = 6.7;
const SANS: &str = "system-ui,-apple-system,'Segoe UI','Noto Sans JP','Yu Gothic UI',Meiryo,sans-serif";
const FIXED: &str = "ui-monospace,SFMono-Regular,Menlo,Consolas,'Noto Sans Mono CJK JP',monospace";

/// The picture's own view, there while it is drawn (the user's are counted from 1).
const OWN: ViewId = ViewId(u32::MAX);

/// How a picture is made.
#[derive(Clone, Debug)]
pub struct Look {
    pub width: f32,
    /// None: as tall as its lanes
    pub height: Option<f32>,
    pub theme: Theme,
}

impl Default for Look {
    fn default() -> Look {
        Look {
            width: WIDTH,
            height: None,
            theme: Theme::Light,
        }
    }
}

/// What is asked of a recording's file.
pub struct Request<'a> {
    pub path: &'a std::path::Path,
    pub part: usize,
    /// times as typed ("1.5ms", "20 us"; None: the recording's start, its end)
    pub from: Option<&'a str>,
    pub to: Option<&'a str>,
    /// only these channels, in this order (empty: as the recording's layout has them)
    pub lines: Vec<String>,
    /// the waveform as captured: no bus read
    pub plain: bool,
    pub lang: Lang,
    pub look: Look,
}

/// A recording's file as an SVG.
#[cfg(feature = "native")]
pub fn file(r: &Request) -> Result<String, String> {
    let doc = crate::document::Document::open_path(r.path, r.part)?;
    let n = doc.n_ticks;
    let hz = doc.tick_hz;
    let tick = |t: Option<&str>, or: crate::Tick| -> Result<f64, String> {
        let Some(t) = t else { return Ok(or as f64) };
        let s = crate::time::parse_secs(t, false).ok_or_else(|| format!("not a time: {t}"))?;
        Ok((s * hz).clamp(0.0, n as f64))
    };
    let (a, b) = (tick(r.from, 0)?, tick(r.to, n)?);
    if b <= a {
        return Err(format!("an empty range: {} .. {} s", a / hz, b / hz));
    }
    let names: Vec<String> = doc
        .lines
        .iter()
        .map(|l| l.name.clone())
        .chain(doc.analog.iter().map(|l| l.name.clone()))
        .collect();
    if let Some(x) = r.lines.iter().find(|x| !names.contains(x)) {
        return Err(format!("no channel {x} (there are {})", names.join(", ")));
    }
    let mut s = Session::new();
    s.lang = r.lang;
    s.open(doc);
    while s.step_jobs(1 << 14) {}
    if !r.lines.is_empty() {
        s.layout.omit_hidden = true;
        for x in &names {
            s.apply(Command::HideChannel {
                key: x.clone(),
                hidden: !r.lines.contains(x),
            })?;
        }
        // (in the order asked: a channel's row to its place; the buses drawn after them)
        let at = |k: &crate::layout::RowKey| match k {
            crate::layout::RowKey::Channel(c) => r.lines.iter().position(|x| x == c).unwrap_or(usize::MAX),
            _ => usize::MAX,
        };
        s.layout.order.sort_by_key(at);
    }
    if r.plain
        && let Some(d) = &mut s.doc
    {
        d.analysis = None;
    }
    of(&mut s, None, Some((a, b)), &r.look)
}

/// What view `view` (the focused one when None) shows, or `range` (ticks) of it, as an SVG. Drawn in a view of its
/// own: the user's stay as they are.
pub fn of(s: &mut Session, view: Option<ViewId>, range: Option<(f64, f64)>, look: &Look) -> Result<String, String> {
    if s.doc.is_none() {
        return Err("no recording open".into());
    }
    let side = |x: f32| if x.is_finite() { x.clamp(SIDE.0, SIDE.1) } else { SIDE.0 };
    let w = side(look.width);
    let vp = s
        .view_by(view.unwrap_or(s.focus))
        .ok_or_else(|| "no such view".to_string())?
        .vp;
    let (t0, t1) = range.unwrap_or((vp.t0, vp.t1()));
    // the lanes at their own height (or fitted to the one asked), as they were after it
    let kept = (s.layout.lane_scale, s.layout.fit_scale, s.layout.hidden_rows.clone());
    s.layout.lane_scale = None;
    s.layout.fit_scale = 1.0;
    let out = draw(s, (t0, t1), w, look.height.map(|h| h.clamp(80.0, SIDE.1)));
    s.views.retain(|v| v.id != OWN);
    (s.layout.lane_scale, s.layout.fit_scale, s.layout.hidden_rows) = kept;
    let (p, a) = out?;
    let title = s.doc.as_ref().map(|d| d.title.clone()).unwrap_or_default();
    let axis = s.axis();
    let title = format!("{title}: {} .. {}", axis.label(t0), axis.label(t1));
    Ok(svg(&p, &a, &title, look.theme))
}

/// The width of the labels' column for `lanes` in a picture `w` wide.
fn labels_w(lanes: &[crate::layout::Lane], w: f32) -> f32 {
    lanes
        .iter()
        .map(|l| {
            let tag = if l.tag.is_empty() {
                0.0
            } else {
                4.0 + paint::text_w(&l.tag, 11.0)
            };
            22.0 + paint::text_w(&l.label, 12.5) + tag
        })
        .fold(48.0, f32::max)
        .min(w * 0.35)
}

/// The buses' rows of bits with no room for one in ticks t0..t1 left out: nobody zooms in on a picture, where the row
/// would be a name and nothing.
fn leave_out_empty_bits(s: &mut Session, (t0, t1): (f64, f64), w: f32) {
    let lanes = s.lanes();
    let plot_w = Areas::picture(w, 0.0, labels_w(&lanes, w), false).plot_w();
    let vp = crate::Viewport::showing(t0, t1, plot_w);
    let Some(a) = s.doc.as_ref().and_then(|d| d.analysis.as_ref()) else {
        return;
    };
    let empty: Vec<_> = (lanes.iter())
        .filter_map(|l| match l.kind {
            crate::layout::LaneKind::Bits { claim } => a.claims.get(claim),
            _ => None,
        })
        .filter(|c| matches!(crate::rows::bits_content(c, &vp, CHAR_PX), LaneContent::Ann(b) if b.is_empty()))
        .map(|c| (c.protocol.clone(), crate::rows::lines_of(c)))
        .collect();
    for (protocol, lines) in empty {
        s.layout.hide_row(&protocol, lines, "bits", true);
    }
}

fn draw(s: &mut Session, (t0, t1): (f64, f64), w: f32, height: Option<f32>) -> Result<(Paint, Areas), String> {
    leave_out_empty_bits(s, (t0, t1), w);
    let lanes = s.lanes();
    if lanes.is_empty() {
        return Err("no lane to draw".into());
    }
    let label_w = labels_w(&lanes, w);
    let has_run = !s.run_sections().is_empty();
    let top = Areas::picture(w, 0.0, label_w, has_run).lanes_top;
    if let Some(h) = height {
        s.fit_lanes(h - top);
    }
    let h = height.unwrap_or_else(|| (top + s.lanes().iter().map(|l| l.height).sum::<f32>() + 4.0).min(SIDE.1));
    let a = Areas::picture(w, h, label_w, has_run);
    s.views.push(crate::session::WaveView {
        id: OWN,
        vp: crate::Viewport::showing(t0, t1, a.plot_w()),
        back: vec![],
        linked: false,
        follow: false,
        scroll_y: 0.0,
    });
    let mut scene = s.scene(OWN, CHAR_PX).ok_or("not drawn")?;
    // (what is chosen on the screen is no part of the picture)
    scene.chosen = None;
    Ok((paint::wave(s, &scene, &a, &PointerView::default()), a))
}

/// A number as short as it can be: two decimals at the most.
fn num(out: &mut String, x: f32) {
    let v = (x * 100.0).round() / 100.0;
    let _ = write!(out, "{}", if v == 0.0 { 0.0 } else { v });
}

fn esc(t: &str) -> String {
    let mut o = String::with_capacity(t.len());
    for c in t.chars() {
        match c {
            '&' => o.push_str("&amp;"),
            '<' => o.push_str("&lt;"),
            '>' => o.push_str("&gt;"),
            '"' => o.push_str("&quot;"),
            // (a control character is no XML)
            c if (c as u32) < 0x20 => o.push(' '),
            '\u{7f}' | '\u{fffe}' | '\u{ffff}' => o.push(' '),
            c => o.push(c),
        }
    }
    o
}

/// A colour code as an attribute: a class of the theme's (`f` a fill, `s` a stroke), or the colour itself.
fn colour(out: &mut String, code: f32, stroke: bool, mono: bool) {
    // (a channel's or a marker's own colour: black where there are none)
    let code = if mono && code >= 0.0 { 0.0 } else { code };
    if code < 0.0 {
        let k = ((-code) as usize).saturating_sub(1).min(pal::N - 1);
        let _ = write!(out, " class=\"{}{k}\"", if stroke { 's' } else { 'f' });
    } else {
        let _ = write!(
            out,
            " {}=\"#{:06x}\"",
            if stroke { "stroke" } else { "fill" },
            code as u32
        );
    }
}

/// Segments written as one line where each begins at the end of the one before, a straight run of them as one step (an
/// analog line has a segment a sample).
#[derive(Default)]
struct Trace {
    /// the step not written yet: from, to
    step: Option<([f32; 2], [f32; 2])>,
}

impl Trace {
    fn to(&mut self, o: &mut String, a: [f32; 2], b: [f32; 2]) {
        if let Some((p, q)) = self.step
            && q == a
        {
            let (u, v) = ([q[0] - p[0], q[1] - p[1]], [b[0] - q[0], b[1] - q[1]]);
            let off = (u[0] * v[1] - u[1] * v[0]).abs();
            // (turned so little that the step so far, drawn that way, would end less than 0.04 px aside: judged by the
            // step's whole length, so a slow curve keeps its shape)
            if off <= 0.04 * v[0].hypot(v[1]) && u[0] * v[0] + u[1] * v[1] >= 0.0 {
                self.step = Some((p, b));
                return;
            }
            self.write(o);
        } else {
            self.end(o);
            o.push('M');
            num(o, a[0]);
            o.push(' ');
            num(o, a[1]);
        }
        self.step = Some((a, b));
    }

    fn write(&self, o: &mut String) {
        if let Some((_, q)) = self.step {
            o.push('L');
            num(o, q[0]);
            o.push(' ');
            num(o, q[1]);
        }
    }

    fn end(&mut self, o: &mut String) {
        self.write(o);
        self.step = None;
    }
}

/// The display list as an SVG document.
pub fn svg(p: &Paint, a: &Areas, title: &str, theme: Theme) -> String {
    let (w, h) = (a.w, a.h);
    let mono = theme == Theme::Mono;
    let mut o = String::with_capacity(p.inst.len() * 8 + 4096);
    o.push_str("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"");
    num(&mut o, w);
    o.push_str("\" height=\"");
    num(&mut o, h);
    o.push_str("\" viewBox=\"0 0 ");
    num(&mut o, w);
    o.push(' ');
    num(&mut o, h);
    let _ = write!(o, "\" role=\"img\">\n<title>{}</title>\n<style>", esc(title));
    let rules = |o: &mut String, pal: &Palette| {
        for (k, c) in pal.iter().enumerate() {
            let _ = write!(o, ".f{k}{{fill:{c}}}.s{k}{{stroke:{c}}}");
        }
    };
    let _ = write!(o, "text{{font-family:{SANS};white-space:pre}}.m{{font-family:{FIXED}}}");
    rules(
        &mut o,
        match theme {
            Theme::Dark => &DARK,
            Theme::Mono => &MONO,
            Theme::Light | Theme::Auto => &LIGHT,
        },
    );
    if theme == Theme::Auto {
        o.push_str("@media (prefers-color-scheme:dark){");
        rules(&mut o, &DARK);
        o.push('}');
    }
    o.push_str("</style>\n<rect class=\"f0\" width=\"100%\" height=\"100%\"/>\n");

    // the shapes in their order, the neighbours of one look as one path
    let mut last: Option<[f32; 4]> = None;
    let mut trace = Trace::default();
    for &[x0, y0, x1, y1, c, al, kind, wd] in p.inst.as_chunks::<8>().0 {
        let line = kind >= 0.5;
        let look = [c, al, kind, wd];
        if last != Some(look) {
            trace.end(&mut o);
            if last.is_some() {
                o.push_str("\"/>\n");
            }
            o.push_str("<path");
            colour(&mut o, c, line, mono);
            if al < 1.0 {
                o.push_str(if line { " stroke-opacity=\"" } else { " fill-opacity=\"" });
                num(&mut o, al);
                o.push('"');
            }
            if line {
                o.push_str(" fill=\"none\" stroke-linejoin=\"round\" stroke-width=\"");
                num(&mut o, wd);
                o.push('"');
            }
            o.push_str(" d=\"");
            last = Some(look);
        }
        if line {
            trace.to(&mut o, [x0, y0], [x1, y1]);
            continue;
        }
        o.push('M');
        num(&mut o, x0);
        o.push(' ');
        num(&mut o, y0);
        o.push('H');
        num(&mut o, x1);
        o.push('V');
        num(&mut o, y1);
        o.push('H');
        num(&mut o, x0);
        o.push('Z');
    }
    trace.end(&mut o);
    if last.is_some() {
        o.push_str("\"/>\n");
    }
    texts(&mut o, &p.texts, a, mono);
    o.push_str("</svg>\n");
    o
}

/// The texts over the shapes, each inside its clip (a nested `svg`: no ids, so two pictures of a page do not meet).
fn texts(o: &mut String, all: &[Text], a: &Areas, mono: bool) {
    let clips = [
        [0.0, 0.0, a.w, a.h],
        [a.plot_l, a.lanes_top, a.w, a.h],
        [0.0, a.lanes_top, a.plot_l - 2.0, a.h],
        [0.0, 0.0, a.w, a.h],
        [a.plot_l, a.ruler_t, a.w, a.h],
        [0.0, a.lanes_top, a.label_r, a.h],
        [0.0, a.lanes_top, a.row_r, a.h],
    ];
    let mut clip: Option<u8> = None;
    let mut k = 0;
    while k < all.len() {
        let Text(x, y, t, color, align, size, cl, maxw, ground) = &all[k];
        k += 1;
        let many: Vec<&str> = t.split('\n').collect();
        let tw = many.iter().map(|l| paint::text_w(l, *size)).fold(0.0, f32::max);
        // (the core fits a box's text by its characters: the estimate here refuses only what is clearly too wide)
        if *maxw > 0.0 && tw > maxw * 1.15 {
            continue;
        }
        // (a time of the ruler cut at the right edge says another one)
        if *cl == 4 && *y < a.ruler_b && align % 3 == 0 && x + tw > a.w + 1.0 {
            continue;
        }
        if clip != Some(*cl) {
            if clip.is_some() {
                o.push_str("</svg>\n");
            }
            let c = clips.get(*cl as usize).unwrap_or(&clips[0]);
            let (cw, ch) = ((c[2] - c[0]).max(0.0), (c[3] - c[1]).max(0.0));
            o.push_str("<svg");
            for (n, v) in [("x", c[0]), ("y", c[1]), ("width", cw), ("height", ch)] {
                let _ = write!(o, " {n}=\"");
                num(o, v);
                o.push('"');
            }
            o.push_str(" viewBox=\"");
            for (n, v) in [c[0], c[1], cw, ch].into_iter().enumerate() {
                if n > 0 {
                    o.push(' ');
                }
                num(o, v);
            }
            o.push_str("\">\n");
            clip = Some(*cl);
        }
        let (hz, vt) = (align % 3, align % 9 / 3);
        let em = size.abs();
        let lh = em * 1.3;
        let th = lh * many.len() as f32;
        let y0 = match vt {
            0 => *y,
            1 => y - th / 2.0,
            _ => y - th,
        };
        if let Some(g) = ground {
            let x0 = match hz {
                0 => *x,
                1 => x - tw / 2.0,
                _ => x - tw,
            };
            o.push_str("<rect");
            colour(o, *g, false, mono);
            for (n, v) in [("x", x0 - 2.0), ("y", y0), ("width", tw + 4.0), ("height", th)] {
                let _ = write!(o, " {n}=\"");
                num(o, v);
                o.push('"');
            }
            o.push_str("/>\n");
        }
        for (i, l) in many.iter().enumerate() {
            o.push_str("<text x=\"");
            num(o, *x);
            o.push_str("\" y=\"");
            // (the baseline of a text whose middle is there: not every reader knows `dominant-baseline`)
            num(o, y0 + lh * i as f32 + lh / 2.0 + em * 0.35);
            o.push_str("\" font-size=\"");
            num(o, em);
            o.push('"');
            if hz > 0 {
                let _ = write!(o, " text-anchor=\"{}\"", if hz == 1 { "middle" } else { "end" });
            }
            // (one class attribute: the font's and the colour's)
            let mut c = String::new();
            // (in print a marker's name is on black or a dark grey: its own black would not be seen)
            let on_dark = mono && ground.is_some() && *color >= 0.0;
            colour(
                &mut c,
                if on_dark { paint::theme(pal::BG) } else { *color },
                false,
                mono,
            );
            if *size < 0.0 {
                if c.contains("class=\"") {
                    c = c.replace("class=\"", "class=\"m ");
                } else {
                    c.push_str(" class=\"m\"");
                }
            }
            let _ = write!(o, "{c}>{}", esc(l));
            // those that go on from its right end
            while i + 1 == many.len()
                && let Some(Text(dx, _, t, color, al, size, ..)) = all.get(k)
                && *al >= paint::AFTER
            {
                k += 1;
                o.push_str("<tspan dx=\"");
                num(o, *dx);
                o.push_str("\" font-size=\"");
                num(o, size.abs());
                o.push('"');
                colour(o, *color, false, mono);
                let _ = write!(o, ">{}</tspan>", esc(t));
            }
            o.push_str("</text>\n");
        }
    }
    if clip.is_some() {
        o.push_str("</svg>\n");
    }
}

impl Session {
    /// `Command::ExportPicture`: the focused view as wide as it is shown, to save.
    pub(crate) fn export_picture(&mut self, theme: Theme) -> Result<crate::session::Outcome, String> {
        let shown = self.view_by(self.focus).map_or(WIDTH, |v| v.vp.width + 110.0);
        let look = Look {
            width: shown.clamp(600.0, 2400.0),
            height: None,
            theme,
        };
        let text = of(self, None, None, &look)?;
        let title = self.doc.as_ref().map(|d| d.title.as_str()).unwrap_or_default();
        Ok(crate::session::Outcome::Text {
            name: format!("{}.svg", title.trim_end_matches(".wireskein")),
            mime: "image/svg+xml",
            text,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segments_that_go_on_are_one_line() {
        let (mut t, mut o) = (Trace::default(), String::new());
        for (a, b) in [
            // flat over three samples, up over two, then one of its own
            ([0.0, 5.0], [1.0, 5.0]),
            ([1.0, 5.0], [2.0, 5.0]),
            ([2.0, 5.0], [3.0, 5.0]),
            ([3.0, 5.0], [4.0, 3.0]),
            ([4.0, 3.0], [5.0, 1.0]),
            // (back over itself: a spike's top is kept)
            ([5.0, 1.0], [5.0, 4.0]),
            ([5.0, 4.0], [5.0, 2.0]),
            ([8.0, 2.0], [9.0, 2.0]),
        ] {
            t.to(&mut o, a, b);
        }
        t.end(&mut o);
        assert_eq!(o, "M0 5L3 5L5 1L5 4L5 2M8 2L9 2");
    }

    /// A slow curve of many samples keeps its shape: no sample further than 0.1 px from the line written.
    #[test]
    fn a_curve_keeps_its_shape() {
        let at = |i: usize| [i as f32 * 0.07, 100.0 * (1.0 - (-(i as f32) / 300.0).exp())];
        let (mut t, mut o) = (Trace::default(), String::new());
        for i in 0..2000 {
            t.to(&mut o, at(i), at(i + 1));
        }
        t.end(&mut o);
        let pts: Vec<[f32; 2]> = o[1..]
            .split('L')
            .map(|p| {
                let (x, y) = p.split_once(' ').unwrap();
                [x.parse().unwrap(), y.parse().unwrap()]
            })
            .collect();
        assert!(pts.len() < 700, "{}", pts.len());
        for i in 0..=2000 {
            let [x, y] = at(i);
            let k = pts.partition_point(|p| p[0] < x).clamp(1, pts.len() - 1);
            let (a, b) = (pts[k - 1], pts[k]);
            let on = a[1] + (b[1] - a[1]) * (x - a[0]) / (b[0] - a[0]);
            assert!((on - y).abs() < 0.1, "{x}: {on} for {y}");
        }
    }

    #[test]
    fn a_text_is_safe_in_xml() {
        assert_eq!(esc("a<b>&\"\u{1}c"), "a&lt;b&gt;&amp;&quot; c");
    }
}
