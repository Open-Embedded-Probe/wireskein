//! Callouts: boxes of text over the waves with an arrow to a time on a line (or on the time axis), kept in the
//! recording's `view/callouts.json` (wireskein-format §5.10) through wireskein-io, with the markers.
//!
//! The arrow's tip is a tick and a channel's name; the box sits a number of pixels from the tip (`dx`, `dy`), so that
//! it reads the same at any zoom, as large as its text, or as wide as made (`w`: its text wrapped to that width,
//! `wrap`) and as tall as made or as its wrapped text (`h`). More arrows may leave the same box for other lines or
//! times (`more`: each a tip of its own, a time or a range on a line, in a colour of its own or the callout's).
//! Those of the file's other parts are carried as they were read and written back with them; keys this crate does
//! not know stay as they are.

use crate::Tick;
use crate::layout::Rgba;
use serde::{Deserialize, Serialize};
use wireskein_io::j::J;

/// A callout's id in the session (not kept in the file).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct CalloutId(pub u32);

/// Where a new callout's box goes from its tip: up and to the right.
pub const DX: f32 = 24.0;
pub const DY: f32 = -30.0;

/// The least a box is made (pixels; `Callout::w`, `h`).
pub const MIN_W: f32 = 24.0;
pub const MIN_H: f32 = 16.0;
/// The most arrows a callout has besides its first (`Callout::more`).
pub const MORE_MAX: usize = 32;

/// Another arrow of a callout: its tip a tick (or a range's middle) on a line, or on the time axis; its colour
/// (None: the callout's).
#[derive(Clone, Debug, PartialEq)]
pub struct Tip {
    pub t: Tick,
    pub end: Option<Tick>,
    pub line: Option<String>,
    pub color: Option<Rgba>,
}

impl Tip {
    /// The tick it points at: `t`, or the middle of its range.
    pub fn tip_t(&self) -> f64 {
        match self.end {
            Some(e) => (self.t as f64 + e as f64) / 2.0,
            None => self.t as f64,
        }
    }
    fn from_j(c: &J) -> Option<Self> {
        let t = num(c.get("t"))?.round() as Tick;
        let end = num(c.get("end")).map(|e| e.round() as Tick).filter(|e| *e != t);
        let (t, end) = match end {
            Some(e) if e < t => (e, Some(t)),
            e => (t, e),
        };
        Some(Tip {
            t,
            end,
            line: c.get("line").s().map(String::from),
            color: c.get("color").s().and_then(Rgba::from_hex),
        })
    }
    fn to_j(&self) -> J {
        let mut d: Vec<(String, J)> = vec![("t".into(), J::Int(self.t))];
        if let Some(e) = self.end {
            d.push(("end".into(), J::Int(e)));
        }
        if let Some(l) = &self.line {
            d.push(("line".into(), J::from(l.as_str())));
        }
        if let Some(c) = self.color {
            d.push(("color".into(), J::from(c.hex().as_str())));
        }
        J::Dict(d)
    }
}

fn num(v: &J) -> Option<f64> {
    match v {
        J::Int(i) => Some(*i as f64),
        J::Float(f) => Some(*f),
        _ => None,
    }
}

/// A callout of the part in view.
#[derive(Clone, Debug, PartialEq)]
pub struct Callout {
    pub id: CalloutId,
    /// the arrow's tip: a tick of the part (with `end`: the range's start, the tip at its middle)
    pub t: Tick,
    /// a range's end (after `t`): the arrow points at the middle of [t, end], the range drawn as a band
    pub end: Option<Tick>,
    /// the line the tip points at (a channel's name), None: the time axis (the lanes' top)
    pub line: Option<String>,
    pub text: String,
    /// the box's middle from the tip, in pixels (x right, y down)
    pub dx: f32,
    pub dy: f32,
    pub color: Option<Rgba>,
    /// the box's size in pixels as made (None: its text's): as wide as this, its text wrapped to it; as tall as this
    /// or as its wrapped text
    pub size: Option<(f32, f32)>,
    /// the arrows besides the first, to other lines or times
    pub more: Vec<Tip>,
    /// the keys this crate does not know, as read
    pub extra: Vec<(String, J)>,
}

