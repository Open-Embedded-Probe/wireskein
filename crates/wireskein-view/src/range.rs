//! Ranges of a recording and what is done with one (docs/design.md §6.1): the view narrowed to a range with the
//! recording as it is ([`Session::narrow`], [`Session::bounds`]), a range from the selection, the view, a marker,
//! two markers or the active part ([`RangeFrom`], [`Session::range_of`]), the active part offered when the quiet
//! around it is long ([`Session::active_offer`]), what the line of results says of it ([`LineNote`]), and the
//! markers as the table below lists them ([`MarkerRow`]).
//!
//! Nothing here takes a middle out of a recording: what is kept or shown is always one continuous stretch, so no
//! time shifts.

use crate::command::Command;
use crate::markers::{Marker, MarkerId};
use crate::plan::fill;
use crate::text::tr;
use crate::{Session, Tick, Viewport};
use serde::{Deserialize, Serialize};

/// Where a range comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum RangeFrom {
    /// the selection, else what the focused view shows
    Auto,
    Selection,
    /// what the focused view shows
    View,
    /// a marker's stretch: a span's own, a point's up to the next marker (`MarkerSet::stretch`)
    Marker(MarkerId),
    /// from one marker to another (both ends of both within)
    Between(MarkerId, MarkerId),
    /// from the marker selected last (`SelectFrom(Marker)`) to this one; with none selected, this one's stretch
    To(MarkerId),
    /// the active part: from the first change to the last, a little added on each side (`Session::active_range`)
    Active,
    Ticks(Tick, Tick),
}

/// The active part is offered when it (with what is added around it) is at most this share of the recording: with
/// more than half, narrowing would not even double the zoom, so there is little quiet to tidy away.
pub const ACTIVE_SHARE_MAX: f64 = 0.5;
/// What is added on each side of the active part, as a share of its length: the first and last changes do not sit
/// on the border, and the level before and after shows.
pub const ACTIVE_PAD: f64 = 0.05;

/// What a note of the line of results is about.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NoteKind {
    /// the view is narrowed: the range, of how much
    Shown,
    /// the analysis read a range only
    Analyzed,
    /// the quiet before and after is long: narrowing to the active part is offered
    Offer,
    /// markers are hidden: how many
    Hidden,
    /// hidden channels' lanes are left out (`Layout::omit_hidden`): how many, and all of them shown again
    Rows,
    /// (beside `Rows`, no text of its own) the lanes left out shown thin again
    RowsThin,
}

/// Something the line of results always says in words, with the way back (or on) beside it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LineNote {
    pub kind: NoteKind,
    /// "Showing 12.3 s – 12.9 s of 40 s"
    pub text: String,
    /// the button's words: "Show all"
    pub action: String,
    /// the command it runs (an id of the catalogue: `Session::command_for`)
    pub command: &'static str,
}

/// A marker as the table below lists it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MarkerRow {
    pub id: MarkerId,
    pub name: String,
    pub note: String,
    /// "#rrggbb", None: the theme's
    pub color: Option<String>,
    /// its time under the time base
    pub at: String,
    /// its stretch's length (a point's: up to the next marker)
    pub length: String,
    /// its stretch in ticks
    pub t: Tick,
    pub end: Tick,
    /// a span of its own (false: a point, its stretch reaches to the next marker)
    pub span: bool,
    pub hidden: bool,
    /// the channel it is on (None: over every lane), and as the screen names it
    pub line: Option<String>,
    pub line_name: Option<String>,
    /// out of the range shown (a view narrowed)
    pub outside: bool,
    /// the one chosen (`detail::Subject::Marker`)
    pub chosen: bool,
    /// time is counted from it
    pub zero: bool,
}

/// A time or a length as a sentence says it: the axis's text without the zeros at its end ("429.0000 ms" →
/// "429 ms"; a time of day is left as it is).
pub fn brief(text: &str) -> String {
    match text.rsplit_once(' ') {
        Some((n, unit)) if n.contains('.') && n.parse::<f64>().is_ok() => {
            format!("{} {unit}", n.trim_end_matches('0').trim_end_matches('.'))
        }
        _ => text.to_string(),
    }
}

