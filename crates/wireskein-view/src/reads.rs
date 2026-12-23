//! Where a reading took its bits, marked on the waveform (docs/design.md §6): a clocked bus's sampling edges as
//! small arrows on its clock's lane, up where it read on the rising edge, down on the falling one.
//!
//! The instants are the analysis's own: a clocked reading's layer `bits` (docs/analysis-format.md §3.2: `clock`,
//! `data`, `sample_edge`, `t`, `values`), kept beside the claim's layers as [`Reads`]. Nothing is worked out from
//! a bus's settings: a reading that gives no `bits` (a UART, a part read in pieces, a decode's document) has no
//! marks.
//!
//! The marks are drawn only where each has room ([`MIN_GAP_PX`] between every two in view): all of those in view,
//! or none. Never some of them, or one for several: a mark stands at an instant read.

use crate::analysis::Claim;
use crate::layout::LaneKind;
use crate::plan::fill;
use crate::scene::LaneScene;
use crate::text::{Lang, tr};
use crate::{Document, Tick, Viewport};
use serde_json::Value;

/// The least room between two marks, in pixels: closer than this anywhere in view, none is drawn.
pub const MIN_GAP_PX: f32 = 7.0;

/// The instants a clocked reading took its bits at (its layer `bits`).
#[derive(Clone, Debug, PartialEq)]
pub struct Reads {
    /// the clock's line, by name
    pub clock: String,
    /// the data lines read, by name
    pub data: Vec<String>,
    /// read on the clock's rising edge (false: its falling one)
    pub rise: bool,
    /// every sampling edge's tick, in order
    pub t: Vec<Tick>,
    /// for each data line, its level at each `t`
    pub values: Vec<Vec<u8>>,
}

impl Reads {
    /// A reading's `bits` as its document gives it (None: not a clocked reading's, no instants, or an edge that is
    /// neither `rise` nor `fall`).
    pub fn of(bits: &Value) -> Option<Reads> {
        let rise = match bits.get("sample_edge")?.as_str()? {
            "rise" => true,
            "fall" => false,
            _ => return None,
        };
        let t: Vec<Tick> = bits
            .get("t")?
            .as_array()?
            .iter()
            .map(|v| v.as_f64().map(|x| x.round() as Tick))
            .collect::<Option<_>>()?;
        if t.is_empty() || t.windows(2).any(|w| w[1] < w[0]) {
            return None;
        }
        let data: Vec<String> = bits
            .get("data")
            .and_then(|d| d.as_array())
            .map(|a| a.iter().filter_map(|v| v.as_str().map(String::from)).collect())
            .unwrap_or_default();
        let values: Vec<Vec<u8>> = bits
            .get("values")
            .and_then(|d| d.as_array())
            .map(|a| {
                a.iter()
                    .map(|row| {
                        row.as_array()
                            .map(|r| r.iter().map(|v| v.as_u64().unwrap_or(0) as u8).collect())
                            .unwrap_or_default()
                    })
                    .collect()
            })
            .unwrap_or_default();
        Some(Reads {
            clock: bits.get("clock")?.as_str()?.to_string(),
            data,
            rise,
            t,
            values,
        })
    }

    /// What was read at instant `i`: "SDA 1", "MOSI 1 · MISO 0" (empty: the document gives no values).
    pub fn read_at(&self, i: usize) -> String {
        let parts: Vec<String> = self
            .data
            .iter()
            .zip(&self.values)
            .filter_map(|(name, v)| v.get(i).map(|b| format!("{name} {b}")))
            .collect();
        parts.join(" · ")
    }

    /// The instants in view (`first..end`, indices of `t`) when each has room (`MIN_GAP_PX`), else None: too close
    /// to tell apart somewhere in view, or none there.
    pub fn in_view(&self, vp: &Viewport) -> Option<(usize, usize)> {
        let (a, b) = (vp.t0.floor() as Tick, vp.t1().ceil() as Tick);
        let first = self.t.partition_point(|t| *t < a);
        let end = self.t.partition_point(|t| *t <= b);
        // (more than the view's width holds: not looked at one by one)
        if first >= end || (end - first) as f32 > vp.width / MIN_GAP_PX + 1.0 {
            return None;
        }
        let gap = MIN_GAP_PX as f64 * vp.tpp;
        self.t[first..end]
            .windows(2)
            .all(|w| (w[1] - w[0]) as f64 >= gap)
            .then_some((first, end))
    }
}

/// A mark in a view's pixels.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct ReadMark {
    pub x: f32,
    /// what was read there, in words: "Read here: SDA 1"
    pub said: String,
}

/// A clock's marks in view, on its lane.
#[derive(Clone, Debug, PartialEq, serde::Serialize)]
pub struct ReadMarks {
    /// the clock's lane, an index of the scene's lanes
    pub lane: usize,
    /// the claim read, an index of the analysis's
    pub claim: usize,
    /// read on the rising edge: arrows up (false: down)
    pub rise: bool,
    pub marks: Vec<ReadMark>,
}

