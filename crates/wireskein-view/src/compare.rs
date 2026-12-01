//! A second recording beside the main one, aligned in time: the same test taken twice, two probes on one board,
//! a capture against a known good one. Its lines are drawn under the main one's on the main one's time axis, and
//! the cursors measure across both (an edge of one to an edge of the other).
//!
//! One main and one reference, not N: what a reference adds is how its ticks become the main one's
//! (main tick = `offset` + `scale` × reference tick), and how that was found ([`AlignBy`]):
//!
//! 1. **File**: an alignment written in either file to the other (`attach/alignment.json`'s `files`,
//!    wireskein-format §5.1.1, matched by the capture's `id`): edges matched by analysis, drift included.
//! 2. **Clock**: both parts' tick 0 on the same probe clock (`start_ns`, the same `boot_id`): one probe's two
//!    captures.
//! 3. **Wall**: both with the host's wall clock beside the probe's (`meta.probe.clock`'s `unix_ns`,
//!    `Document::wall_ns`): two probes read by one host, or by hosts whose clocks agree.
//! 4. **Markers**: a marker in each placed on the same event (by hand, or the first label both have).
//! 5. **Offset**: by hand (where the reference's tick 0 falls on the main's time, in seconds).
//!
//! `Auto` takes the first of 1 to 4 both recordings allow, else no offset (by hand from there).

use crate::document::Document;
use crate::layout::Layout;
use crate::markers::MarkerId;
use crate::{Tick, Viewport};
use serde::{Deserialize, Serialize};

/// How the reference is aligned to the main recording.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum AlignBy {
    /// the first that both allow: file, clock, wall, a marker label both have; else none (offset 0)
    Auto,
    /// an alignment one file holds to the other (`attach/alignment.json`'s `files`)
    File,
    /// the probe's clock (`start_ns`) both parts were taken on (the same boot)
    Clock,
    /// the host's wall clock both were read with (`unix_ns`)
    Wall,
    /// a marker of the main recording and one of the reference's on the same event
    Markers { main: MarkerId, reference: MarkerId },
    /// the reference's tick 0 at this time of the main one (seconds from its tick 0)
    Offset { seconds: f64 },
}

impl AlignBy {
    /// The text key of its name (`text::tr`).
    pub fn text_key(&self) -> &'static str {
        match self {
            AlignBy::Auto => "ref.by_none",
            AlignBy::File => "ref.by_file",
            AlignBy::Clock => "ref.by_clock",
            AlignBy::Wall => "ref.by_wall",
            AlignBy::Markers { .. } => "ref.by_markers",
            AlignBy::Offset { .. } => "ref.by_offset",
        }
    }
}

/// The reference recording and how its time maps onto the main one's.
pub struct Reference {
    pub doc: Document,
    /// how its channels are shown (from its file's `view/layout.json`, else fresh)
    pub layout: Layout,
    /// main tick = offset + scale × reference tick
    pub offset: f64,
    pub scale: f64,
    /// how the mapping was found (`Auto` resolved: never `Auto` here once aligned)
    pub by: AlignBy,
    /// what was asked (`Auto` kept, so a new main recording is aligned afresh the same way)
    pub asked: AlignBy,
}

impl Reference {
    /// A recording as the reference (not aligned yet: offset 0, the ticks' rates).
    pub fn new(doc: Document) -> Reference {
        let layout = doc
            .view_layout
            .as_ref()
            .and_then(|v| serde_json::from_value::<Layout>(v.clone()).ok())
            .map(|l| crate::session::fit_layout(l, &doc))
            .unwrap_or_else(|| Layout::for_document(&doc));
        Reference {
            doc,
            layout,
            offset: 0.0,
            scale: 1.0,
            by: AlignBy::Offset { seconds: 0.0 },
            asked: AlignBy::Auto,
        }
    }
    /// The main recording's tick of reference tick t.
    pub fn to_main(&self, t: f64) -> f64 {
        self.offset + self.scale * t
    }
    /// The reference's tick of main tick t.
    pub fn to_ref(&self, t: f64) -> f64 {
        (t - self.offset) / self.scale
    }
    /// The reference's view of what a main view shows (the same pixels).
    pub fn viewport(&self, vp: &Viewport) -> Viewport {
        Viewport {
            t0: self.to_ref(vp.t0),
            tpp: vp.tpp / self.scale,
            width: vp.width,
        }
    }
    /// The reference's tick 0 on the main one's time, seconds (`main_hz`: the main's ticks a second).
    pub fn offset_s(&self, main_hz: f64) -> f64 {
        self.offset / main_hz
    }
    /// Aligned to `main` as asked (`Auto`: the first way both allow). An error leaves it as it was.
    pub fn align(&mut self, main: &Document, by: &AlignBy) -> Result<(), String> {
        let (offset, scale, got) = alignment(main, &self.doc, by)?;
        self.offset = offset;
        self.scale = scale;
        self.by = got;
        self.asked = by.clone();
        Ok(())
    }
}

