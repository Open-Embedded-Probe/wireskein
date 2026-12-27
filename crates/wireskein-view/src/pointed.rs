//! What the pointer is on, written where it is: on a digital line the pulse under it with its width across it, and its
//! period under the lane as wide as it is; on an analog line the value at the pointer, at a dot on the trace; on a
//! bus's row the item framed, what it says right under it. A box beside the pointer that says "607 us" leaves one to
//! look for what of the waveform that is.
//!
//! In a view's pixels: x from the plot's left end, y from its lanes' top (scrolled with them). The frontends draw the
//! same: `paint` and the desktop app.

use crate::analog::AnalogView;
use crate::layout::LaneKind;
use crate::measure::Pulse;
use crate::scene::{LaneContent, LaneScene, Scene};
use crate::session::Session;
use crate::text::tr;
use crate::time::fmt_freq;

/// What a pulse of so many seconds says on a line that is in no bus: the distance an ultrasonic sensor's echo measured.
fn means(s: &Session, l: &LaneScene, level: u8, seconds: f64) -> Option<String> {
    let LaneKind::Digital(i) = l.lane.kind else { return None };
    let name = &s.doc.as_ref()?.lines.get(i)?.name;
    let d = s.analysis()?.other_lines.iter().find(|d| d["line"] == name.as_str())?;
    (level == 1 && d["does"] == "ultrasonic" && d["part"] == "echo").then(|| {
        match wireskein_analysis::other_lines::echo_cm(seconds) {
            Some(cm) => format!("{cm:.1} cm"),
            None => tr("pulse.no_echo", s.lang).into(),
        }
    })
}

/// A few words on a box of their own (`text`: lines apart by "\n").
#[derive(Clone, Debug, PartialEq)]
pub struct Words {
    /// the box's middle, or its left end (`left`)
    pub x: f32,
    /// its top, or its middle (`middle`)
    pub y: f32,
    pub text: String,
    pub left: bool,
    pub middle: bool,
    /// the top of what it is under: it goes above that where the panel has no room below
    pub over: Option<f32>,
}

impl Words {
    /// Its y in a panel whose lanes begin at `dy` and end at `end`: under what it is about, or above it with no room
    /// there (the last lane is most often a bus's: put up to the panel's end, the box would lie on the item itself).
    pub fn y_in(&self, dy: f32, end: f32) -> f32 {
        let tall = self.text.lines().count() as f32 * LINE + GAP;
        match self.over {
            Some(top) if dy + self.y + tall > end && dy + top - tall > 0.0 => dy + top - tall,
            _ => dy + self.y,
        }
    }
}

/// What to draw over the lanes, in the accent's colour.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Pointed {
    /// stretches of a lane shaded: (x0, y0, x1, y1, how much of the colour)
    pub shades: Vec<(f32, f32, f32, f32, f32)>,
    /// the item's box, framed: (x0, y0, x1, y1)
    pub frame: Option<(f32, f32, f32, f32)>,
    pub lines: Vec<(f32, f32, f32, f32)>,
    /// the place on an analog line's trace
    pub dot: Option<(f32, f32)>,
    /// in the order to draw them
    pub words: Vec<Words>,
}

/// About how wide a line of text of 11.5 px is.
fn width_of(text: &str) -> f32 {
    text.chars().map(|c| if c.is_ascii() { 6.4 } else { 11.5 }).sum()
}

/// A line of text's height, and from a box to the next.
const LINE: f32 = 15.0;
const GAP: f32 = 8.0;
/// An arrow's head, along it and across to each side.
const HEAD: (f32, f32) = (5.0, 3.0);

impl Pointed {
    /// A measure from `a` to `b` at height `y`, as much of it as is in a plot `w` wide: a head at each end in sight.
    fn arrow(&mut self, a: f32, b: f32, y: f32, w: f32) {
        let (xa, xb) = (a.max(0.0), b.min(w));
        if xb <= xa {
            return;
        }
        self.lines.push((xa, y, xb, y));
        // (one too short for its heads: a stroke across at each end)
        let (l, h) = if xb - xa >= 3.0 * HEAD.0 { HEAD } else { (0.0, HEAD.1) };
        for (x, to, seen) in [(a, l, a >= 0.0), (b, -l, b <= w)] {
            if seen {
                self.lines.push((x, y, x + to, y - h));
                self.lines.push((x, y, x + to, y + h));
            }
        }
    }

