//! What analyze found worth a look (docs/analysis-format.md §4.2), as the screen has it: a frame around the very lane
//! and stretch it is on, with its words beside it (`shapes_in`), and a layer of its own among its bus's results
//! (`Analysis::word_findings`), so the list, the search and going to an item work on it as on any other.
//!
//! Not markers: nobody placed them, they are not kept in the recording, and another analysis makes them anew.

use crate::Tick;
use crate::analysis::{Analysis, Layer, Rows};
use crate::ann::{Item, Status, Track};
use crate::layout::{LaneKind, Layout};
use crate::plan::fill;
use crate::scene::{LaneContent, LaneScene};
use crate::search::ItemRef;
use crate::text::{Lang, tr};
use crate::{Document, Viewport};
use serde_json::{Value, json};

/// The name of the layer the findings of a bus are listed in, after its own layers.
pub const LAYER: &str = "findings";

/// A thing found.
#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    /// what it is ("clock_stretch"; docs/analysis-format.md §4.2)
    pub kind: String,
    /// `Note`, `Warn` or `Error`
    pub level: Status,
    /// the claim it is on, an index of the analysis's; None: it is of a line in no bus
    pub claim: Option<usize>,
    pub lines: Vec<String>,
    /// from where to where, in ticks (its end inside it)
    pub s: Tick,
    pub e: Tick,
    /// the document's object, for its figures
    pub more: Value,
}

/// The findings of a document's part (none where it gives none).
pub fn of_part(part: &Value) -> Vec<Finding> {
    part["findings"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|f| {
            let s = f["s"].as_i64()?;
            Some(Finding {
                kind: f["kind"].as_str()?.to_string(),
                level: match f["level"].as_str() {
                    Some("error") => Status::Error,
                    Some("warn") => Status::Warn,
                    _ => Status::Note,
                },
                claim: f["claim"].as_u64().map(|c| c as usize),
                lines: f["lines"]
                    .as_array()?
                    .iter()
                    .filter_map(|l| l.as_str().map(String::from))
                    .collect(),
                s,
                e: f["e"].as_i64().unwrap_or(s).max(s),
                more: f.clone(),
            })
        })
        .collect()
}

/// Seconds in three figures: "608 µs", "1.25 ms", "40 ns".
fn short_time(s: f64) -> String {
    let (v, u) = match s.abs() {
        a if a >= 1.0 => (s, "s"),
        a if a >= 1e-3 => (s * 1e3, "ms"),
        a if a >= 1e-6 => (s * 1e6, "µs"),
        _ => (s * 1e9, "ns"),
    };
    let digits = match v.abs() {
        a if a >= 100.0 => 0,
        a if a >= 10.0 => 1,
        _ => 2,
    };
    let t = format!("{v:.digits$}");
    let t = if t.contains('.') {
        t.trim_end_matches('0').trim_end_matches('.')
    } else {
        &t
    };
    format!("{t} {u}")
}