/// The marks of every claim's sampling edges in view, each on its clock's lane (none on a thin lane, or for a clock
/// whose lane is not among `lanes`).
pub fn marks_in(doc: &Document, claims: &[Claim], lanes: &[LaneScene], vp: &Viewport, lang: Lang) -> Vec<ReadMarks> {
    let mut out = vec![];
    for (ci, c) in claims.iter().enumerate() {
        let Some(r) = &c.reads else { continue };
        let Some(line) = doc.line_index(&r.clock) else { continue };
        let Some(lane) = lanes
            .iter()
            .position(|l| l.lane.kind == LaneKind::Digital(line) && !l.lane.thin)
        else {
            continue;
        };
        let Some((first, end)) = r.in_view(vp) else { continue };
        let marks = (first..end)
            .map(|i| {
                let read = r.read_at(i);
                ReadMark {
                    x: vp.x_of(r.t[i] as f64),
                    said: if read.is_empty() {
                        tr("reads.here_bare", lang).to_string()
                    } else {
                        fill(tr("reads.here", lang), &[("read", read)])
                    },
                }
            })
            .collect();
        out.push(ReadMarks {
            lane,
            claim: ci,
            rise: r.rise,
            marks,
        });
    }
    out
}

/// How near the pointer a mark is taken as the one under it, in pixels.
pub const REACH_PX: f32 = 3.5;

/// A mark at x on a lane whose middle is y, as rectangles (x0, y0, x1, y1) a frontend fills: a small arrow, 5 px
/// wide and 8 px high, its head up where the bit was read on the rising edge (`rise`), down on the falling one.
/// Small beside a lane, so the waveform under it stays in sight.
pub fn arrow_rects(x: f32, y: f32, rise: bool) -> [(f32, f32, f32, f32); 4] {
    let (x, y) = (x.round(), y.round());
    // (the head's rows from its tip, then the stem; d: down the screen from the tip)
    let d = if rise { 1.0 } else { -1.0 };
    let tip = y - 4.0 * d;
    let row = |k: f32, half: f32, n: f32| {
        let (a, b) = (tip + k * d, tip + (k + n) * d);
        (x - half, a.min(b), x + half + 1.0, a.max(b))
    };
    [
        row(0.0, 0.0, 1.0),
        row(1.0, 1.0, 1.0),
        row(2.0, 2.0, 1.0),
        row(3.0, 0.0, 5.0),
    ]
}

/// The mark under the pointer: the nearest within `reach` pixels of `x` on lane `lane` (an index of the scene's).
pub fn mark_at(marks: &[ReadMarks], lane: usize, x: f32, reach: f32) -> Option<&ReadMark> {
    marks
        .iter()
        .filter(|m| m.lane == lane)
        .flat_map(|m| m.marks.iter())
        .filter(|m| (m.x - x).abs() <= reach)
        .min_by(|a, b| (a.x - x).abs().total_cmp(&(b.x - x).abs()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_reading_s_bits_and_the_marks_that_have_room() {
        let bits = json!({"clock": "SCL", "data": ["SDA"], "sample_edge": "rise", "t": [100, 200, 300, 400],
            "values": [[1, 0, 1, 1]], "deglitch": 0});
        let r = Reads::of(&bits).unwrap();
        assert!(r.rise && r.clock == "SCL" && r.t == [100, 200, 300, 400]);
        assert_eq!(r.read_at(1), "SDA 0");
        // 100 ticks apart at 10 ticks a pixel: 10 px each, all in view
        assert_eq!(r.in_view(&Viewport::new(0.0, 10.0, 800.0)), Some((0, 4)));
        // the view on the middle two
        assert_eq!(r.in_view(&Viewport::new(150.0, 1.0, 200.0)), Some((1, 3)));
        // 2 px each: none (never some of them)
        assert_eq!(r.in_view(&Viewport::new(0.0, 50.0, 800.0)), None);
        // none in view
        assert_eq!(r.in_view(&Viewport::new(1000.0, 1.0, 800.0)), None);
        // one pair too close in view: none; out of view: the others
        let r = Reads::of(&json!({"clock": "C", "sample_edge": "fall", "t": [100, 102, 300, 400]})).unwrap();
        assert!(!r.rise && r.read_at(0).is_empty());
        assert_eq!(r.in_view(&Viewport::new(0.0, 1.0, 800.0)), None);
        assert_eq!(r.in_view(&Viewport::new(200.0, 1.0, 800.0)), Some((2, 4)));
        // not a clocked reading's bits
        assert_eq!(Reads::of(&json!({"s": [1, 2], "bit": [0, 1]})), None);
        assert_eq!(Reads::of(&json!({"clock": "C", "sample_edge": "both", "t": [1]})), None);
        assert_eq!(Reads::of(&json!({"clock": "C", "sample_edge": "rise", "t": []})), None);
        // the arrow: its tip above the lane's middle for a rising edge, below for a falling one, 8 px high
        let up = arrow_rects(100.2, 50.0, true);
        assert_eq!(up[0], (100.0, 46.0, 101.0, 47.0));
        assert_eq!(up[2], (98.0, 48.0, 103.0, 49.0));
        assert_eq!(up[3], (100.0, 49.0, 101.0, 54.0));
        let down = arrow_rects(100.2, 50.0, false);
        assert_eq!(down[0], (100.0, 53.0, 101.0, 54.0));
        assert_eq!(down[3], (100.0, 46.0, 101.0, 51.0));
    }
}