/// Whether a marker is drawn with ticks `bounds` looked at: not hidden (by itself, or with all) and within them.
pub fn drawn_in(m: &Marker, bounds: (Tick, Tick), all_hidden: bool) -> bool {
    let (x, y) = m.range();
    !all_hidden && !m.hidden && y >= bounds.0 && x <= bounds.1
}

impl Viewport {
    /// The view that shows ticks [a, b) across `width` pixels.
    pub fn fit_in(a: Tick, b: Tick, width: f32) -> Self {
        Viewport {
            t0: a as f64,
            ..Viewport::fit(b - a, width)
        }
    }
    /// `clamped` inside [a, b).
    pub fn clamped_in(&self, a: Tick, b: Tick) -> Self {
        let v = Viewport {
            t0: self.t0 - a as f64,
            ..*self
        }
        .clamped(b - a);
        Viewport {
            t0: v.t0 + a as f64,
            ..v
        }
    }
    /// `resized` inside [a, b): one that shows all of it goes on showing all.
    pub fn resized_in(&self, width: f32, a: Tick, b: Tick) -> Self {
        let v = Viewport {
            t0: self.t0 - a as f64,
            ..*self
        }
        .resized(width, b - a);
        Viewport {
            t0: v.t0 + a as f64,
            ..v
        }
    }
}

impl Session {
    /// The ticks looked at: the range shown (a view narrowed), else all of the part ((0, 1) without a recording).
    pub fn bounds(&self) -> (Tick, Tick) {
        self.doc.as_ref().map(|d| d.bounds()).unwrap_or((0, 1))
    }

    /// The view of the overview across `width` pixels: all of what is looked at (`bounds`).
    pub fn overview_fit(&self, width: f32) -> Viewport {
        let (a, b) = self.bounds();
        Viewport::fit_in(a, b, width)
    }

    /// Whether a marker is drawn (on the waveform, the overview) and stopped at by "next marker": not hidden (by
    /// itself or with all), and within what is looked at.
    pub fn marker_drawn(&self, m: &Marker) -> bool {
        drawn_in(m, self.bounds(), self.markers_hidden)
    }

    /// How many markers are hidden (all of them when all are hidden).
    pub fn n_markers_hidden(&self) -> usize {
        match &self.doc {
            Some(d) if self.markers_hidden => d.markers.len(),
            Some(d) => d.markers.n_hidden(),
            None => 0,
        }
    }

    /// The active part with `ACTIVE_PAD` of its length (a tick at least) added on each side, within the part.
    pub fn active_range(&self) -> Option<(Tick, Tick)> {
        let d = self.doc.as_ref()?;
        let (a, b) = d.active?;
        let pad = (((b - a) as f64 * ACTIVE_PAD).ceil() as Tick).max(1);
        Some(((a - pad).max(0), (b + 1 + pad).min(d.n_ticks)))
    }

    /// The active part when narrowing to it is worth offering: the view is not narrowed, no capture runs, and it
    /// is at most `ACTIVE_SHARE_MAX` of the recording. Never done by itself.
    pub fn active_offer(&self) -> Option<(Tick, Tick)> {
        let d = self.doc.as_ref()?;
        if d.shown.is_some() || self.capture.capturing() || d.n_ticks <= 0 {
            return None;
        }
        let (a, b) = self.active_range()?;
        ((b - a) as f64 <= d.n_ticks as f64 * ACTIVE_SHARE_MAX).then_some((a, b))
    }