    /// `more`: what else there is to say of the place, in the same box.
    fn pulse(&mut self, s: &Session, scene: &Scene, li: usize, p: &Pulse, more: &mut Vec<String>) -> f32 {
        let (l, vp) = (&scene.lanes[li], &scene.viewport);
        let (top, bot, w) = (l.y, l.y + l.lane.height, vp.width);
        let axis = s.axis();
        let x = |t: Option<i64>| t.map(|t| vp.x_of(t as f64));
        let (a, b, c) = (x(p.prev), x(p.next), x(p.next2));
        // (a stretch with no change before or after it has no width to say: nothing drawn)
        let (Some(a), Some(b), Some(wide)) = (a, b, p.width()) else {
            return bot + 2.0;
        };
        let (x0, x1) = (a.clamp(0.0, w), b.clamp(0.0, w));
        self.shades.push((x0, top + 1.0, x1.max(x0 + 1.0), bot - 1.0, 0.18));
        // the width, across the pulse at the lane's middle where there is room; at its top over the bits written there
        let digits = scene.bits.iter().any(|m| m.lane == li && !m.bits.is_empty());
        let hz = s.doc.as_ref().map(|d| d.tick_hz).unwrap_or(1.0);
        let means = means(s, l, p.level, wide as f64 / hz).map_or(String::new(), |m| format!(" = {m}"));
        let wide = axis.duration(wide as f64) + &means;
        let y = if digits { top + 3.0 } else { (top + bot) / 2.0 };
        self.arrow(a, b, y, w);
        let mut under = String::new();
        if !digits && l.lane.height >= LINE + 4.0 && x1 - x0 >= width_of(&wide) + 6.0 * HEAD.0 {
            self.words.push(Words {
                x: (x0 + x1) / 2.0,
                y,
                text: wide,
                left: false,
                middle: true,
                over: None,
            });
        } else {
            under = format!("{} {wide}", if p.level == 1 { "High" } else { "Low" });
        }
        // the period, under the lane
        let mut mid = (x0 + x1) / 2.0;
        let mut y = bot + 2.0;
        if let (Some(c), Some(per)) = (c, p.period()) {
            let xc = c.clamp(0.0, w);
            self.shades.push((x1, top + 1.0, xc, bot - 1.0, 0.07));
            y = bot + 5.0;
            self.arrow(a, c, y, w);
            y += HEAD.1 + 3.0;
            mid = (x0 + xc) / 2.0;
            if !under.is_empty() {
                under.push('\n');
            }
            under += &format!(
                "{} {} \u{b7} {} \u{b7} {} {:.1}%",
                tr("m.period", s.lang),
                axis.duration(per as f64),
                fmt_freq(hz / per as f64),
                tr("m.duty", s.lang),
                p.duty().unwrap_or(0.0) * 100.0
            );
        }
        if under.is_empty() {
            return y;
        }
        for m in more.drain(..) {
            under.push('\n');
            under += &m;
        }
        let lines = under.lines().count() as f32;
        // (inside the plot, near its ends too)
        let half = under.lines().map(width_of).fold(0.0, f32::max) / 2.0 + 4.0;
        self.words.push(Words {
            x: mid.min(w - half).max(half),
            y,
            text: under,
            left: false,
            middle: false,
            over: Some(top),
        });
        y + lines * LINE + GAP
    }

    /// The value of an analog lane at x, and its place on the trace.
    fn value(&mut self, l: &LaneScene, x: f32, plot_w: f32) -> bool {
        let LaneContent::Analog {
            view, min, max, unit, ..
        } = &l.content
        else {
            return false;
        };
        let y_of = |v: f32| crate::analog::lane_y(v, (*min, *max), l.y, l.lane.height);
        let (at, y, text) = match view {
            AnalogView::Points(pts) => {
                let near = pts
                    .iter()
                    .filter(|p| p.1.is_finite() && (0.0..=plot_w).contains(&p.0))
                    .min_by(|a, b| (a.0 - x).abs().total_cmp(&(b.0 - x).abs()));
                let Some(&(px, v)) = near else { return false };
                (px, y_of(v), said(v, unit))
            }
            // (many samples to a pixel: from the least of them to the most)
            AnalogView::Bands(bs) => {
                let Some(Some(b)) = bs.get(x.max(0.0) as usize).filter(|b| b.is_some_and(|b| b.has_value())) else {
                    return false;
                };
                let (lo, hi) = (said(b.min, unit), said(b.max, unit));
                let text = if lo == hi { lo } else { format!("{lo} \u{2026} {hi}") };
                self.lines.push((x, y_of(b.max), x, y_of(b.min)));
                (x, y_of((b.min + b.max) / 2.0), text)
            }
        };
        self.dot = Some((at, y));
        // right of it, left where the plot ends; above it, below at the lane's top
        let wide = width_of(&text);
        let x = if at + 10.0 + wide > plot_w {
            at - 10.0 - wide
        } else {
            at + 10.0
        };
        let y = if y - LINE - 6.0 < l.y { y + 6.0 } else { y - LINE - 4.0 };
        self.words.push(Words {
            x: x.max(0.0),
            y,
            text,
            left: true,
            middle: false,
            over: None,
        });
        true
    }
}