impl Callout {
    /// The tick the arrow points at: `t`, or the middle of its range.
    pub fn tip_t(&self) -> f64 {
        match self.end {
            Some(e) => (self.t as f64 + e as f64) / 2.0,
            None => self.t as f64,
        }
    }

    /// From an entry of callouts.json (None when it has no number t).
    pub fn from_j(id: CalloutId, c: &J) -> Option<Self> {
        let t = num(c.get("t"))?.round() as Tick;
        let end = num(c.get("end")).map(|e| e.round() as Tick).filter(|e| *e != t);
        let (t, end) = match end {
            Some(e) if e < t => (e, Some(t)),
            e => (t, e),
        };
        let extra = c
            .items()
            .iter()
            .filter(|(k, _)| {
                !matches!(
                    k.as_str(),
                    "t" | "end" | "line" | "text" | "dx" | "dy" | "color" | "part" | "w" | "h" | "more"
                )
            })
            .cloned()
            .collect();
        Some(Callout {
            id,
            t,
            end,
            line: c.get("line").s().map(String::from),
            text: c.get("text").s().unwrap_or("").into(),
            dx: num(c.get("dx")).map(|v| v as f32).unwrap_or(DX),
            dy: num(c.get("dy")).map(|v| v as f32).unwrap_or(DY),
            color: c.get("color").s().and_then(Rgba::from_hex),
            size: num(c.get("w"))
                .zip(num(c.get("h")))
                .filter(|(w, h)| w.is_finite() && h.is_finite())
                .map(|(w, h)| ((w as f32).max(MIN_W), (h as f32).max(MIN_H))),
            more: c
                .get("more")
                .list()
                .iter()
                .filter_map(Tip::from_j)
                .take(MORE_MAX)
                .collect(),
            extra,
        })
    }

    /// As an entry of callouts.json, of part `part` (when the file has several).
    pub fn to_j(&self, part: Option<usize>) -> J {
        let mut d: Vec<(String, J)> = vec![("t".into(), J::Int(self.t))];
        if let Some(e) = self.end {
            d.push(("end".into(), J::Int(e)));
        }
        if let Some(l) = &self.line {
            d.push(("line".into(), J::from(l.as_str())));
        }
        d.push(("text".into(), J::from(self.text.as_str())));
        d.push(("dx".into(), J::Int(self.dx.round() as i64)));
        d.push(("dy".into(), J::Int(self.dy.round() as i64)));
        if let Some(c) = self.color {
            d.push(("color".into(), J::from(c.hex().as_str())));
        }
        if let Some((w, h)) = self.size {
            d.push(("w".into(), J::Int(w.round() as i64)));
            d.push(("h".into(), J::Int(h.round() as i64)));
        }
        if !self.more.is_empty() {
            d.push(("more".into(), J::List(self.more.iter().map(Tip::to_j).collect())));
        }
        if let Some(p) = part {
            d.push(("part".into(), J::Int(p as i64)));
        }
        d.extend(self.extra.iter().cloned());
        J::Dict(d)
    }
}

/// The callouts of the part in view, and those of the other parts as read.
#[derive(Clone, Debug, Default)]
pub struct CalloutSet {
    items: Vec<Callout>,
    next: u32,
    /// the file's callouts of other parts, written back as they are
    pub others: Vec<J>,
    /// whether the file had the entry or a callout was made here (written back then, even empty)
    pub kept: bool,
}