impl Finding {
    /// Its words' key: its kind, a character's by what was wrong of it, a memory's silence while it writes, uneven bits' by which way comes late, an LED
    /// pulse's by which bit.
    fn key(&self) -> &str {
        match self.kind.as_str() {
            "bad_character" if self.more["parity"] == Value::Bool(true) => "bad_parity",
            "address_busy" if self.more["writing"] == Value::Bool(true) => "still_writing",
            "uneven_bits" if self.more["late"] == "fall" => "late_fall",
            "uneven_bits" => "late_rise",
            "led_timing" if self.more["bit"] == 1 => "led_1_short",
            "led_timing" => "led_0_long",
            "not_measured" if self.more["what"] != "all" => "not_asked_for",
            "still_off" if self.more["why"] == "pump" => "pump_off",
            "no_line_end" if self.more["ends"] == "LF" => "only_lf",
            k => k,
        }
    }
    /// What it is, without its figures: "Clock stretch".
    pub fn title(&self, lang: Lang) -> String {
        let k = format!("finding.{}", self.key());
        match tr(&k, lang) {
            // (a kind of a later document)
            t if t == k => self.key().to_string(),
            t => t.to_string(),
        }
    }
    /// With its figures: "Clock stretch 608 µs", "No answer from 0x48".
    pub fn words(&self, tick_hz: f64, layout: &Layout, lang: Lang) -> String {
        let k = format!("finding.{}.n", self.key());
        let t = tr(&k, lang);
        // (a GPS that has not said yet how many satellites it sees)
        if t == k || (self.kind == "no_fix" && self.more["in_view"].is_null()) {
            return self.title(lang);
        }
        let m = &self.more;
        let hex = |k: &str| m[k].as_i64().map(|a| format!("0x{a:02x}")).unwrap_or_default();
        let int = |k: &str| m[k].as_i64().map(|a| a.to_string()).unwrap_or_default();
        let ns = |k: &str| short_time(m[k].as_f64().unwrap_or(0.0) * 1e-9);
        let s = |k: &str| short_time(m[k].as_f64().unwrap_or(0.0));
        let refusal = || {
            let k = format!("modbus.error.{}", int("error"));
            let t = tr(&k, lang);
            if t == k { int("error") } else { t.to_string() }
        };
        // ("SDA is read as SCL, SCL as SDA")
        let crossed = || {
            let each = |r: &Value| {
                let role = r["role"].as_str().unwrap_or("").to_uppercase();
                let line = layout.shown_name(r["line"].as_str().unwrap_or(""));
                fill(
                    tr("finding.names_crossed.one", lang),
                    &[("line", line.to_string()), ("role", role)],
                )
            };
            let all: Vec<String> = m["roles"].as_array().into_iter().flatten().map(each).collect();
            all.join(tr("finding.names_crossed.and", lang))
        };
        let hue = |k: &str| m[k].as_str().unwrap_or("").to_uppercase();
        fill(
            t,
            &[
                ("time", short_time((self.e - self.s) as f64 / tick_hz)),
                // (a chip with no address by its name)
                ("usual", s("usual_s")),
                ("waited", s("waited_s")),
                ("takes", s("takes_s")),
                ("addr", m["device"].as_str().map_or_else(|| hex("addr"), String::from)),
                ("byte", int("byte")),
                ("n", int("silent")),
                ("led", int("led")),
                ("in_view", int("in_view")),
                ("past", int("bytes")),
                ("at", m["at"].as_str().unwrap_or("").to_string()),
                ("clocks", int("clocks")),
                ("hz", int("hz")),
                ("word", int("word")),
                ("volts", m["volts"].as_f64().map(|v| v.to_string()).unwrap_or_default()),
                (
                    "usual_volts",
                    m["usual_volts"].as_f64().map(|v| v.to_string()).unwrap_or_default(),
                ),
                ("rise", ns("rise_ns")),
                ("late", ns("late_ns")),
                ("high", ns("high_ns")),
                (
                    "percent",
                    m["percent"].as_f64().map(|p| p.to_string()).unwrap_or_default(),
                ),
                ("setup", ns("setup_ns")),
                ("limit", ns("limit_ns")),
                ("sent", hue("sent")),
                ("got", hue("got")),
                ("value", int("value")),
                ("unit", int("unit")),
                ("frames", int("frames")),
                ("refusal", refusal()),
                ("crossed", crossed()),
                ("line", self.lines_shown(layout)),
                ("with", layout.shown_name(m["with"].as_str().unwrap_or("")).to_string()),
                (
                    "off",
                    m["usual"]
                        .as_u64()
                        .zip(m["percent"].as_f64())
                        .map(|(u, p)| crate::lane_info::off_words(u as u32, p, lang))
                        .unwrap_or_default(),
                ),
            ],
        )
    }
    /// Its lines by the names the screen has for them ("SCL": of a digital line made of a voltage, the voltage's).
    pub fn lines_shown(&self, layout: &Layout) -> String {
        let mut v: Vec<&str> = vec![];
        for l in &self.lines {
            let l = layout.shown_name(l);
            if !v.contains(&l) {
                v.push(l);
            }
        }
        v.join(" ")
    }
    /// The one channel it is on (of a digital line made of a voltage, the voltage; None: on several).
    pub fn channel(&self, layout: &Layout) -> Option<String> {
        let mut of = self.lines.iter().map(|l| {
            let made = layout.derived.iter().find(|d| d.name == *l);
            made.map_or(l, |d| &d.from)
        });
        let one = of.next()?;
        of.all(|l| l == one).then(|| one.clone())
    }
    /// It is on its line's own waveform (a held clock, a thin pulse): framed there. The others are of what was read,
    /// framed on the bus's rows.
    fn on_line(&self) -> bool {
        // (what a line in no bus tells has no rows to be on)
        self.claim.is_none()
            || matches!(
                self.kind.as_str(),
                "clock_stretch"
                    | "sda_held"
                    | "scl_held"
                    | "clock_stopped"
                    | "cs_each_byte"
                    | "break"
                    | "odd_clocks"
                    | "id_no_answer"
                    | "spike"
                    | "bounce"
                    | "low_high"
                    | "high_low"
                    | "slow_rise"
                    | "short_setup"
                    | "ringing"
                    | "led_paused"
                    | "chip_off"
                    | "contact_bounce"
                    | "no_echo"
                    | "both_on"
                    | "odd_pulse"
                    | "enable_early"
                    | "dir_late"
                    | "floating"
                    | "supply_dip"
            )
    }
    /// It is of the whole recording (a speed, a line resting low): listed, not framed.
    pub fn of_all(&self) -> bool {
        matches!(
            self.kind.as_str(),
            "speed_off"
                | "inverted"
                | "uneven_bits"
                | "led_timing"
                | "address_scan"
                | "nobody_answers"
                | "names_crossed"
        )
    }
}