    /// The range a source names, within the part and not empty.
    pub fn range_of(&self, from: RangeFrom) -> Result<(Tick, Tick), String> {
        let lang = self.lang;
        let d = self.doc.as_ref().ok_or("no recording open")?;
        let n = d.n_ticks;
        let none = || tr("msg.no_range", lang).to_string();
        let marker = |id: MarkerId| d.markers.get(id).map(|m| m.range()).ok_or("no such marker");
        let view = || {
            let vp = self.view().vp;
            (vp.t0.floor() as Tick, vp.t1().ceil() as Tick)
        };
        let (a, b) = match from {
            RangeFrom::Auto => self.selection.filter(|(a, b)| a != b).unwrap_or_else(view),
            RangeFrom::Selection => self.selection.ok_or_else(none)?,
            RangeFrom::View => view(),
            RangeFrom::Marker(id) => d.markers.stretch(id, n).ok_or("no such marker")?,
            RangeFrom::Between(x, y) => {
                let ((a, b), (c, e)) = (marker(x)?, marker(y)?);
                (a.min(c), b.max(e))
            }
            RangeFrom::To(id) => match self.marker_anchor.filter(|a| *a != id && d.markers.get(*a).is_some()) {
                Some(x) => return self.range_of(RangeFrom::Between(x, id)),
                None => return self.range_of(RangeFrom::Marker(id)),
            },
            RangeFrom::Active => self
                .active_range()
                .ok_or_else(|| tr("msg.no_active", lang).to_string())?,
            RangeFrom::Ticks(a, b) => (a, b),
        };
        let (a, b) = (a.min(b).clamp(0, n), a.max(b).clamp(0, n));
        if b <= a {
            return Err(tr("msg.empty_range", lang).into());
        }
        Ok((a, b))
    }

    /// The view narrowed to a range of the part (None: all of it again). The recording is as it is: the views and
    /// the overview keep inside the range, the tools' "whole" is the range, and the analysis reads it alone (as
    /// `AnalyzeRange` does; a range analyzed alone that is not inside the new range is let go). The views show all
    /// of the range.
    pub(crate) fn narrow(&mut self, range: Option<(Tick, Tick)>) -> Result<(), String> {
        let lang = self.lang;
        let d = self.doc_mut()?;
        let n = d.n_ticks;
        if range.is_none() && d.shown.is_none() {
            return Err(tr("msg.already_whole", lang).into());
        }
        let range = match range {
            Some((a, b)) => {
                let (a, b) = (a.min(b).clamp(0, n), a.max(b).clamp(0, n));
                if b <= a {
                    return Err(tr("msg.empty_range", lang).into());
                }
                Some((a, b))
            }
            None => None,
        };
        let read = d.read_range();
        d.set_shown(range);
        if let (Some((a, b)), Some((x, y))) = (d.shown, d.analysis_range)
            && !(x >= a && y <= b)
        {
            d.set_analysis_range(None);
        }
        let again = d.read_range() != read;
        let (a, b) = d.bounds();
        // a selection kept as far as it is inside (the one narrowed to is used up: it would be all that shows)
        self.selection = self
            .selection
            .map(|(x, y)| (x.clamp(a, b), y.clamp(a, b)))
            .filter(|&(x, y)| x != y && (x, y) != (a, b));
        let focus = self.focus;
        for v in &mut self.views {
            let vp = Viewport::fit_in(a, b, v.vp.width);
            if v.id == focus && v.vp != vp {
                v.back.push(v.vp);
            }
            v.vp = vp;
        }
        if again {
            self.decode_manual()?;
        }
        Ok(())
    }