impl CalloutSet {
    /// The callouts of a file (its callouts.json's entries) for part `part`.
    pub fn from_file(entries: &[J], part: usize) -> Self {
        let mut s = CalloutSet {
            kept: true,
            ..Default::default()
        };
        for c in entries {
            if c.get("part").i().unwrap_or(0) as usize == part {
                let id = s.fresh();
                if let Some(c) = Callout::from_j(id, c) {
                    s.items.push(c);
                }
            } else {
                s.others.push(c.clone());
            }
        }
        s
    }
    fn fresh(&mut self) -> CalloutId {
        self.next += 1;
        CalloutId(self.next)
    }
    /// The callouts in the order they were made.
    pub fn iter(&self) -> impl Iterator<Item = &Callout> {
        self.items.iter()
    }
    pub fn len(&self) -> usize {
        self.items.len()
    }
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
    pub fn get(&self, id: CalloutId) -> Option<&Callout> {
        self.items.iter().find(|c| c.id == id)
    }
    /// A new callout at tick t on `line`; its id.
    pub fn add(&mut self, t: Tick, line: Option<String>, text: &str) -> CalloutId {
        let id = self.fresh();
        self.kept = true;
        self.items.push(Callout {
            id,
            t,
            end: None,
            line,
            text: text.into(),
            dx: DX,
            dy: DY,
            color: None,
            size: None,
            more: vec![],
            extra: vec![],
        });
        id
    }
    /// A callout changed in place.
    pub fn edit(&mut self, id: CalloutId, f: impl FnOnce(&mut Callout)) -> bool {
        let Some(c) = self.items.iter_mut().find(|c| c.id == id) else {
            return false;
        };
        f(c);
        true
    }
    pub fn remove(&mut self, id: CalloutId) -> bool {
        let n = self.items.len();
        self.items.retain(|c| c.id != id);
        n != self.items.len()
    }
    /// Whether callouts.json is to be written: there are some, or the file had it (written back emptied).
    pub fn to_write(&self) -> bool {
        self.kept || !self.items.is_empty() || !self.others.is_empty()
    }
    /// Every callout as callouts.json's entries: those of this part (`part` given when the file has several parts),
    /// then the others as read.
    pub fn to_file(&self, part: Option<usize>) -> Vec<J> {
        let mut out: Vec<J> = self.items.iter().map(|c| c.to_j(part)).collect();
        out.extend(self.others.iter().cloned());
        out
    }
}

/// The columns a character takes in a monospace text: 2 for East Asian wide ones (CJK, kana, Hangul, full-width
/// forms), else 1.
pub fn columns(c: char) -> usize {
    match c as u32 {
        0x1100..=0x115F
        | 0x2E80..=0xA4CF
        | 0xAC00..=0xD7A3
        | 0xF900..=0xFAFF
        | 0xFE30..=0xFE4F
        | 0xFF00..=0xFF60
        | 0xFFE0..=0xFFE6
        | 0x20000..=0x3FFFD => 2,
        _ => 1,
    }
}

/// The height of a line of a callout's text (pixels; its text drawn at 11 px).
pub const LINE_PX: f32 = 14.0;

/// The characters a line may not start with (the Japanese rules for breaking lines, 行頭禁則): the closing brackets
/// and quotes, the commas and stops (Japanese and ASCII), the small kana, the long vowel and the iteration marks.
const NO_LINE_START: &str = concat!(
    "、。，．・：；？！‼⁇⁈⁉…‥〜～",
    "」』）］｝〕〉》】〙〗〟’”｠»",
    "ぁぃぅぇぉっゃゅょゎゕゖァィゥェォッャュョヮヵヶㇰㇱㇲㇳㇴㇵㇶㇷㇸㇹㇺㇻㇼㇽㇾㇿｧｨｩｪｫｬｭｮｯ",
    "ーｰ々〻ゝゞヽヾ゛゜｡､｣",
    ",.:;!?)]}%％℃°",
);
/// The characters a line may not end with (行末禁則): the opening brackets and quotes.
const NO_LINE_END: &str = "「『（［｛〔〈《【〘〖〝‘“｟«｢([{";

/// Whether a line may not start with `c` (`NO_LINE_START`).
pub fn no_line_start(c: char) -> bool {
    NO_LINE_START.contains(c)
}

/// Whether a line may not end with `c` (`NO_LINE_END`).
pub fn no_line_end(c: char) -> bool {
    NO_LINE_END.contains(c)
}