impl Analysis {
    /// Each claim's findings as a layer of its own after its others (`LAYER`), in words of `lang`; made again when the
    /// language changes.
    pub fn word_findings(&mut self, tick_hz: f64, layout: &Layout, lang: Lang) {
        let fs = std::mem::take(&mut self.findings);
        for (ci, c) in self.claims.iter_mut().enumerate() {
            c.layers.retain(|l| l.name != LAYER);
            let of: Vec<&Finding> = fs.iter().filter(|f| f.claim == Some(ci)).collect();
            // (a claim with nothing read has no list to have them in)
            if of.is_empty() || c.layers.is_empty() {
                continue;
            }
            let items = of
                .iter()
                .enumerate()
                .map(|(i, f)| {
                    let it = Item {
                        s: f.s,
                        e: f.e + 1,
                        status: f.level,
                        id: i as u32,
                    };
                    (it, f.words(tick_hz, layout, lang), f.title(lang))
                })
                .collect();
            let track = Track::new(LAYER, items);
            let rows = track
                .items()
                .iter()
                .map(|it| {
                    let f = of[it.id as usize];
                    json!({"s": f.s, "e": f.e, "what": f.words(tick_hz, layout, lang), "line": f.lines_shown(layout)})
                })
                .collect();
            c.layers.push(Layer {
                name: LAYER.into(),
                rows: Rows::Json(rows),
                track,
                columns: vec!["what".into(), "line".into()],
                pin: None,
                restored: 0,
                repaired: 0,
                incomplete: 0,
            });
        }
        self.findings = fs;
    }

    /// What was found on claim `ci` in a few words, for the line of results: the one thing with its figures, one or
    /// two kinds with how many of each, else how many in all; and the worst of their levels. None: nothing that its
    /// chip does not say already (a speed off, nobody answering).
    pub fn findings_said(&self, ci: usize, tick_hz: f64, layout: &Layout, lang: Lang) -> Option<(Status, String)> {
        let silent = self.claims.get(ci)?.unanswered.is_some();
        let fs: Vec<&Finding> = self
            .findings
            .iter()
            .filter(|f| f.claim == Some(ci))
            .filter(|f| match f.kind.as_str() {
                "speed_off" => false,
                "no_answer" | "no_ack" => !silent,
                _ => true,
            })
            .collect();
        let level = fs.iter().map(|f| f.level).max()?;
        let mut kinds: Vec<(String, usize)> = vec![];
        for f in &fs {
            let t = f.title(lang);
            match kinds.iter_mut().find(|k| k.0 == t) {
                Some(k) => k.1 += 1,
                None => kinds.push((t, 1)),
            }
        }
        let text = match (&fs[..], &kinds[..]) {
            ([f], _) => f.words(tick_hz, layout, lang),
            (_, [_] | [_, _]) => {
                let k: Vec<String> = kinds.iter().map(|(t, n)| times(t, *n)).collect();
                k.join(" · ")
            }
            _ => fill(tr("findings.several", lang), &[("n", fs.len().to_string())]),
        };
        Some((level, text))
    }
}