    /// What the line of results says in words beside the results, each with its button: the view narrowed (and
    /// the way back), the analysis of a range only, the active part offered, markers hidden.
    pub fn line_notes(&self) -> Vec<LineNote> {
        let lang = self.lang;
        let Some(d) = &self.doc else { return vec![] };
        let axis = self.axis();
        let label = |id: &'static str| {
            crate::command::info(id)
                .map(|c| c.label(lang).to_string())
                .unwrap_or_default()
        };
        let span = |a: Tick, b: Tick| {
            vec![
                ("a", brief(&axis.label(a as f64))),
                ("b", brief(&axis.label(b as f64))),
                ("n", brief(&axis.duration(d.n_ticks as f64))),
            ]
        };
        let mut out = vec![];
        if let Some((a, b)) = d.shown {
            out.push(LineNote {
                kind: NoteKind::Shown,
                text: fill(tr("range.shown", lang), &span(a, b)),
                action: label("range.whole"),
                command: "range.whole",
            });
        }
        if let Some((a, b)) = d.analysis_range {
            out.push(LineNote {
                kind: NoteKind::Analyzed,
                text: fill(tr("range.analyzed", lang), &span(a, b)),
                action: tr("range.analyze_all", lang).to_string(),
                command: "analysis.whole",
            });
        }
        if let Some((a, b)) = self.active_offer() {
            let quiet = 100.0 * (1.0 - (b - a) as f64 / d.n_ticks.max(1) as f64);
            out.push(LineNote {
                kind: NoteKind::Offer,
                text: fill(tr("range.offer", lang), &[("p", format!("{quiet:.0}"))]),
                action: label("range.narrow_active"),
                command: "range.narrow_active",
            });
        }
        let hidden = self.n_markers_hidden();
        if hidden > 0 {
            out.push(LineNote {
                kind: NoteKind::Hidden,
                text: fill(tr("range.hidden", lang), &[("n", hidden.to_string())]),
                action: tr("mk.show_all", lang).to_string(),
                command: "marker.show_all",
            });
        }
        // hidden channels' lanes left out: never without a word of it, and both ways back
        let rows = self.layout.hidden_keys().len();
        if self.layout.omit_hidden && rows > 0 {
            out.push(LineNote {
                kind: NoteKind::Rows,
                text: fill(tr("range.rows_out", lang), &[("n", rows.to_string())]),
                action: tr("range.rows_show", lang).to_string(),
                command: "view.show_hidden",
            });
            out.push(LineNote {
                kind: NoteKind::RowsThin,
                text: String::new(),
                action: tr("range.rows_thin", lang).to_string(),
                command: "view.hidden_out",
            });
        }
        out
    }

    /// The range shown in words ("Showing 12.3 s – 12.9 s of 40 s"), for the overview; None: all is shown.
    /// What the overview above the ruler is, in a sentence (its tip under the pointer): what its height and
    /// brightness mean, and what the frame is.
    pub fn overview_tip(&self) -> String {
        let key = if self.shown_text().is_some() {
            "tip.overview_shown"
        } else {
            "tip.overview"
        };
        crate::text::tr(key, self.lang).to_string()
    }

    pub fn shown_text(&self) -> Option<String> {
        self.line_notes()
            .into_iter()
            .find(|n| n.kind == NoteKind::Shown)
            .map(|n| n.text)
    }

    /// The channels a marker can be on, with their names on the screen: the recording's own lines (a voltage's digital
    /// line goes with it).
    pub fn marker_lines(&self) -> Vec<(String, String)> {
        let Some(d) = &self.doc else { return vec![] };
        let name = |l: &str| (l.to_string(), self.layout.shown_name(l).to_string());
        let made = |l: &str| self.layout.derived.iter().any(|x| x.name == l);
        d.lines
            .iter()
            .map(|l| &l.name)
            .filter(|l| !made(l))
            .chain(d.analog.iter().map(|a| &a.name))
            .map(|l| name(l))
            .collect()
    }

    /// The markers as the table below lists them, in time order: every one (the hidden and those out of the range
    /// shown too, said so).
    pub fn marker_rows(&self) -> Vec<MarkerRow> {
        let Some(d) = &self.doc else { return vec![] };
        let axis = self.axis();
        let (lo, hi) = d.bounds();
        let chosen = match self.subject() {
            crate::detail::Subject::Marker(id) => Some(id),
            _ => None,
        };
        let zero = match self.time_base {
            crate::time::TimeBase::Marker(id) => Some(id),
            _ => None,
        };
        d.markers
            .iter()
            .map(|m| {
                let (a, b) = d.markers.stretch(m.id, d.n_ticks).unwrap_or(m.range());
                let (x, y) = m.range();
                MarkerRow {
                    id: m.id,
                    name: m.name.clone(),
                    note: m.note.clone(),
                    color: m.color.map(|c| c.hex()),
                    at: axis.label(m.t as f64),
                    length: axis.duration((b - a) as f64),
                    t: a,
                    end: b,
                    span: y > x,
                    hidden: m.hidden,
                    line: m.line.clone(),
                    line_name: m.line.as_deref().map(|l| self.layout.shown_name(l).to_string()),
                    outside: y < lo || x > hi,
                    chosen: chosen == Some(m.id),
                    zero: zero == Some(m.id),
                }
            })
            .collect()
    }

    /// Tick t moved onto the start or end of a marker drawn that is within `SNAP_PX` pixels of it in the focused
    /// view (the nearest; else t as it is): a range's end dragged snaps to a marker nearby.
    pub fn snap_to_marker(&self, t: Tick) -> Tick {
        let Some(d) = &self.doc else { return t };
        let within = (crate::session::SNAP_PX as f64 * self.view().vp.tpp).max(0.0);
        d.markers
            .iter()
            .filter(|m| self.marker_drawn(m))
            .flat_map(|m| {
                let (a, b) = m.range();
                [a, b]
            })
            .filter(|e| ((e - t).abs() as f64) <= within)
            .min_by_key(|e| (e - t).abs())
            .unwrap_or(t)
    }

    /// The next marker drawn after tick t (or before it, backwards).
    pub(crate) fn next_marker(&self, t: Tick, forward: bool) -> Option<Tick> {
        let d = self.doc.as_ref()?;
        let mut it = d.markers.iter().filter(|m| self.marker_drawn(m)).map(|m| m.t);
        if forward {
            it.find(|&x| x > t)
        } else {
            it.filter(|&x| x < t).last()
        }
    }

    /// A file's name for each marker's stretch within what is looked at ("<recording>-<marker>.wireskein"; the
    /// same name twice numbered), with the stretch: what "a file per marker" writes. Hidden markers are left out;
    /// characters a file name cannot hold become `_`.
    pub fn marker_files(&self) -> Vec<(String, (Tick, Tick))> {
        let Some(d) = &self.doc else { return vec![] };
        let stem = d.title.rsplit_once('.').map(|x| x.0).unwrap_or(&d.title);
        let (lo, hi) = d.bounds();
        let mut out: Vec<(String, (Tick, Tick))> = vec![];
        for m in d.markers.iter().filter(|m| self.marker_drawn(m)) {
            let Some((a, b)) = d.markers.stretch(m.id, hi) else {
                continue;
            };
            let (a, b) = (a.clamp(lo, hi), b.clamp(lo, hi));
            if b <= a {
                continue;
            }
            let clean: String = m
                .name
                .chars()
                .map(|c| {
                    if c.is_control() || "/\\:*?\"<>|".contains(c) {
                        '_'
                    } else {
                        c
                    }
                })
                .collect();
            let clean = clean.trim().trim_matches('.').to_string();
            let base = if clean.is_empty() { "marker".to_string() } else { clean };
            let mut name = format!("{stem}-{base}.wireskein");
            let mut k = 1;
            while out.iter().any(|(n, _)| n.eq_ignore_ascii_case(&name)) {
                k += 1;
                name = format!("{stem}-{base}-{k}.wireskein");
            }
            out.push((name, (a, b)));
        }
        out
    }

    /// The range asked to be opened in a new tab (`Command::OpenRangeTab`), as a recording of its own held in
    /// memory (as a cut is): the frontend that holds the tabs takes it once and opens it in a new one. The
    /// recording open is as it was.
    pub fn take_tab(&mut self) -> Option<Result<crate::document::Document, String>> {
        let (a, b) = self.tab_range.take()?;
        Some(self.cut_document(a, b))
    }

    /// The same as the bytes of a WireSkein file with a name to give it, where a tab is another core (the web):
    /// `id` the new capture's id (`export::range_bytes`).
    pub fn take_tab_bytes(&mut self, id: Option<String>) -> Option<Result<(String, Vec<u8>), String>> {
        let (a, b) = self.tab_range.take()?;
        let d = self.doc.as_ref()?;
        let name = format!("{}.wireskein", self.range_title(a, b));
        Some(crate::export::range_bytes(d, a, b, id).map(|bytes| (name, bytes)))
    }

    /// A range's recording's title: "<recording> [12.3 s – 12.9 s]".
    pub(crate) fn range_title(&self, a: Tick, b: Tick) -> String {
        let axis = self.axis();
        let title = self.doc.as_ref().map(|d| d.title.as_str()).unwrap_or("");
        let stem = title.strip_suffix(".wireskein").unwrap_or(title);
        format!(
            "{stem} [{} – {}]",
            brief(&axis.label(a as f64)),
            brief(&axis.label(b as f64))
        )
    }

    /// Why this range cannot be made a recording of its own (saved, opened in a tab, cut to), in words, before it
    /// is tried (`export::cut_refused`); None: it can, or there is no recording.
    pub fn cut_refused(&self, r: (Tick, Tick)) -> Option<String> {
        let d = self.doc.as_ref()?;
        crate::export::cut_refused(d, r.0, r.1).map(|k| tr(k, self.lang).to_string())
    }

    /// The commands of ranges and markers that are not a few lines (`Session::apply_inner` hands them here).
    pub(crate) fn apply_range(&mut self, cmd: Command) -> Result<crate::session::Outcome, String> {
        use crate::session::Outcome;
        use Command as C;
        match cmd {
            C::Narrow(from) => {
                let r = self.range_of(from)?;
                self.narrow(Some(r))?;
            }
            C::ShowWhole => self.narrow(None)?,
            C::SelectFrom(from) => {
                let (a, b) = self.range_of(from)?;
                let (lo, hi) = self.bounds();
                if b < lo || a > hi {
                    return Err(tr("msg.outside_shown", self.lang).into());
                }
                self.selection = Some((a.clamp(lo, hi), b.clamp(lo, hi)));
                if let RangeFrom::Marker(id) = from {
                    self.marker_anchor = Some(id);
                }
                self.reveal(a.clamp(lo, hi), b.clamp(lo, hi));
            }
            C::DragRange { t0, t1 } => {
                let (lo, hi) = self.bounds();
                let (a, b) = (self.snap_to_marker(t0), self.snap_to_marker(t1));
                self.selection = Some((a.min(b).clamp(lo, hi), a.max(b).clamp(lo, hi)));
            }
            C::OpenRangeTab(from) => {
                let r = self.range_of(from)?;
                // (what cannot be cut is said now, not in the new tab)
                if let Some(why) = self.cut_refused(r) {
                    return Err(why);
                }
                self.tab_range = Some(r);
                return Ok(Outcome::Ui(crate::command::UiAction::OpenRangeTab));
            }
            C::HideMarker { id, hidden } => {
                if !self.doc_mut()?.markers.edit(id, |m| m.hidden = hidden) {
                    return Err("no such marker".into());
                }
            }
            C::HideMarkers(on) => {
                // (kept in the file as a row's hiding is: to be saved, where there are markers to hide)
                if on != self.markers_hidden
                    && let Some(d) = self.doc.as_mut().filter(|d| !d.markers.is_empty())
                {
                    d.markers.dirty = true;
                }
                self.markers_hidden = on;
            }
            C::ShowMarkers => {
                if self.markers_hidden
                    && let Some(d) = self.doc.as_mut().filter(|d| !d.markers.is_empty())
                {
                    d.markers.dirty = true;
                }
                self.markers_hidden = false;
                let d = self.doc_mut()?;
                let ids: Vec<MarkerId> = d.markers.iter().filter(|m| m.hidden).map(|m| m.id).collect();
                for id in ids {
                    d.markers.edit(id, |m| m.hidden = false);
                }
            }
            C::ExportMarkerRanges { dir } => {
                #[cfg(feature = "native")]
                {
                    let files = self.marker_files();
                    if files.is_empty() {
                        return Err(tr("msg.no_marker_ranges", self.lang).into());
                    }
                    let d = self.doc()?;
                    let dir = std::path::Path::new(&dir);
                    // nothing written over: a name taken is said before any file is made
                    if let Some((name, _)) = files.iter().find(|(n, _)| dir.join(n).exists()) {
                        return Err(format!("{}: {}", dir.join(name).display(), tr("msg.exists", self.lang)));
                    }
                    for (name, (a, b)) in &files {
                        crate::export::write_range(d, *a, *b, &dir.join(name))?;
                    }
                    self.push_delivery(crate::session::Delivery::Note(fill(
                        tr("msg.marker_files", self.lang),
                        &[("n", files.len().to_string())],
                    )));
                }
                #[cfg(not(feature = "native"))]
                {
                    let _ = dir;
                    return Err(tr("msg.native_only", self.lang).into());
                }
            }
            _ => return Err("not a command of ranges".into()),
        }
        Ok(Outcome::None)
    }
}