/// The lines of `text` (each of its lines) wrapped to `cols` columns (`columns`): broken at the last place that
/// lets a line fit, a space (the spaces at the break left out) or before or after a wide character, but not before
/// a character a line may not start with nor after one it may not end with (`no_line_start`, `no_line_end`, the
/// Japanese rules: the character before goes down with it); with no such place, in the middle of a word (by the
/// same rules when it can); an empty line kept.
pub fn wrap(text: &str, cols: usize) -> Vec<String> {
    let cols = cols.max(1);
    let mut out = vec![];
    let paras: Vec<&str> = if text.is_empty() {
        vec![""]
    } else {
        text.lines().collect()
    };
    for para in paras {
        let cs: Vec<char> = para.chars().collect();
        // the places to break: before `cs[p]` (after `cs[p - 1]`)
        let by_rules = |p: usize| !no_line_start(cs[p]) && !no_line_end(cs[p - 1]);
        let at_space = |p: usize| cs[p - 1].is_whitespace() || cs[p].is_whitespace();
        let at_wide = |p: usize| (columns(cs[p - 1]) == 2 || columns(cs[p]) == 2) && by_rules(p);
        let mut start = 0;
        let mut w = 0usize;
        let mut j = 0;
        while j < cs.len() {
            let cw = columns(cs[j]);
            // a character wider than the line alone on its line
            if w + cw <= cols || j == start {
                w += cw;
                j += 1;
                continue;
            }
            // `cs[j]` does not fit: the line broken at the last place it may be
            let p = (start + 1..=j)
                .rev()
                .find(|&p| at_space(p) || at_wide(p))
                .or_else(|| (start + 1..=j).rev().find(|&p| by_rules(p)))
                .unwrap_or(j);
            out.push(cs[start..p].iter().collect::<String>().trim_end().to_string());
            start = p;
            while start < cs.len() && cs[start].is_whitespace() {
                start += 1;
            }
            (j, w) = (start, 0);
        }
        out.push(cs[start..].iter().collect::<String>().trim_end().to_string());
    }
    out
}

/// A callout's text as drawn in its box: its lines as they are (`size` None), else wrapped to the box's width at
/// `char_px` a column (`wrap`: its text 5 px in from each side).
pub fn text_lines(text: &str, char_px: f32, size: Option<(f32, f32)>) -> Vec<String> {
    match size {
        Some((w, _)) => wrap(text, (((w - 10.0) / char_px.max(1.0)).floor() as usize).max(1)),
        None if text.is_empty() => vec![String::new()],
        None => text.lines().map(String::from).collect(),
    }
}

/// A callout's box: its middle at the tip moved by (dx, dy), as wide as its longest line of text at `char_px` a
/// column (`columns`) and as tall as its lines; made (`size`), as wide as made, its text wrapped to it
/// (`text_lines`), and as tall as made or as the wrapped text; [x0, y0, x1, y1] in the same pixels as the tip. Its
/// text goes 5 px in from the left and 3 px down, a line every `LINE_PX`.
pub fn box_of(tip: (f32, f32), dx: f32, dy: f32, text: &str, char_px: f32, size: Option<(f32, f32)>) -> [f32; 4] {
    let lines = text_lines(text, char_px, size);
    let cols = |l: &String| l.chars().map(columns).sum::<usize>();
    let w = lines.iter().map(cols).max().unwrap_or(1).max(1) as f32 * char_px + 10.0;
    let h = lines.len().max(1) as f32 * LINE_PX + 6.0;
    let (w, h) = match size {
        Some((sw, sh)) => (sw, h.max(sh)),
        None => (w, h),
    };
    let (cx, cy) = (tip.0 + dx, tip.1 + dy);
    [cx - w / 2.0, cy - h / 2.0, cx + w / 2.0, cy + h / 2.0]
}

/// Where the arrow leaves the box `b` towards the tip: the point of the box's edge on the line from its middle to
/// the tip (the middle when the tip is inside).
pub fn arrow_from(b: [f32; 4], tip: (f32, f32)) -> (f32, f32) {
    let (cx, cy) = ((b[0] + b[2]) / 2.0, (b[1] + b[3]) / 2.0);
    let (vx, vy) = (tip.0 - cx, tip.1 - cy);
    let (hw, hh) = ((b[2] - b[0]) / 2.0, (b[3] - b[1]) / 2.0);
    let s = [
        if vx != 0.0 { hw / vx.abs() } else { f32::INFINITY },
        if vy != 0.0 { hh / vy.abs() } else { f32::INFINITY },
    ]
    .into_iter()
    .fold(f32::INFINITY, f32::min);
    if s >= 1.0 || !s.is_finite() {
        return (cx, cy);
    }
    (cx + vx * s, cy + vy * s)
}