/// "Thin pulse ×11"; of one: "Thin pulse".
fn times(title: &str, n: usize) -> String {
    if n > 1 {
        format!("{title} ×{n}")
    } else {
        title.to_string()
    }
}

/// A finding in view (or several of a kind that would touch): the frame around its lanes and its words.
#[derive(Clone, Debug, PartialEq)]
pub struct FindingShape {
    /// the claim, and the row in its findings' layer (of several: the first's); None: a line's in no bus
    pub claim: Option<usize>,
    pub row: usize,
    pub count: usize,
    pub level: Status,
    /// from the plot's left
    pub x0: f32,
    pub x1: f32,
    /// the lanes framed, those that touch in one: from the lanes' top
    pub spans: Vec<(f32, f32)>,
    /// its words as written (empty: no room), their left and their middle's height
    pub label: String,
    pub at: (f32, f32),
    /// its words in full, for the pointer over it
    pub said: String,
    /// the one chosen in the list is in it
    pub current: bool,
}

/// The words' size, and the height and the margins of the ground they are written on.
pub const TEXT_PX: f32 = 11.0;
const LABEL_H: f32 = 15.0;
const LABEL_PAD: f32 = 3.0;
/// Frames of a kind on the same lanes each with its words; of more, the first says how many.
const SAID: usize = 3;
/// The least a frame is wide, and how far it stands off an edge of the waveform it is around.
const MIN_W: f32 = 12.0;
const OFF_EDGE: f32 = 3.0;