/// main tick = offset + scale × reference tick, by `by`; and the way it was found.
pub fn alignment(main: &Document, r: &Document, by: &AlignBy) -> Result<(f64, f64, AlignBy), String> {
    let rate = main.tick_hz / r.tick_hz;
    let from_ns = |main_ns: i64, ref_ns: i64| (ref_ns - main_ns) as f64 * 1e-9 * main.tick_hz;
    match by {
        AlignBy::Auto => {
            for way in [AlignBy::File, AlignBy::Clock, AlignBy::Wall] {
                if let Ok(x) = alignment(main, r, &way) {
                    return Ok(x);
                }
            }
            if let Some((a, b)) = same_label(main, r) {
                return alignment(main, r, &AlignBy::Markers { main: a, reference: b });
            }
            Ok((0.0, rate, AlignBy::Offset { seconds: 0.0 }))
        }
        AlignBy::File => file_alignment(main, r).ok_or_else(|| "neither file holds an alignment to the other".into()),
        AlignBy::Clock => {
            let (a, b) = (main.part_info().start_ns, r.part_info().start_ns);
            let (Some(a), Some(b)) = (a, b) else {
                return Err("both need their tick 0 on the probe's clock (start_ns)".into());
            };
            match (boot_of(main), boot_of(r)) {
                (Some(x), Some(y)) if x == y => Ok((from_ns(a, b), rate, AlignBy::Clock)),
                _ => Err("not taken on the same probe clock (boot_id)".into()),
            }
        }
        AlignBy::Wall => {
            let (Some(a), Some(b)) = (main.wall_ns(), r.wall_ns()) else {
                return Err("both need the host's wall clock beside the probe's (meta.probe.clock unix_ns)".into());
            };
            Ok((from_ns(a, b), rate, AlignBy::Wall))
        }
        AlignBy::Markers { main: a, reference: b } => {
            let ma = main.markers.get(*a).ok_or("no such marker in the main recording")?;
            let mb = r.markers.get(*b).ok_or("no such marker in the reference")?;
            Ok((ma.t as f64 - rate * mb.t as f64, rate, by.clone()))
        }
        AlignBy::Offset { seconds } => {
            if !seconds.is_finite() {
                return Err("an offset in seconds".into());
            }
            Ok((seconds * main.tick_hz, rate, by.clone()))
        }
    }
}

/// The boot of a part's probe clock: the part's `boot_id`, else the probe's clock reading's.
fn boot_of(d: &Document) -> Option<serde_json::Value> {
    if let Some(b) = d.meta.get("boot_id") {
        return Some(b.clone());
    }
    let c = d.meta.get("probe")?.get("clock")?;
    ["before", "after"]
        .iter()
        .find_map(|k| c.get(*k).and_then(|r| r.get("boot_id")).cloned())
}

/// The first marker label both recordings have: their markers.
fn same_label(main: &Document, r: &Document) -> Option<(MarkerId, MarkerId)> {
    main.markers.iter().find_map(|a| {
        (!a.name.is_empty())
            .then(|| r.markers.iter().find(|b| b.name == a.name))
            .flatten()
            .map(|b| (a.id, b.id))
    })
}

/// An alignment either file holds to the other (`files`, matched by name and capture id): wireskein-format
/// §5.1.1 says a file's logic tick t is tick a + b × t of the file it names.
fn file_alignment(main: &Document, r: &Document) -> Option<(f64, f64, AlignBy)> {
    let of = |holder: &Document, named: &Document| -> Option<(f64, f64)> {
        let files = holder.alignment.as_ref()?;
        if files.get("format")?.as_str()? != "wireskein-alignment/1" {
            return None;
        }
        let e = files.get("files")?.get(named.title.as_str())?;
        let id = e.get("capture_id")?.as_str()?;
        (named.capture_id.as_deref() == Some(id)).then_some(())?;
        Some((e.get("offset_ticks")?.as_f64()?, e.get("scale")?.as_f64()?))
    };
    // the reference names the main: main = a + b ref
    if let Some((a, b)) = of(r, main) {
        return Some((a, b, AlignBy::File));
    }
    // the main names the reference: ref = a + b main, so main = (ref - a) / b
    let (a, b) = of(main, r)?;
    (b != 0.0).then(|| (-a / b, 1.0 / b, AlignBy::File))
}

/// The reference's lines and analog channels as the scene's lanes take them, in its layout's order.
pub(crate) fn lanes(r: &Reference) -> Vec<crate::layout::Lane> {
    use crate::layout::{Lane, LaneKind, RowKey};
    let mut out = vec![];
    for row in &r.layout.order {
        let RowKey::Channel(key) = row else { continue };
        let Some(st) = r.layout.style(key) else { continue };
        if st.hidden {
            continue;
        }
        let kind = if st.analog {
            r.doc
                .analog
                .iter()
                .position(|a| a.name == *key)
                .map(LaneKind::RefAnalog)
        } else {
            r.doc.line_index(key).map(LaneKind::RefDigital)
        };
        if let Some(kind) = kind {
            out.push(Lane {
                kind,
                height: st.height,
                label: st.shown_name().into(),
                color: st.color,
            });
        }
    }
    out
}

/// The ticks of the reference that a main stretch [a, b) covers.
pub fn ref_span(r: &Reference, a: Tick, b: Tick) -> (Tick, Tick) {
    (r.to_ref(a as f64).round() as Tick, r.to_ref(b as f64).round() as Tick)
}