/// The two short strokes of an arrow's head at `tip`, coming from `from`: their far ends.
pub fn head(from: (f32, f32), tip: (f32, f32), len: f32) -> [(f32, f32); 2] {
    let (vx, vy) = (tip.0 - from.0, tip.1 - from.1);
    let n = (vx * vx + vy * vy).sqrt().max(1e-3);
    let (ux, uy) = (vx / n, vy / n);
    let (c, s) = (0.866_f32, 0.5_f32);
    [
        (tip.0 - len * (ux * c - uy * s), tip.1 - len * (uy * c + ux * s)),
        (tip.0 - len * (ux * c + uy * s), tip.1 - len * (uy * c - ux * s)),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn callouts_round_trip_their_unknown_keys_and_other_parts() {
        let entries = vec![
            J::parse(
                r##"{"t": 10, "line": "SDA", "text": "a\nb", "dx": 5, "dy": -7, "x": 1, "part": 0, "w": 80, "h": 3,
                    "more": [{"t": 12, "line": "SCL", "color": "#00ff00"}, {"t": 30, "end": 20}, {"line": "x"}]}"##,
            )
            .unwrap(),
            J::parse(r#"{"t": 5, "text": "other", "part": 1}"#).unwrap(),
            J::parse(r##"{"t": 3, "end": 1, "text": "c", "color": "#ff0000"}"##).unwrap(),
        ];
        let mut s = CalloutSet::from_file(&entries, 0);
        assert_eq!((s.len(), s.others.len()), (2, 1));
        let a = s.iter().next().unwrap();
        assert_eq!(
            (a.t, a.line.as_deref(), a.text.as_str(), a.dx, a.dy),
            (10, Some("SDA"), "a\nb", 5.0, -7.0)
        );
        // its size (not below the least) and its other arrows (one without t left out, a range in order)
        assert_eq!(a.size, Some((80.0, MIN_H)));
        assert_eq!(a.more.len(), 2);
        assert_eq!((a.more[0].t, a.more[0].line.as_deref()), (12, Some("SCL")));
        // an arrow's own colour, else none (the callout's)
        assert_eq!((a.more[0].color, a.more[1].color), (Some(Rgba([0, 255, 0, 255])), None));
        assert_eq!((a.more[1].t, a.more[1].end, a.more[1].tip_t()), (20, Some(30), 25.0));
        let c = s.iter().nth(1).unwrap();
        assert_eq!((c.line.as_deref(), c.dx, c.dy), (None, DX, DY));
        assert_eq!(c.color, Some(Rgba([255, 0, 0, 255])));
        // a range written backwards read in order; its tip at the middle
        assert_eq!((c.t, c.end, c.tip_t()), (1, Some(3), 2.0));
        let id = s.add(7, None, "new");
        assert!(s.edit(id, |c| c.dx = 40.4));
        let out = s.to_file(Some(0));
        assert_eq!(out.len(), 4);
        assert_eq!(out[0].get("x"), &J::Int(1));
        assert_eq!((out[0].get("w"), out[0].get("h")), (&J::Int(80), &J::Int(16)));
        assert_eq!(out[0].get("more").list().len(), 2);
        assert_eq!(out[0].get("more").list()[1].get("end"), &J::Int(30));
        assert_eq!(out[0].get("more").list()[0].get("color").s(), Some("#00ff00"));
        assert_eq!(out[0].get("more").list()[1].get("color"), &J::Null);
        assert_eq!(out[2].get("more"), &J::Null);
        assert_eq!(out[2].get("dx"), &J::Int(40));
        assert_eq!((out[1].get("t"), out[1].get("end")), (&J::Int(1), &J::Int(3)));
        assert!(s.remove(id) && !s.remove(id));
    }

    #[test]
    fn box_and_arrow() {
        let b = box_of((100.0, 100.0), 0.0, -40.0, "ab\nabcd", 7.0, None);
        assert_eq!(b, [100.0 - 19.0, 60.0 - 17.0, 100.0 + 19.0, 60.0 + 17.0]);
        // straight down from the box's middle: the foot of the box
        assert_eq!(arrow_from(b, (100.0, 100.0)), (100.0, 77.0));
        assert_eq!(arrow_from(b, (100.0, 60.0)), (100.0, 60.0));
        let [l, r] = head((100.0, 77.0), (100.0, 100.0), 6.0);
        assert!(l.1 < 100.0 && r.1 < 100.0 && l.0 != r.0);
        // a wide character takes two columns
        let b = box_of((0.0, 0.0), 0.0, 0.0, "注記a", 7.0, None);
        assert_eq!(b[2] - b[0], 5.0 * 7.0 + 10.0);
        // made larger: as large as it is made, not shorter than its text
        let b = box_of((0.0, 0.0), 0.0, 0.0, "注記a", 7.0, Some((100.0, 10.0)));
        assert_eq!((b[2] - b[0], b[3] - b[1]), (100.0, LINE_PX + 6.0));
        // made narrower: its text wrapped (3 columns: 注 | 記a), the box as tall as the two lines
        let b = box_of((0.0, 0.0), 0.0, 0.0, "注記a", 7.0, Some((31.0, 10.0)));
        assert_eq!((b[2] - b[0], b[3] - b[1]), (31.0, 2.0 * LINE_PX + 6.0));
        assert_eq!(text_lines("注記a", 7.0, Some((31.0, 10.0))), ["注", "記a"]);
        assert_eq!(text_lines("a\nb", 7.0, None), ["a", "b"]);
    }

    #[test]
    fn text_wrapped_at_spaces_wide_characters_or_in_a_word() {
        assert_eq!(wrap("hello world foo", 11), ["hello world", "foo"]);
        assert_eq!(wrap("hello world foo", 5), ["hello", "world", "foo"]);
        assert_eq!(wrap("abcdefghij", 4), ["abcd", "efgh", "ij"]);
        assert_eq!(wrap("注記の折り返し", 6), ["注記の", "折り返", "し"]);
        assert_eq!(wrap("ab 注記", 4), ["ab", "注記"]);
        assert_eq!(wrap("ab注記cd", 4), ["ab注", "記cd"]);
        // the lines kept, an empty one too; spaces at a break left out, leading ones kept
        assert_eq!(wrap("a b\n\n  c", 3), ["a b", "", "  c"]);
        assert_eq!(wrap("aa   bb", 3), ["aa", "bb"]);
        assert_eq!(wrap("", 3), [""]);
        // one column: a wide character alone on its line
        assert_eq!(wrap("注a", 1), ["注", "a"]);
    }

    #[test]
    fn text_wrapped_by_the_japanese_rules() {
        // a stop not at a line's start: the character before it goes down with it
        assert_eq!(wrap("注記です。次", 8), ["注記で", "す。次"]);
        // an opening bracket not at a line's end, a closing one not at a line's start
        assert_eq!(wrap("これは（注）です", 8), ["これは", "（注）で", "す"]);
        assert_eq!(wrap("値（注）", 6), ["値", "（注）"]);
        // small kana and the long vowel kept after the character before them
        assert_eq!(wrap("あいちょっと", 6), ["あい", "ちょっ", "と"]);
        assert_eq!(wrap("あデータ", 4), ["あ", "デー", "タ"]);
        // an ASCII comma after a wide character; in a word, by the rules too
        assert_eq!(wrap("注記,abc", 4), ["注", "記,a", "bc"]);
        assert_eq!(wrap("ab,cd", 2), ["a", "b,", "cd"]);
        // nowhere the rules allow: broken where it does not fit
        assert_eq!(wrap("。。。", 2), ["。", "。", "。"]);
        // English as before
        assert_eq!(wrap("one (two) three", 9), ["one (two)", "three"]);
    }
}