/// The frames of what was found, in view `vp`, on the lanes laid out; `item` is the item chosen.
pub fn shapes_in(
    doc: &Document,
    layout: &Layout,
    lanes: &[LaneScene],
    vp: &Viewport,
    lang: Lang,
    item: Option<ItemRef>,
) -> Vec<FindingShape> {
    let Some(a) = doc.analysis.as_ref().filter(|a| !a.findings.is_empty()) else {
        return vec![];
    };
    let mut out: Vec<(&Finding, FindingShape)> = vec![];
    let mut rows = vec![0usize; a.claims.len()];
    for f in &a.findings {
        let row = match f.claim.map(|c| rows.get_mut(c)) {
            Some(Some(row)) => std::mem::replace(row, *row + 1),
            Some(None) => continue,
            None => 0,
        };
        if f.of_all() || f.claim.is_some_and(|c| layout.hidden_claims.contains(&c)) {
            continue;
        }
        let (mut x0, mut x1) = (vp.x_of(f.s as f64), vp.x_of((f.e + 1) as f64));
        if x1 < 0.0 || x0 > vp.width {
            continue;
        }
        if f.on_line() {
            (x0, x1) = (x0 - OFF_EDGE, x1 + OFF_EDGE);
        }
        if x1 - x0 < MIN_W {
            let c = (x0 + x1) / 2.0;
            (x0, x1) = (c - MIN_W / 2.0, c + MIN_W / 2.0);
        }
        // (an end out of view stays out of it)
        let (x0, x1) = (x0.max(-MIN_W), x1.min(vp.width + MIN_W));
        let spans = spans_of(f, doc, layout, lanes);
        if spans.is_empty() {
            continue;
        }
        let current = item.is_some_and(|it| {
            Some(it.claim) == f.claim && it.row == row && a.layer(it.claim, it.layer).is_some_and(|l| l.name == LAYER)
        });
        // one of the kind before it on the same lanes that it would touch: one frame for both
        if let Some((_, p)) = out
            .iter_mut()
            .rev()
            .find(|(o, p)| (o.claim, o.key()) == (f.claim, f.key()) && p.spans == spans)
            .filter(|(_, p)| x0 <= p.x1 + 2.0)
        {
            p.x1 = p.x1.max(x1);
            p.count += 1;
            p.current |= current;
            continue;
        }
        out.push((
            f,
            FindingShape {
                claim: f.claim,
                row,
                count: 1,
                level: f.level,
                x0,
                x1,
                spans,
                label: String::new(),
                at: (0.0, 0.0),
                said: String::new(),
                current,
            },
        ));
    }
    // many of a kind on the same lanes: the first in view says how many, the others are frames alone
    let mut many: Vec<(usize, usize)> = vec![(0, 0); out.len()];
    for i in 0..out.len() {
        let same = |j: &usize| {
            let ((f, s), (g, t)) = (&out[i], &out[*j]);
            (f.claim, f.key()) == (g.claim, g.key()) && s.spans == t.spans
        };
        let all: Vec<usize> = (0..out.len()).filter(same).collect();
        if all.len() > SAID {
            many[i] = (all[0], all.iter().map(|&j| out[j].1.count).sum());
        }
    }
    // their words: the worst first (of a supply's dips the deepest), none over another's nor over what was read
    let mut order: Vec<usize> = (0..out.len()).collect();
    let deep = |f: &Finding| f.more["volts"].as_f64().filter(|_| f.key() == "supply_dip");
    order.sort_by(|&i, &j| {
        let of = |k: usize| (!out[k].1.current, std::cmp::Reverse(out[k].1.level));
        let (a, b) = (deep(out[i].0), deep(out[j].0));
        of(i).cmp(&of(j)).then(match (a, b) {
            (Some(a), Some(b)) => a.total_cmp(&b),
            _ => std::cmp::Ordering::Equal,
        })
    });
    let frames: Vec<Frame> = out.iter().map(|(_, s)| (s.x0, s.x1, s.spans.clone())).collect();
    let mut taken: Vec<[f32; 4]> = vec![];
    for i in order {
        let (f, s) = &mut out[i];
        let beside = matches!(
            f.key(),
            "ringing" | "spike" | "bounce" | "contact_bounce" | "supply_dip"
        );
        let title = f.title(lang);
        let words = f.words(doc.tick_hz, layout, lang);
        let texts = if s.count > 1 {
            [times(&title, s.count), title]
        } else {
            [words, title]
        };
        s.said = texts[0].clone();
        let texts = match many[i] {
            (_, 0) => texts,
            (first, n) if first == i => [times(&texts[1], n), texts[1].clone()],
            _ if s.current => texts,
            _ => continue,
        };
        if let Some((k, at, w)) = place(s, beside, &texts, lanes, vp.width, (&taken, &frames)) {
            taken.push([at.0, at.1 - LABEL_H / 2.0, at.0 + w, at.1 + LABEL_H / 2.0]);
            s.label = texts[k].clone();
            s.at = at;
        }
    }
    out.into_iter().map(|(_, s)| s).collect()
}

/// Whether lane `k` is of one of `lines`: its own, or the voltage's a digital line among them is made of.
fn is_of(k: &LaneKind, lines: &[String], doc: &Document, layout: &Layout) -> bool {
    match k {
        LaneKind::Digital(i) => doc.lines.get(*i).is_some_and(|l| lines.contains(&l.name)),
        LaneKind::Analog(i) => doc.analog.get(*i).is_some_and(|a| {
            lines.contains(&a.name)
                || layout
                    .derived
                    .iter()
                    .any(|d| d.from == a.name && lines.contains(&d.name))
        }),
        _ => false,
    }
}

/// The lanes `is` says, from the lanes' top, those that touch as one (none of a hidden channel).
fn joined(lanes: &[LaneScene], is: impl Fn(&LaneKind) -> bool) -> Vec<(f32, f32)> {
    let mut v: Vec<(f32, f32)> = vec![];
    for l in lanes.iter().filter(|l| !l.lane.thin && is(&l.lane.kind)) {
        let (y0, y1) = (l.y, l.y + l.lane.height);
        match v.last_mut().filter(|p| (p.1 - y0).abs() < 0.5) {
            Some(p) => p.1 = y1,
            None => v.push((y0, y1)),
        }
    }
    v
}