/// A value as a meter shows it: three decimals, a thousandth of the unit where it is under one.
pub fn said(v: f32, unit: &str) -> String {
    let a = v.abs();
    match unit {
        "" => format!("{v:.3}"),
        _ if a >= 1.0 || a < 5e-7 => format!("{:.3} {unit}", v + 0.0),
        _ if a >= 1e-3 => format!("{:.1} m{unit}", v * 1e3),
        _ => format!("{:.1} \u{b5}{unit}", v * 1e6),
    }
}

/// What is drawn for the pointer at (x, y) of a view's lanes; None: nothing is under it to say.
pub fn at(s: &Session, scene: &Scene, x: f32, y: f32) -> Option<Pointed> {
    let li = (scene.lanes.iter()).position(|l| y >= l.y && y < l.y + l.lane.height)?;
    let l = &scene.lanes[li];
    let bot = l.y + l.lane.height;
    let mut out = Pointed::default();
    // what the item under the pointer, a mark or a frame there say: under what is drawn of the line
    let mut more: Vec<String> = vec![];
    let (mut mx, mut my) = (x + 12.0, y + 14.0);
    if let Some(f) = crate::findings::at(&scene.findings, x, y) {
        more.push(f.said.clone());
    }
    more.extend(crate::reads::said_at(scene, li, x).map(String::from));
    if let Some(p) = s.hover_pulse() {
        my = out.pulse(s, scene, li, &p, &mut more);
    } else if out.value(l, x, scene.viewport.width) {
        my = bot + 2.0;
    } else if let LaneContent::Ann(boxes) = &l.content
        && let Some(b) = crate::scene::ann_box_at(boxes, x)
        && let Some(said) = b.row.and_then(|r| s.item_tip(&b.lane_of(&l.lane.kind), r))
    {
        let (x0, x1) = (b.x0.max(0.0), b.x1.max(b.x0 + 1.0).min(scene.viewport.width));
        out.frame = Some((x0 - 1.0, l.y + 1.0, x1 + 1.0, bot - 1.0));
        (mx, my) = (x0 + 3.0, bot + 5.0);
        more.push(said);
    }
    if !more.is_empty() {
        out.words.push(Words {
            x: mx,
            y: my,
            text: more.join("\n"),
            left: true,
            middle: false,
            over: Some(l.y),
        });
    }
    (out != Pointed::default()).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_as_a_meter_shows_it() {
        for (v, want) in [
            (3.3, "3.300 V"),
            (0.5123, "512.3 mV"),
            (-0.02, "-20.0 mV"),
            (0.0, "0.000 V"),
            (2e-5, "20.0 \u{b5}V"),
        ] {
            assert_eq!(said(v, "V"), want);
        }
        assert_eq!(said(12.0, ""), "12.000");
    }

    #[test]
    fn a_box_goes_above_what_it_is_about_with_no_room_below() {
        let w = Words {
            x: 0.0,
            y: 45.0,
            text: "a\nb".into(),
            left: true,
            middle: false,
            over: Some(20.0),
        };
        let tall = 2.0 * LINE + GAP;
        assert_eq!(w.y_in(100.0, 300.0), 145.0);
        assert_eq!(w.y_in(100.0, 160.0), 120.0 - tall);
        // (no room there either: where it was, and the frontend keeps it in the panel)
        assert_eq!(w.y_in(0.0, 60.0), 45.0);
    }

    #[test]
    fn an_arrow_has_heads_only_at_the_ends_in_sight() {
        let mut p = Pointed::default();
        p.arrow(10.0, 80.0, 5.0, 100.0);
        assert_eq!(p.lines.len(), 5);
        let mut p = Pointed::default();
        p.arrow(-10.0, 80.0, 5.0, 100.0);
        assert_eq!((p.lines.len(), p.lines[0]), (3, (0.0, 5.0, 80.0, 5.0)));
        let mut p = Pointed::default();
        p.arrow(-10.0, -5.0, 5.0, 100.0);
        assert!(p.lines.is_empty());
    }
}