/// The lanes of channel `line`, with those of the digital lines made of it (empty: it is not shown).
pub fn line_spans(line: &str, doc: &Document, layout: &Layout, lanes: &[LaneScene]) -> Vec<(f32, f32)> {
    let mut all = vec![line.to_string()];
    all.extend(layout.derived.iter().filter(|d| d.from == line).map(|d| d.name.clone()));
    joined(lanes, |k| is_of(k, &all, doc, layout))
}

/// The lanes a finding is framed on: its line's (a digital line made of a voltage with the voltage's), else its bus's
/// rows.
fn spans_of(f: &Finding, doc: &Document, layout: &Layout, lanes: &[LaneScene]) -> Vec<(f32, f32)> {
    let on_line = joined(lanes, |k| is_of(k, &f.lines, doc, layout));
    let on_rows = joined(
        lanes,
        |k| matches!(k, LaneKind::Ann { claim, .. } if Some(*claim) == f.claim),
    );
    match f.on_line() {
        true if !on_line.is_empty() => on_line,
        false if on_rows.is_empty() => on_line,
        _ => on_rows,
    }
}

/// A frame's left, its right and the lanes it is around.
type Frame = (f32, f32, Vec<(f32, f32)>);

/// Where a frame's words go: which of `texts` (the longer first), its left and its middle's height, its width. Inside
/// the frame where that has the room and nothing is written there, else right of it, else left; `beside`: inside last (it
/// would cover the very shape the frame is around). Over another frame only where neither text has a place beside it.
fn place(
    s: &FindingShape,
    beside: bool,
    texts: &[String; 2],
    lanes: &[LaneScene],
    width: f32,
    (taken, frames): (&[[f32; 4]], &[Frame]),
) -> Option<(usize, (f32, f32), f32)> {
    let clear = |x: f32, y: f32, w: f32, l: &LaneScene| {
        let (y0, y1) = (y - LABEL_H / 2.0, y + LABEL_H / 2.0);
        let read = match &l.content {
            LaneContent::Ann(bs) => bs.iter().any(|b| b.x0 < x + w && b.x1 > x),
            _ => false,
        };
        !read && x >= 0.0 && x + w <= width && !taken.iter().any(|t| t[0] < x + w && t[2] > x && t[1] < y1 && t[3] > y0)
    };
    let of: Vec<&LaneScene> = lanes
        .iter()
        .filter(|l| !l.lane.thin && s.spans.iter().any(|p| l.y >= p.0 - 0.5 && l.y < p.1 - 0.5))
        .collect();
    let mut over_one = None;
    for (k, t) in texts.iter().enumerate() {
        let w = crate::paint::text_w(t, TEXT_PX) + 2.0 * LABEL_PAD;
        let (a, b) = (s.x0.max(0.0), s.x1.min(width));
        let mut xs = vec![s.x1 + 3.0, s.x0 - 3.0 - w];
        if b - a >= w + 4.0 {
            xs.insert(if beside { 2 } else { 0 }, (a + b - w) / 2.0);
        }
        let over = |x: f32, y: f32| {
            (frames.iter().filter(|f| (f.0, f.1) != (s.x0, s.x1)))
                .any(|f| f.0 < x + w && f.1 > x && f.2.iter().any(|p| y >= p.0 && y < p.1))
        };
        let places = xs.iter().flat_map(|&x| of.iter().map(move |l| (x, l)));
        for (x, l) in places {
            let y = l.y + l.lane.height / 2.0;
            if clear(x, y, w, l) {
                let at = Some((k, (x + LABEL_PAD, y), w));
                if !over(x, y) {
                    return at;
                }
                over_one = over_one.or(at);
            }
        }
    }
    over_one
}

/// The finding whose frame (x, y) is in (y from the lanes' top): the narrowest.
pub fn at(shapes: &[FindingShape], x: f32, y: f32) -> Option<&FindingShape> {
    shapes
        .iter()
        .filter(|s| x >= s.x0 && x <= s.x1 && s.spans.iter().any(|p| y >= p.0 && y < p.1))
        .min_by(|a, b| (a.x1 - a.x0).total_cmp(&(b.x1 - b.x0)))
}
