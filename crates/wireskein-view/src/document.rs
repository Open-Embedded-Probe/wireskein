//! A recording opened: one part of it in view (its digital lines with their summaries, its analog channels), the
//! parts, gaps and losses of the whole, its markers and notes, and the analysis of the part once a job gives it.
//!
//! Opened from a path (feature `native`), from a file's bytes (the web), from a capture already read, or made up
//! (`synth`). Any of .wireskein, .sr and .vcd (wireskein-io tells them apart by content). The lines are shared with
//! the jobs that read them (summaries, analyze, decode), never copied for them.

use crate::Tick;
use crate::analog::AnalogLine;
use crate::analysis::Analysis;
use crate::digital::{EdgeSource, Lod, PartLine, shift_for};
use crate::job::{AnalysisWork, DecodeWork, Job, JobKind, PartInput, SummaryWork, SynthAnalysisWork};
use crate::markers::{MarkerSet, Note};
use serde_json::{Map, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use wireskein_io::j::J;

/// Level 0 of a summary: this many changes a bucket on average.
pub const PER_BUCKET: u32 = 32;

/// A digital line in view: its changes and its summary (built by a job, drawn as it grows).
pub struct DLine {
    pub name: String,
    pub src: Arc<dyn EdgeSource>,
    pub lod: Arc<RwLock<Lod>>,
}

impl DLine {
    pub fn new(name: &str, src: Arc<dyn EdgeSource>) -> Self {
        let lod = Arc::new(RwLock::new(Lod::new(src.n_ticks(), src.initial(), 0)));
        DLine {
            name: name.into(),
            src,
            lod,
        }
    }
    /// The summary as built so far.
    pub fn lod(&self) -> std::sync::RwLockReadGuard<'_, Lod> {
        self.lod.read().unwrap_or_else(|e| e.into_inner())
    }
}

/// A file given to the user to keep: its name and its bytes.
pub type Given = (String, Arc<Vec<u8>>);

/// Where a recording came from (to open another of its parts).
#[derive(Clone)]
pub enum Source {
    #[cfg(feature = "native")]
    Path(std::path::PathBuf),
    Bytes {
        name: String,
        bytes: Arc<Vec<u8>>,
    },
    Memory(Arc<wireskein_io::Capture>),
    Synth {
        changes: u64,
        lines: usize,
    },
    /// a capture's recording as it grows (`live`), from the capture's source; replaced by the capture's recording
    /// once it is done
    Live {
        source: String,
    },
}

/// A part of the recording (or a run of parts that follow on, read as one).
#[derive(Clone, Debug, PartialEq)]
pub struct PartInfo {
    /// its number in the file (of a run: its first part's)
    pub number: usize,
    /// a run of parts joined: its first and last
    pub run: Option<(usize, usize)>,
    pub ticks: Tick,
    /// where it starts from the first part's tick 0 (a timeline; a segment when known)
    pub tick0: Option<Tick>,
    /// the probe's clock at its tick 0, ns since its boot
    pub start_ns: Option<i64>,
    /// this computer's clock at its tick 0, ns since 1970, of a device that has none of its own
    pub start_unix_ns: Option<i64>,
    pub trigger_tick: Option<Tick>,
}

/// Data lost while capturing (wireskein-format §3.4): a recording with one is a failure.
#[derive(Clone, Debug, PartialEq)]
pub struct Loss {
    /// after which part (-1: before the first)
    pub after_part: i64,
    /// how long, when known
    pub ticks: Option<Tick>,
    pub reason: String,
    /// the capture stopped there
    pub stopped: bool,
}

static GENERATION: AtomicU64 = AtomicU64::new(1);

/// A new opening's number (`Document::generation`).
pub(crate) fn next_generation() -> u64 {
    GENERATION.fetch_add(1, Ordering::Relaxed)
}

/// A recording opened.
pub struct Document {
    pub title: String,
    pub source: Source,
    pub kind: Option<wireskein_io::Kind>,
    /// ticks a second, exact (numerator, denominator)
    pub tick_hz_exact: (i64, i64),
    pub tick_hz: f64,
    /// "timeline" (one acquisition cut by gaps) or "segments" (separate acquisitions)
    pub layout: String,
    pub complete: bool,
    pub losses: Vec<Loss>,
    pub parts: Vec<PartInfo>,
    /// the part in view: an index of `parts`
    pub part: usize,
    pub n_ticks: Tick,
    pub lines: Vec<DLine>,
    /// the part's lines as wireskein-io reads them (what analyze and decode read; empty when made up)
    pub io_lines: Arc<Vec<wireskein_io::Line>>,
    pub analog: Vec<AnalogLine>,
    /// the capture's and the part's meta together
    pub meta: Map<String, Value>,
    pub markers: MarkerSet,
    /// the callouts over the waves (`view/callouts.json`, wireskein-format §5.10): written with the markers, a
    /// change unsaved as a marker's is (`markers.dirty`)
    pub callouts: crate::callouts::CalloutSet,
    pub notes: Vec<Note>,
    pub analysis: Option<Analysis>,
    pub total_edges: u64,
    /// unique to this opening (jobs made for it tell it apart from a later one)
    pub generation: u64,
    /// the recordings of the devices captured with it, shown under it (`beside`)
    pub beside: Vec<crate::compare::Reference>,
    /// the tick of the recording it was cut from where it begins (0: not cut)
    pub(crate) cut_at: Tick,
    /// how many times its math or derived lines were made again (`lines_id`)
    pub(crate) remade: u64,
    /// the channel layout kept in the file (`view/layout.json`, wireskein-format §5.5), as the viewer wrote it
    pub view_layout: Option<Value>,
    /// the capture's id (`capture.json`'s `id`): how another file's alignment names it (§5.1.1)
    pub capture_id: Option<String>,
    /// the file's `attach/alignment.json` (its `files`: alignments to other recordings, §5.1.1)
    pub alignment: Option<Value>,
    /// where the frontend fetched the recording's bytes (the web served by `wireskein gui`: its URL), so that a save
    /// goes back there (`Outcome::File`'s `origin`); None: a file chosen or dropped, or not from bytes
    pub origin: Option<String>,
    /// notes added and in no file yet: to a recording held in memory (`add_note_held`) and not given back
    /// (`save_markers_bytes`), a capture's, one opened from another format's file
    pub notes_dirty: bool,
    /// the measurements' setup (limits, levels, buses, items of one's own) or the hints changed by the user and not
    /// written back (`view_measures`, `view_hints`); not what an opened recording took over from the one before
    pub settings_dirty: bool,
    /// the file on a disk as it was read or last written here (feature `native`, `Source::Path`): a save that
    /// rewrites it asks first when it is not so any more (`disk_changed`: another tool wrote it since); None: not
    /// known (no check)
    pub disk: Option<DiskStamp>,
    /// what the last save into the bytes (`save_markers_bytes`) took as given back: changed markers, added notes,
    /// changed settings (`unkeep` puts them back when the frontend could not keep the file)
    pub given: (bool, bool, bool),
    /// the hints kept in the file (`view/hints.json`'s: an analyze hints object, wireskein-format §5.6), and the
    /// ones written with the markers at the next save (the session keeps them here as they change)
    pub view_hints: Option<Value>,
    /// the pass conditions kept in the file (`view/conditions.json`, wireskein-format §5.12: what the capture's form
    /// asked the result to meet), judged in the summary's verdict; written with the markers
    pub view_conditions: Option<crate::plan::Conditions>,
    /// the measurements' quantities shown and limits kept in the file (`view/measures.json`'s, wireskein-format §5.7:
    /// `limits::MeasureSetup` as JSON), and the ones written with the markers at the next save
    pub view_measures: Option<Value>,
    /// the mask the persistence's sweeps are tested against kept in the file (`view/mask.json`'s `mask`,
    /// wireskein-format §5.11: `mask::MaskFile`), and then the session's as it changes; written with the markers
    pub view_mask: Option<Value>,
    /// the ranges analyzed alone kept in the file (`view/analysis.json`'s `ranges`, wireskein-format §5.9: `[{"part",
    /// "t", "end"}]`, every part's), and the ones written with the markers at the next save (the session keeps this
    /// part's here as it changes: `set_analysis_range`)
    pub view_analysis: Option<Value>,
    /// the capture's losses as its file gives them (`capture.json`'s `lost`, §3.4: the analysis document's)
    pub lost_doc: Vec<Value>,
    /// the entries a recording held in memory (`Source::Memory`) carries besides its capture, its markers and its
    /// view's entries - a cut's annotation rows, notes and attachments (`export::carried_range`), the notes added -
    /// written with it when it is saved; of a file that is no WireSkein file (.sr, .vcd, .csv), which holds none, the
    /// notes added
    pub carried: Vec<(String, Vec<u8>)>,
    /// a test run's verdicts kept in the file (`verify/verdicts.json`, wireskein-format §5.8: `wireskein verify
    /// --mark`), of every part: shown as the run's sections when no run is open
    pub verdicts: Vec<crate::run::RunSection>,
    /// the digital lines made from analog ones (`derived`), on the samples as they are (`Derived::raw`): `lines`
    /// (and `io_lines`, of a recording read) end with them, in this order
    pub derived: Vec<crate::derived::Derived>,
    /// the analog lines made by an expression (`math`), on the samples as they are (`Math::raw`): `analog` ends
    /// with them, in this order
    pub math: Vec<crate::math::Math>,
    /// the ticks analyze and decode read alone (the lines' changes outside left out; `cut_lines`), None: all of
    /// the part (the session's `Command::AnalyzeRange`)
    pub analysis_range: Option<(Tick, Tick)>,
    /// the ticks shown of the part, a view narrowed (`Command::Narrow`; None: all of it): the recording is as it
    /// is, the views, the overview, the tools' "whole" and the analysis keep to this range (`range`). Kept with
    /// the recording as an element of `view/analysis.json`'s `ranges` with `"shown": true` (wireskein-format §5.9)
    pub shown: Option<(Tick, Tick)>,
    /// from the first change of any of its own digital lines to the last (`find_active`), once looked for; None:
    /// no change at all (or not looked for)
    pub active: Option<(Tick, Tick)>,
}

/// A file's size and modification time: how a file read is told from the same file written by another tool since
/// (a write in place changes its time, and nearly always its size; a file put in its place by a rename has its
/// own time). A content hash would read the whole recording (up to gigabytes) at every opening and save.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DiskStamp {
    pub size: u64,
    /// nanoseconds since 1970 (as the file system keeps them)
    pub mtime_ns: i128,
}

impl DiskStamp {
    /// The file's stamp now (None: it cannot be read).
    #[cfg(feature = "native")]
    pub fn of(path: &std::path::Path) -> Option<DiskStamp> {
        let m = std::fs::metadata(path).ok()?;
        let t = m.modified().ok()?;
        let mtime_ns = match t.duration_since(std::time::UNIX_EPOCH) {
            Ok(d) => d.as_nanos() as i128,
            Err(e) => -(e.duration().as_nanos() as i128),
        };
        Some(DiskStamp {
            size: m.len(),
            mtime_ns,
        })
    }
}

fn loss_of(v: &Value) -> Loss {
    Loss {
        after_part: v["after_part"].as_i64().unwrap_or(-1),
        ticks: v["ticks"].as_i64(),
        reason: v["reason"].as_str().unwrap_or("").into(),
        stopped: v["stopped"].as_bool().unwrap_or(false),
    }
}

/// Why recording `name` did not open, for the user: in their words where the file is none WireSkein reads, else what
/// is wrong in it (`error`, as its reader said it).
pub fn unread(name: &str, why: Option<wireskein_io::NotRead>, error: &str, lang: crate::text::Lang) -> String {
    use wireskein_io::NotRead;
    let key = match why {
        Some(NotRead::Missing) => "file.missing",
        Some(NotRead::Forbidden) => "file.forbidden",
        Some(NotRead::Empty) => "file.empty",
        Some(NotRead::Cut) => "file.cut",
        Some(NotRead::Table) => "file.table",
        Some(NotRead::Other) => "file.other",
        Some(NotRead::Directory | NotRead::Disk(_)) | None => "",
    };
    let why = match key {
        "" => error.to_string(),
        k => crate::text::tr(k, lang).to_string(),
    };
    crate::plan::fill(
        crate::text::tr("file.unread", lang),
        &[("name", name.to_string()), ("why", why)],
    )
}

impl Document {
    /// A part (an index of the capture's parts as read) of a capture already read; its markers and notes given.
    pub fn from_capture(
        cap: wireskein_io::Capture,
        title: &str,
        source: Source,
        part: usize,
        markers: &[J],
        notes: &[J],
    ) -> Result<Document, String> {
        let parts: Vec<PartInfo> = cap
            .parts
            .iter()
            .map(|p| PartInfo {
                number: p.part,
                run: p.parts,
                ticks: p.ticks,
                tick0: p.tick0,
                start_ns: p.meta.get("start_ns").and_then(|v| v.as_i64()),
                start_unix_ns: p.meta.get("start_unix_ns").and_then(|v| v.as_i64()),
                trigger_tick: p.meta.get("trigger_tick").and_then(|v| v.as_i64()),
            })
            .collect();
        let n_parts = cap.parts.len();
        let tick_hz = cap.rate();
        let mut p = cap
            .parts
            .into_iter()
            .nth(part)
            .ok_or_else(|| wireskein_io::no_part(part, n_parts))?;
        let n = p.ticks;
        let io_lines = Arc::new(std::mem::take(&mut p.lines));
        let mut lines = vec![];
        let mut total = 0;
        for (i, l) in io_lines.iter().enumerate() {
            total += l.edges.len() as u64;
            let src = PartLine {
                lines: io_lines.clone(),
                index: i,
                n_ticks: n,
            };
            lines.push(DLine::new(&l.name, Arc::new(src)));
        }
        let mut analog = vec![];
        for a in &p.analog {
            let volts = a.volts();
            let v64 = volts.as_ref().unwrap_or(&a.values);
            let vals: Vec<f32> = v64.iter().map(|&v| v as f32).collect();
            let rate = a.rate_hz.0 as f64 / a.rate_hz.1 as f64;
            let t0 = a.t0_ticks.0 as f64 / a.t0_ticks.1 as f64;
            let ints = match (a.encoding.as_str(), a.zero, a.scale_nv, &volts) {
                ("analog-f32", ..) | (_, _, _, None) => None,
                (_, Some(z), Some(s), Some(_)) => Some((&a.values[..], z, s)),
                _ => None,
            };
            let exact = crate::analog::Exact::of(a.rate_hz, a.t0_ticks, v64, &vals, ints);
            let mut line = AnalogLine::new(&a.name, &a.unit, t0, tick_hz / rate, vals);
            line.exact = Some(exact);
            analog.push(line);
        }
        let number = parts[part].number;
        // the capture's meta under the part's own, as a file's reader gives a part (a capture taken here comes with
        // its meta at the capture's level only)
        let mut meta = cap.meta;
        meta.extend(std::mem::take(&mut p.meta));
        let capture_id = cap.id.clone();
        Ok(Document {
            view_layout: None,
            view_hints: None,
            view_conditions: None,
            view_measures: None,
            view_mask: None,
            view_analysis: None,
            callouts: Default::default(),
            lost_doc: cap.lost.clone(),
            capture_id,
            alignment: None,
            origin: None,
            notes_dirty: false,
            settings_dirty: false,
            carried: vec![],
            verdicts: vec![],
            derived: vec![],
            math: vec![],
            analysis_range: None,
            shown: None,
            active: None,
            disk: None,
            given: (false, false, false),
            title: title.into(),
            source,
            kind: Some(cap.kind),
            tick_hz_exact: cap.tick_hz,
            tick_hz,
            layout: cap.layout,
            complete: cap.complete,
            losses: cap.lost.iter().map(loss_of).collect(),
            parts,
            part,
            n_ticks: n,
            lines,
            io_lines,
            analog,
            meta,
            markers: MarkerSet::from_file(markers, number),
            notes: notes.iter().map(Note::from_j).collect(),
            analysis: None,
            total_edges: total,
            generation: GENERATION.fetch_add(1, Ordering::Relaxed),
            beside: vec![],
            cut_at: 0,
            remade: 0,
        })
    }

    /// A recording's bytes (any of .wireskein, .sr, .vcd): part `part`, the markers and notes it carries.
    pub fn from_bytes(name: &str, bytes: Arc<Vec<u8>>, part: usize) -> Result<Document, String> {
        let cap = wireskein_io::read_bytes(&bytes)?;
        let (mut markers, mut notes) = (vec![], vec![]);
        if cap.kind == wireskein_io::Kind::WireSkein {
            if let Ok(m) = wireskein_io::wsk::entry(&bytes, wireskein_io::markers::MARKERS) {
                let doc = J::parse(&String::from_utf8_lossy(&m))?;
                markers = doc.get("markers").list().to_vec();
            }
            let mut names: Vec<String> = wireskein_io::wsk::names(&bytes)?
                .into_iter()
                .filter(|n| n.starts_with("notes/"))
                .collect();
            names.sort();
            for n in names {
                if let Ok(d) = wireskein_io::wsk::entry(&bytes, &n) {
                    notes.push(J::parse(&String::from_utf8_lossy(&d))?);
                }
            }
        }
        let (mut view_layout, mut alignment, mut view_hints) = (None, None, None);
        let (mut view_measures, mut view_analysis, mut view_mask) = (None, None, None);
        let mut callouts: Option<Vec<J>> = None;
        let mut verdicts = vec![];
        let mut view_conditions = None;
        if cap.kind == wireskein_io::Kind::WireSkein {
            verdicts = wireskein_io::wsk::entry(&bytes, wireskein_io::markers::VERDICTS)
                .map(|d| crate::run::verdicts_of(&d))
                .unwrap_or_default();
            view_layout = wireskein_io::wsk::entry(&bytes, wireskein_io::markers::VIEW_LAYOUT)
                .ok()
                .and_then(|d| layout_value(&d));
            view_hints = wireskein_io::wsk::entry(&bytes, wireskein_io::markers::VIEW_HINTS)
                .ok()
                .and_then(|d| hints_value(&d));
            view_conditions = wireskein_io::wsk::entry(&bytes, crate::plan::CONDITIONS_ENTRY)
                .ok()
                .and_then(|d| crate::plan::Conditions::of_bytes(&d));
            view_measures = wireskein_io::wsk::entry(&bytes, wireskein_io::markers::VIEW_MEASURES)
                .ok()
                .and_then(|d| measures_value(&d));
            view_analysis = wireskein_io::wsk::entry(&bytes, wireskein_io::markers::VIEW_ANALYSIS)
                .ok()
                .and_then(|d| analysis_value(&d));
            callouts = wireskein_io::wsk::entry(&bytes, wireskein_io::markers::VIEW_CALLOUTS)
                .ok()
                .and_then(|d| wireskein_io::markers::view_callouts_of(&d));
            view_mask = wireskein_io::wsk::entry(&bytes, wireskein_io::markers::VIEW_MASK)
                .ok()
                .and_then(|d| mask_value(&d));
            alignment = wireskein_io::wsk::entry(&bytes, wireskein_io::markers::ALIGNMENT)
                .ok()
                .and_then(|d| serde_json::from_slice(&d).ok());
        }
        let source = Source::Bytes {
            name: name.into(),
            bytes,
        };
        let mut d = Document::from_capture(cap, name, source, part, &markers, &notes)?;
        d.view_layout = view_layout;
        d.view_hints = view_hints;
        d.view_conditions = view_conditions;
        d.view_measures = view_measures;
        d.view_mask = view_mask;
        d.keep_analysis(view_analysis);
        d.keep_callouts(callouts);
        d.alignment = alignment;
        d.verdicts = verdicts;
        Ok(d)
    }

    /// Whether the file on a disk is not as it was read or last written here (another tool wrote it since: a note
    /// added, a capture written over it), or is gone. False when not a file on a disk or its stamp is not known.
    #[cfg(feature = "native")]
    pub fn disk_changed(&self) -> bool {
        match (&self.source, self.disk) {
            (Source::Path(p), Some(s)) => DiskStamp::of(p) != Some(s),
            _ => false,
        }
    }

    /// What the last save into the bytes took as given back (`given`) is unsaved again: the frontend could not keep
    /// the file (the server refused it: the file changed on its disk). Markers stand for a save of nothing changed
    /// (the layout only), so that it is still asked about.
    pub fn unkeep(&mut self) {
        let (markers, notes, settings) = self.given;
        self.markers.dirty |= markers || !(notes || settings);
        self.notes_dirty |= notes;
        self.settings_dirty |= settings;
        self.given = (false, false, false);
    }

    /// The file last given back is kept at a place of its own (`origin`), under `name` there: a save goes there from
    /// now on.
    pub fn placed(&mut self, origin: String, name: Option<String>) {
        self.origin = Some(origin);
        self.given = (false, false, false);
        if let (Some(n), Source::Bytes { name, .. }) = (name.filter(|n| !n.is_empty()), &mut self.source) {
            *name = n.clone();
            self.title = n;
        }
    }

    /// A recording on a disk: part `part`, its markers and notes.
    #[cfg(feature = "native")]
    pub fn open_path(path: &std::path::Path, part: usize) -> Result<Document, String> {
        // the file's stamp before it is read: a change while it is read is a change too
        let disk = DiskStamp::of(path);
        let cap = wireskein_io::read(path)?;
        let (mut markers, mut notes) = (vec![], vec![]);
        let (mut view_layout, mut alignment, mut view_hints) = (None, None, None);
        let (mut view_measures, mut view_analysis, mut view_mask) = (None, None, None);
        let mut callouts: Option<Vec<J>> = None;
        let mut verdicts = vec![];
        let mut view_conditions = None;
        if cap.kind == wireskein_io::Kind::WireSkein {
            markers = wireskein_io::markers::markers(path)?;
            notes = wireskein_io::attach::notes(path)?;
            // (these alone: the lines, however long, are read already)
            let kept = [
                wireskein_io::markers::VIEW_LAYOUT,
                wireskein_io::markers::VIEW_HINTS,
                crate::plan::CONDITIONS_ENTRY,
                wireskein_io::markers::VIEW_MEASURES,
                wireskein_io::markers::VIEW_ANALYSIS,
                wireskein_io::markers::VIEW_CALLOUTS,
                wireskein_io::markers::VIEW_MASK,
                wireskein_io::markers::ALIGNMENT,
                wireskein_io::markers::VERDICTS,
            ];
            for (name, data) in wireskein_io::markers::entries_where(path, |n| kept.contains(&n))? {
                if name == wireskein_io::markers::VIEW_LAYOUT {
                    view_layout = layout_value(&data);
                } else if name == wireskein_io::markers::VIEW_HINTS {
                    view_hints = hints_value(&data);
                } else if name == crate::plan::CONDITIONS_ENTRY {
                    view_conditions = crate::plan::Conditions::of_bytes(&data);
                } else if name == wireskein_io::markers::VIEW_MEASURES {
                    view_measures = measures_value(&data);
                } else if name == wireskein_io::markers::VIEW_ANALYSIS {
                    view_analysis = analysis_value(&data);
                } else if name == wireskein_io::markers::VIEW_CALLOUTS {
                    callouts = wireskein_io::markers::view_callouts_of(&data);
                } else if name == wireskein_io::markers::VIEW_MASK {
                    view_mask = mask_value(&data);
                } else if name == wireskein_io::markers::ALIGNMENT {
                    alignment = serde_json::from_slice(&data).ok();
                } else if name == wireskein_io::markers::VERDICTS {
                    verdicts = crate::run::verdicts_of(&data);
                }
            }
        }
        let title = path
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        let mut d = Document::from_capture(cap, &title, Source::Path(path.to_path_buf()), part, &markers, &notes)?;
        d.view_layout = view_layout;
        d.view_hints = view_hints;
        d.view_conditions = view_conditions;
        d.view_measures = view_measures;
        d.view_mask = view_mask;
        d.keep_analysis(view_analysis);
        d.keep_callouts(callouts);
        d.alignment = alignment;
        d.verdicts = verdicts;
        d.disk = disk;
        Ok(d)
    }

    /// Whether `other` was opened from the same file as this one (another part of it, or it again).
    pub fn same_file(&self, other: &Document) -> bool {
        match (&self.source, &other.source) {
            #[cfg(feature = "native")]
            (Source::Path(a), Source::Path(b)) => a == b,
            (Source::Bytes { name: a, .. }, Source::Bytes { name: b, .. }) => a == b,
            (Source::Memory(a), Source::Memory(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }

    /// A made-up recording: `changes` changes over `n_lines` lines (made on the fly, only their summaries in
    /// memory) and an analog channel.
    pub fn synth(changes: u64, n_lines: usize) -> Document {
        let (n, ls) = crate::synth::synth_lines(changes, n_lines.max(1));
        let lines: Vec<DLine> = ls
            .into_iter()
            .enumerate()
            .map(|(i, l)| DLine::new(&format!("D{i}"), Arc::new(l)))
            .collect();
        let n_s = 4_000_000usize.min((n / 8).max(16) as usize);
        let dt = n as f64 / n_s as f64;
        let analog = vec![AnalogLine::new("A0", "V", 0.0, dt, crate::synth::synth_analog(n_s))];
        Document {
            title: format!("synth {changes:.0e}"),
            source: Source::Synth {
                changes,
                lines: n_lines,
            },
            kind: None,
            tick_hz_exact: (1_000_000_000, 1),
            tick_hz: 1e9,
            layout: "timeline".into(),
            complete: true,
            losses: vec![],
            parts: vec![PartInfo {
                number: 0,
                run: None,
                ticks: n,
                tick0: Some(0),
                start_ns: None,
                start_unix_ns: None,
                trigger_tick: None,
            }],
            part: 0,
            n_ticks: n,
            lines,
            io_lines: Arc::new(vec![]),
            analog,
            meta: Map::new(),
            markers: MarkerSet::default(),
            notes: vec![],
            analysis: None,
            total_edges: changes,
            generation: GENERATION.fetch_add(1, Ordering::Relaxed),
            beside: vec![],
            cut_at: 0,
            remade: 0,
            view_layout: None,
            view_hints: None,
            view_conditions: None,
            view_measures: None,
            view_mask: None,
            view_analysis: None,
            callouts: Default::default(),
            lost_doc: vec![],
            capture_id: None,
            alignment: None,
            origin: None,
            notes_dirty: false,
            settings_dirty: false,
            carried: vec![],
            verdicts: vec![],
            derived: vec![],
            math: vec![],
            analysis_range: None,
            shown: None,
            active: None,
            disk: None,
            given: (false, false, false),
        }
    }

    /// About how many bytes its changes and samples take in memory (what the undo of a cut holds on to).
    pub fn bytes_held(&self) -> usize {
        let kept = match &self.source {
            Source::Memory(cap) => (cap.parts.iter())
                .map(|p| {
                    p.lines.iter().map(|l| l.edges.len()).sum::<usize>()
                        + p.analog.iter().map(|a| a.values.len()).sum::<usize>()
                })
                .sum::<usize>(),
            Source::Bytes { bytes, .. } => bytes.len() / 8,
            _ => 0,
        };
        let read = self.io_lines.iter().map(|l| l.edges.len()).sum::<usize>();
        8 * (kept + read) + 4 * self.analog.iter().map(|a| a.values.len()).sum::<usize>()
    }

    /// Another part of the same recording, opened from where this one came from.
    pub fn reopen(&self, part: usize) -> Result<Document, String> {
        match &self.source {
            #[cfg(feature = "native")]
            Source::Path(p) => {
                let mut d = Document::open_path(p, part)?;
                self.hand_notes(&mut d);
                Ok(d)
            }
            Source::Bytes { name, bytes } => {
                // its notes and markers as the bytes hold them; where it came from kept (a save goes back there)
                let mut d = Document::from_bytes(name, bytes.clone(), part)?;
                d.origin = self.origin.clone();
                d.notes_dirty = self.notes_dirty;
                self.hand_notes(&mut d);
                Ok(d)
            }
            Source::Memory(cap) => {
                let file = self.markers.to_file(Some(self.part_number()));
                let notes: Vec<J> = self.notes.iter().map(|n| n.raw.clone()).collect();
                let mut d =
                    Document::from_capture((**cap).clone(), &self.title, self.source.clone(), part, &file, &notes)?;
                d.carried = self.carried.clone();
                d.view_hints = self.view_hints.clone();
                d.view_conditions = self.view_conditions;
                d.view_measures = self.view_measures.clone();
                d.view_mask = self.view_mask.clone();
                d.keep_analysis(self.view_analysis.clone());
                d.keep_callouts(Some(self.callouts.to_file(Some(self.part_number()))));
                d.verdicts = self.verdicts.clone();
                Ok(d)
            }
            Source::Live { .. } => Err("a capture still running: its parts come when it is done".into()),
            Source::Synth { changes, lines } => {
                if part == 0 {
                    Ok(Document::synth(*changes, *lines))
                } else {
                    Err(wireskein_io::no_part(part, 1))
                }
            }
        }
    }

    /// Whether it comes from a WireSkein file, which holds its markers, notes and layout. Another format's (.sr,
    /// .vcd, .csv) cannot: they are kept here until a save makes a WireSkein file of it, and the file it came from
    /// stays as it is.
    pub fn in_wireskein(&self) -> bool {
        match &self.source {
            #[cfg(feature = "native")]
            Source::Path(_) => self.kind == Some(wireskein_io::Kind::WireSkein),
            Source::Bytes { .. } => self.kind == Some(wireskein_io::Kind::WireSkein),
            _ => false,
        }
    }

    /// Whether it comes from a file's bytes held in memory (the web, which has no disk).
    pub fn held_as_bytes(&self) -> bool {
        matches!(self.source, Source::Bytes { .. })
    }

    /// Whether a save makes a file of its own, at a path to be given (`save_as`): a capture held in memory, or a file
    /// on a disk of another format. (Of bytes, the file made is given to the user.)
    pub fn saved_as_new(&self) -> bool {
        match &self.source {
            Source::Memory(_) => true,
            #[cfg(feature = "native")]
            Source::Path(_) => !self.in_wireskein(),
            _ => false,
        }
    }

    /// The notes kept here (its file cannot hold them) handed to another part of it.
    fn hand_notes(&self, d: &mut Document) {
        if !self.in_wireskein() {
            d.carried = self.carried.clone();
            d.notes = self.notes.clone();
            d.notes_dirty = self.notes_dirty;
        }
    }

    /// A recording held in memory as a WireSkein file's bytes, its lines alone: for an engine apart from the session
    /// to open (None: another kind of source, or it cannot be written).
    pub fn memory_bytes(&self) -> Option<Vec<u8>> {
        let Source::Memory(cap) = &self.source else { return None };
        let mut out = std::io::Cursor::new(vec![]);
        wireskein_io::write::write_wireskein_to(&mut out, cap, &[]).ok()?;
        Some(out.into_inner())
    }

    /// The entries the recording carries besides its capture, as its source holds them (a WireSkein file's or bytes':
    /// markers, notes, annotation rows, attachments, view entries, as `convert` carries them; a recording held in
    /// memory: what it was given, `carried`); none for another.
    pub fn extras(&self) -> Result<Vec<(String, Vec<u8>)>, String> {
        match &self.source {
            #[cfg(feature = "native")]
            Source::Path(p) if self.in_wireskein() => wireskein_io::markers::extras(p),
            Source::Bytes { bytes, .. } if self.in_wireskein() => wireskein_io::markers::extras_bytes(bytes),
            _ => Ok(self.carried.clone()),
        }
    }

    /// The part in view.
    pub fn part_info(&self) -> &PartInfo {
        &self.parts[self.part]
    }
    /// Its number in the file.
    pub fn part_number(&self) -> usize {
        self.parts[self.part].number
    }
    /// The index in `parts` of the part numbered `number` in the file (or of the run of parts joined that holds it).
    pub fn part_of_number(&self, number: usize) -> Option<usize> {
        self.parts
            .iter()
            .position(|p| p.number == number || p.run.is_some_and(|(a, b)| (a..=b).contains(&number)))
    }
    /// A line's index by its name.
    pub fn line_index(&self, name: &str) -> Option<usize> {
        self.lines.iter().position(|l| l.name == name)
    }
    /// The wall clock at the part's tick 0, ns since 1970-01-01 UTC: from a reading of `meta.probe.clock` (`before`
    /// or `after`, the nearer to the part's start) that has the host's `unix_ns` beside the probe's `uptime_ns`,
    /// as unix_ns + (start_ns − uptime_ns), the probe's ns turned into the host's by `rate_ppm` when given
    /// (wireskein-format §3.3); of a device without a clock, the time written for it (`start_unix_ns`). None without
    /// either.
    pub fn wall_ns(&self) -> Option<i64> {
        if let Some(ns) = self.part_info().start_unix_ns {
            return Some(ns);
        }
        let start = self.part_info().start_ns?;
        let clock = self.meta.get("probe")?.get("clock")?;
        let reading = ["before", "after"]
            .iter()
            .filter_map(|k| {
                let r = clock.get(*k)?;
                Some((r.get("unix_ns")?.as_i64()?, r.get("uptime_ns")?.as_i64()?))
            })
            .min_by_key(|&(_, up)| (start - up).unsigned_abs())?;
        let ppm = clock.get("rate_ppm").and_then(|v| v.as_f64()).unwrap_or(0.0);
        let probe_ns = (start - reading.1) as f64;
        Some(reading.0 + (probe_ns / (1.0 + ppm * 1e-6)).round() as i64)
    }

    /// Whether the recording is a failure (data lost while capturing).
    pub fn failed(&self) -> bool {
        !self.complete || !self.losses.is_empty()
    }
    /// The summaries built so far, of all lines: 0 to 1.
    pub fn summary_progress(&self) -> f64 {
        if self.lines.is_empty() || self.n_ticks == 0 {
            return 1.0;
        }
        let built: f64 = self.lines.iter().map(|l| l.lod().built_until as f64).sum();
        built / (self.lines.len() as f64 * self.n_ticks as f64)
    }

    /// The jobs that build every line's summary.
    pub fn summary_jobs(&self) -> Vec<Job> {
        self.summary_jobs_from(0)
    }

    /// The jobs that build the summaries of the lines from `first` on (the derived ones made again).
    pub fn summary_jobs_from(&self, first: usize) -> Vec<Job> {
        self.lines
            .iter()
            .enumerate()
            .skip(first)
            .map(|(i, l)| {
                let s0 = shift_for(l.src.n_ticks(), l.src.approx_edges(), PER_BUCKET);
                let work = SummaryWork::new(i, l.src.clone(), l.lod.clone(), s0);
                Job::new(JobKind::Summary, &l.name, self.generation, Box::new(work))
            })
            .collect()
    }

    fn part_input(&self) -> PartInput {
        self.part_input_for(&self.derived, &[], self.read_range())
    }

    /// What analyze and decode read with these derived lines (on the samples as they are) and over this range
    /// only (the lines' changes outside it left out, their levels held: `cut_lines`).
    /// `extra`: analog lines the part has not (the math lines a request carries, made where it runs) that the
    /// derived lines may be made from.
    fn part_input_for(
        &self,
        derived: &[crate::derived::Derived],
        extra: &[AnalogLine],
        range: Option<(Tick, Tick)>,
    ) -> PartInput {
        let mut lines = if *derived == self.derived[..] {
            self.io_lines.clone()
        } else {
            let own = self.io_lines.len().saturating_sub(self.derived.len());
            let mut ls = self.io_lines[..own].to_vec();
            ls.extend(self.made_lines(derived, extra).into_iter().map(|(_, l)| l));
            Arc::new(ls)
        };
        // (of the whole part: a range's lines keep their levels)
        let own = lines.len().saturating_sub(derived.len());
        let mut volts = wireskein_analysis::volts::Volts::default();
        for (d, l) in derived.iter().zip(&lines[own..]) {
            let mut all = extra.iter().chain(&self.analog);
            if let Some(a) = all.find(|a| a.name == d.from).filter(|a| a.unit == "V") {
                let (facts, hums) = crate::derived::volts_of(a, l, self.tick_hz);
                volts.lines.extend(facts.map(|f| (d.name.clone(), f)));
                volts.hums.extend(hums);
            }
        }
        volts.dips = self.analog.iter().flat_map(crate::derived::dips_of).collect();
        let seen = |at: (Tick, Tick)| range.is_none_or(|(a, b)| at.1 > a && at.0 < b);
        volts.dips.retain(|d| seen(d.at));
        volts.hums.retain(|h| seen(h.at));
        volts.dips.sort_by_key(|d| d.at);
        volts.hums.sort_by_key(|h| h.at);
        if let Some((a, b)) = range {
            lines = Arc::new(cut_lines(&lines, a, b));
        }
        PartInput {
            lines,
            tick_hz: self.tick_hz,
            n_ticks: self.n_ticks,
            part: self.part_number(),
            meta: self.meta.clone(),
            derived: derived.to_vec(),
            volts: Arc::new(volts),
            math: self.math.clone(),
            range,
        }
    }

    /// The recording's own lines: how many (`lines` has the derived ones after them).
    pub fn n_own_lines(&self) -> usize {
        self.lines.len() - self.derived.len()
    }

    /// The ranges kept in the file (`view/analysis.json`'s): kept, this part's analyzed alone, and this part's
    /// shown (the element with `"shown": true`).
    pub fn keep_analysis(&mut self, ranges: Option<Value>) {
        let part = self.part_number() as i64;
        let n = self.n_ticks;
        let of = |shown: bool| {
            ranges.as_ref().and_then(|v| v.as_array()).and_then(|rs| {
                rs.iter()
                    .filter(|r| r.get("part").and_then(|p| p.as_i64()).unwrap_or(0) == part)
                    .filter(|r| (r.get("shown").and_then(|s| s.as_bool()) == Some(true)) == shown)
                    .find_map(|r| {
                        let (a, b) = (r.get("t")?.as_i64()?, r.get("end")?.as_i64()?);
                        let (a, b) = (a.min(b).clamp(0, n), a.max(b).clamp(0, n));
                        (b > a).then_some((a, b))
                    })
            })
        };
        self.analysis_range = of(false);
        // (all of the part is not a narrowed view)
        self.shown = of(true).filter(|&r| r != (0, n));
        self.view_analysis = ranges;
    }

    /// The ticks analyze and decode read: the range analyzed alone, else the range shown, else (None) all.
    pub fn read_range(&self) -> Option<(Tick, Tick)> {
        self.analysis_range.or(self.shown)
    }

    /// The ticks looked at: the range shown, else all of the part.
    pub fn bounds(&self) -> (Tick, Tick) {
        self.shown.unwrap_or((0, self.n_ticks))
    }

    /// From the first change of any of the recording's own digital lines to the last: the active part (None: no
    /// change at all). A few reads a line (the first change, then the last by halving), not a pass over them.
    pub fn find_active(&self) -> Option<(Tick, Tick)> {
        let n = self.n_ticks;
        let mut out: Option<(Tick, Tick)> = None;
        let mut buf = vec![];
        for l in &self.lines[..self.n_own_lines()] {
            buf.clear();
            l.src.edges_in(0, n, 1, &mut buf);
            let Some(&first) = buf.first() else { continue };
            // the last change: the greatest t with a change in [t, n)
            let (mut lo, mut hi) = (first, n);
            while hi - lo > 1 {
                let mid = lo + (hi - lo) / 2;
                buf.clear();
                l.src.edges_in(mid, n, 1, &mut buf);
                match buf.first() {
                    Some(&e) => lo = e.max(mid),
                    None => hi = mid,
                }
            }
            out = Some(match out {
                Some((a, b)) => (a.min(first), b.max(lo)),
                None => (first, lo),
            });
        }
        out
    }

    /// The callouts kept in the file (`view/callouts.json`'s entries, every part's; None: the file has none):
    /// this part's to show and edit, the others' carried.
    pub fn keep_callouts(&mut self, entries: Option<Vec<J>>) {
        self.callouts = match entries {
            Some(e) => crate::callouts::CalloutSet::from_file(&e, self.part_number()),
            None => Default::default(),
        };
    }

    /// This part's range analyzed alone set (None: all of it, or of the range shown), kept with the recording
    /// (`view/analysis.json`, written with the markers): the other parts' as they were.
    pub fn set_analysis_range(&mut self, range: Option<(Tick, Tick)>) {
        self.analysis_range = range;
        self.write_ranges();
    }

    /// This part's range shown set (None: all of it), kept with the recording as the range analyzed alone is.
    pub fn set_shown(&mut self, range: Option<(Tick, Tick)>) {
        self.shown = range.filter(|&r| r != (0, self.n_ticks));
        self.write_ranges();
    }

    /// `view_analysis` with this part's ranges as they are now: the one analyzed alone first, then the one shown
    /// (a reader that does not know `shown` takes the part's first as the range to analyze: the same either way).
    fn write_ranges(&mut self) {
        let part = self.part_number() as i64;
        let mut rs: Vec<Value> = self
            .view_analysis
            .as_ref()
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default();
        rs.retain(|r| r.get("part").and_then(|p| p.as_i64()).unwrap_or(0) != part);
        if let Some((a, b)) = self.analysis_range {
            rs.push(serde_json::json!({"part": part, "t": a, "end": b}));
        }
        if let Some((a, b)) = self.shown {
            rs.push(serde_json::json!({"part": part, "t": a, "end": b, "shown": true}));
        }
        if self.view_analysis.is_some() || !rs.is_empty() {
            self.view_analysis = Some(Value::Array(rs));
        }
    }

    /// The recording's own analog lines: how many (`analog` has the math ones after them).
    pub fn n_own_analog(&self) -> usize {
        self.analog.len() - self.math.len()
    }

    /// The lines these definitions make (those whose analog line the part has, or `extra`), with their
    /// definitions.
    fn made_lines(
        &self,
        derived: &[crate::derived::Derived],
        extra: &[AnalogLine],
    ) -> Vec<(crate::derived::Derived, wireskein_io::Line)> {
        derived
            .iter()
            .filter_map(|d| {
                let a = extra
                    .iter()
                    .find(|a| a.name == d.from)
                    .or_else(|| self.analog.iter().find(|a| a.name == d.from))?;
                Some((d.clone(), crate::derived::threshold_line(a, d, self.n_ticks)))
            })
            .collect()
    }

    /// Which lines these are, for what is worked out of them and kept (a table, a spectrum): another recording's, or
    /// this one's after its math or derived lines were made again (another threshold: the same name, the same place
    /// among the lines, other changes).
    pub fn lines_id(&self) -> (u64, u64) {
        (self.generation, self.remade)
    }

    /// The math lines made again from these definitions (on the samples as they are, `Math::raw`; one that names a
    /// line the part has not, or does not read, left out), their units from the lines' as `unit_of` gives them;
    /// false when they are the ones it has. The derived lines are to be made again after (`set_derived`: one may be
    /// made from a math line).
    pub fn set_math(&mut self, math: Vec<crate::math::Math>, unit_of: &dyn Fn(&AnalogLine) -> String) -> bool {
        let own = self.n_own_analog();
        let made = crate::math::make_all(&math, &self.analog[..own], unit_of, self.tick_hz);
        let kept: Vec<_> = made.iter().map(|(m, _)| m.clone()).collect();
        if kept == self.math {
            // the same samples: only their units, as the lines' may have changed
            for (a, (_, m)) in self.analog[own..].iter_mut().zip(made) {
                a.own_unit = m.own_unit;
            }
            return false;
        }
        self.remade += 1;
        self.analog.truncate(own);
        self.analog.extend(made.into_iter().map(|(_, a)| a));
        self.math = kept;
        // the derived lines (one may be made from them) let go, to be made again from the new samples
        let n = self.derived.len();
        if n > 0 {
            let read = self.io_lines.len() == self.lines.len();
            self.lines.truncate(self.lines.len() - n);
            if read {
                self.io_lines = Arc::new(self.io_lines[..self.io_lines.len() - n].to_vec());
            }
            self.derived.clear();
        }
        true
    }

    /// The digital lines made of its analog ones without being asked (`derived::auto`), but for those of `taken`, those
    /// whose name a line has, and those of a signal a logic line of the recording has already.
    pub fn auto_derived(&self, taken: impl Fn(&str) -> bool) -> Vec<crate::derived::Derived> {
        let own = self.n_own_lines();
        self.analog[..self.n_own_analog()]
            .iter()
            .filter(|a| !taken(&a.name))
            .filter_map(|a| Some((a, crate::derived::auto(a)?)))
            .filter(|(_, d)| !self.lines.iter().any(|l| l.name == d.name))
            .filter(|(_, d)| !self.analog.iter().any(|a| a.name == d.name))
            .filter(|(a, d)| {
                let (g, o) = a.map64;
                let made = crate::derived::threshold_line(a, &d.raw(g, o), self.n_ticks);
                let has = |l| wireskein_analysis::analog::same_signal(&made, l, a.dt);
                self.io_lines.len() < own || !self.io_lines[..own].iter().any(has)
            })
            .map(|(_, d)| d)
            .collect()
    }

    /// The derived lines made again from these definitions (on the samples as they are; one whose analog line the
    /// part has not left out); false when they are the ones it has. Their summaries are to be built
    /// (`summary_jobs_from(n_own_lines())`).
    pub fn set_derived(&mut self, derived: Vec<crate::derived::Derived>) -> bool {
        let kept: Vec<_> = derived
            .into_iter()
            .filter(|d| self.analog.iter().any(|a| a.name == d.from))
            .collect();
        if kept == self.derived {
            return false;
        }
        self.remade += 1;
        let made = self.made_lines(&kept, &[]);
        let own = self.n_own_lines();
        let read = self.io_lines.len() == self.lines.len();
        self.lines.truncate(own);
        self.derived = kept;
        if read {
            // a recording read: its lines and the derived ones in one, the own lines' summaries kept
            let mut io = self.io_lines[..own].to_vec();
            io.extend(made.into_iter().map(|(_, l)| l));
            let io = Arc::new(io);
            for (i, l) in self.lines.iter_mut().enumerate() {
                l.src = Arc::new(PartLine {
                    lines: io.clone(),
                    index: i,
                    n_ticks: self.n_ticks,
                });
            }
            for i in own..io.len() {
                let src = PartLine {
                    lines: io.clone(),
                    index: i,
                    n_ticks: self.n_ticks,
                };
                self.lines.push(DLine::new(&io[i].name, Arc::new(src)));
            }
            self.io_lines = io;
        } else {
            // a made-up recording (its lines made on the fly): the derived ones beside them
            let ls = Arc::new(made.into_iter().map(|(_, l)| l).collect::<Vec<_>>());
            for i in 0..ls.len() {
                let src = PartLine {
                    lines: ls.clone(),
                    index: i,
                    n_ticks: self.n_ticks,
                };
                self.lines.push(DLine::new(&ls[i].name, Arc::new(src)));
            }
        }
        true
    }

    /// The job that analyzes the part (hints: what analyze is told, `{}` for none). A made-up recording gets
    /// made-up transactions.
    pub fn analysis_job(&self, hints: Value) -> Job {
        let work: Box<dyn crate::job::Work> = if matches!(self.source, Source::Synth { .. }) {
            let n_items = (self.total_edges / 200).clamp(100, 500_000) as usize;
            // under the second line (its "sda"), as the made-up roles say
            let anchor = self.lines.get(1).or(self.lines.first()).map(|l| l.name.as_str());
            Box::new(SynthAnalysisWork::new(n_items, self.n_ticks, anchor))
        } else {
            Box::new(AnalysisWork::new(self.part_input(), hints))
        };
        Job::new(JobKind::Analysis, &self.title, self.generation, work)
    }

    /// The document a job's request (`Job::request`: {"analyze": hints} or {"decode": spec}) makes of this part,
    /// worked out here: where the job runs apart from the session (the web: a worker opens the same recording,
    /// `job::output_of` reads the document back into the session's).
    pub fn job_document(&self, request: &Value) -> Result<Value, String> {
        // the math lines the request carries made here when this part has not them (a worker's copy of the recording)
        let math = crate::math::of_request(request);
        let extra: Vec<AnalogLine> = if math == self.math {
            vec![]
        } else {
            let own = &self.analog[..self.n_own_analog()];
            crate::math::make_all(&math, own, &|a| a.unit.clone(), self.tick_hz)
                .into_iter()
                .map(|(_, a)| a)
                .collect()
        };
        let input = || self.part_input_for(&crate::derived::of_request(request), &extra, range_of_request(request));
        if let Some(spec) = request.get("decode") {
            DecodeWork::new(input(), spec.clone(), request.get("rest").cloned()).document()
        } else if let Some(hints) = request.get("analyze") {
            AnalysisWork::new(input(), hints.clone()).document()
        } else if let Some(x) = request.get("export") {
            let what = serde_json::from_value(x["what"].clone()).map_err(|e| format!("export: {e}"))?;
            let spec = x.get("spec").filter(|s| !s.is_null()).cloned();
            let mut w = self.export_work(what, x["hints"].clone(), spec)?;
            w.input = input();
            w.document().map(Value::String)
        } else {
            Err(format!("not a job's request: {request}"))
        }
    }

    /// The work that writes the part's analysis out (`analysis_export`): the analysis document (a decode's with
    /// `spec`, the buses asked for by hand), or the annotation rows for the file (a WireSkein file only).
    pub fn export_work(
        &self,
        what: crate::analysis_export::ExportWhat,
        hints: Value,
        spec: Option<Value>,
    ) -> Result<crate::analysis_export::ExportWork, String> {
        use crate::analysis_export::{ExportWhat, ExportWork, FileOf};
        if matches!(self.source, Source::Synth { .. }) {
            return Err("a made-up recording has no analysis to write".into());
        }
        let file = match &self.source {
            #[cfg(feature = "native")]
            Source::Path(p) => FileOf::Path(p.clone()),
            Source::Bytes { bytes, .. } => FileOf::Bytes(bytes.clone()),
            _ => FileOf::None,
        };
        let wsk = self.kind == Some(wireskein_io::Kind::WireSkein);
        if what == ExportWhat::Annotations && (!wsk || matches!(file, FileOf::None)) {
            return Err("annotations are kept in a WireSkein file (save the recording as one first)".into());
        }
        let info = self.part_info();
        let mut capture = Map::new();
        capture.insert("file".into(), Value::from(self.title.as_str()));
        capture.insert("id".into(), serde_json::json!(self.capture_id));
        capture.insert(
            "tick_hz".into(),
            serde_json::json!([self.tick_hz_exact.0, self.tick_hz_exact.1]),
        );
        capture.insert("complete".into(), Value::from(self.complete));
        if !self.lost_doc.is_empty() {
            capture.insert("lost".into(), Value::Array(self.lost_doc.clone()));
        }
        capture.insert("layout".into(), Value::from(self.layout.as_str()));
        capture.insert("parts".into(), Value::from(self.n_file_parts()));
        let mut head = Map::new();
        head.insert("part".into(), Value::from(info.number));
        head.insert("ticks".into(), Value::from(info.ticks));
        if let Some((a, b)) = info.run {
            head.insert("parts".into(), serde_json::json!([a, b]));
        }
        if !wsk {
            head.insert("tick0".into(), Value::from(0));
        } else if let Some(t0) = info.tick0 {
            head.insert("tick0".into(), Value::from(t0));
        }
        head.extend(wireskein_io::wsk::part_keys(&self.meta));
        Ok(ExportWork {
            what,
            input: self.part_input(),
            hints,
            spec,
            capture,
            file,
            head,
            several: self.n_file_parts() > 1,
            span: info.run.unwrap_or((info.number, info.number)),
            out: None,
        })
    }

    /// The job of `export_work`.
    pub fn export_job(
        &self,
        what: crate::analysis_export::ExportWhat,
        hints: Value,
        spec: Option<Value>,
    ) -> Result<Job, String> {
        let w = self.export_work(what, hints, spec)?;
        Ok(Job::new(JobKind::Export, &self.title, self.generation, Box::new(w)))
    }

    /// Annotation rows (`decode/annotations.json`'s text) written into the file on a disk (feature `native`), as
    /// `annotate --save` writes them: the entry put into the file as it is now (nothing of another tool's written
    /// over; its stamp followed only when it was as read, as a note's).
    #[cfg(feature = "native")]
    pub fn put_annotations(&mut self, text: &str) -> Result<(), String> {
        let Source::Path(path) = &self.source else {
            return Err("not a file on a disk".into());
        };
        let was = !self.disk_changed();
        wireskein_io::markers::put(path, wireskein_analysis::annotate::ENTRY, text.as_bytes())?;
        if was {
            self.disk = DiskStamp::of(path);
        }
        Ok(())
    }

    /// Annotation rows written into a WireSkein file held in memory (the web): its name and its new bytes, which
    /// the recording now comes from, for the frontend to give back (as a save of the markers does; the notes added
    /// go with them).
    pub fn put_annotations_bytes(&mut self, text: &str) -> Result<(String, Arc<Vec<u8>>), String> {
        let Source::Bytes { name, bytes } = &mut self.source else {
            return Err("not a file held in memory".into());
        };
        let new = Arc::new(wireskein_io::markers::put_all_bytes(
            &bytes[..],
            name,
            &[(wireskein_analysis::annotate::ENTRY, text.as_bytes())],
        )?);
        *bytes = new.clone();
        let file = wireskein_file(name);
        self.given = (false, self.notes_dirty, false);
        self.notes_dirty = false;
        Ok((file, new))
    }

    /// The job that decodes the part with a spec's buses (the manual way), and analyses the lines they leave with the
    /// hints `rest` (None: those are not read).
    pub fn decode_job(&self, spec: Value, rest: Option<Value>) -> Job {
        let label = spec["buses"]
            .as_array()
            .map(|b| {
                b.iter()
                    .filter_map(|x| x["protocol"].as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            })
            .unwrap_or_default();
        Job::new(
            JobKind::Decode,
            &label,
            self.generation,
            Box::new(DecodeWork::new(self.part_input(), spec, rest)),
        )
    }

    /// The markers written back to the file (feature `native`, a WireSkein file on a disk), with the channel layout
    /// when given (`view/layout.json`), in one rewrite.
    #[cfg(feature = "native")]
    pub fn save_markers(&mut self, layout: Option<&Value>) -> Result<(), String> {
        let Source::Path(path) = &self.source else {
            return Err("not a file on a disk".into());
        };
        if self.kind != Some(wireskein_io::Kind::WireSkein) {
            return Err("markers are kept in a WireSkein file only".into());
        }
        let part = (self.n_file_parts() > 1).then(|| self.part_number());
        let n = wireskein_io::markers::n_parts(path)?;
        let entries = self.saved_entries(n, part, layout)?;
        let refs: Vec<(&str, &[u8])> = entries.iter().map(|(n, d)| (*n, d.as_bytes())).collect();
        wireskein_io::markers::put_all(path, &refs)?;
        self.disk = DiskStamp::of(path);
        self.markers.dirty = false;
        self.settings_dirty = false;
        if let Some(l) = layout {
            self.view_layout = Some(l.clone());
        }
        Ok(())
    }

    /// The markers (and the channel layout when given) written into a copy of the file as it is on the disk now,
    /// at `to` (feature `native`): the answer to a file that changed since it was read (`Answer::SaveCopy`), which
    /// leaves the file as the other tool wrote it. The recording stays the one opened (a later save asks again).
    #[cfg(feature = "native")]
    pub fn save_markers_copy(&mut self, to: &std::path::Path, layout: Option<&Value>) -> Result<(), String> {
        let Source::Path(path) = &self.source else {
            return Err("not a file on a disk".into());
        };
        if self.kind != Some(wireskein_io::Kind::WireSkein) {
            return Err("markers are kept in a WireSkein file only".into());
        }
        if to.exists() && std::fs::canonicalize(to).ok() == std::fs::canonicalize(path).ok() {
            return Err(format!("{}: the file it was opened from (give another)", to.display()));
        }
        let same_recording = wireskein_io::markers::read_header(path)
            .ok()
            .and_then(|h| h.get("id").s().map(str::to_string))
            .is_some_and(|id| self.capture_id.as_deref() == Some(id.as_str()));
        if self.disk_changed() && !same_recording {
            // the file holds another recording now (a capture written over it): the copy is the recording as it
            // was read here - the part open, from memory - with the session's markers, never the markers put into
            // another recording's file. (The same recording with an entry added - a note - is copied as it is now.)
            let bytes = crate::export::range_bytes_own(self, 0, self.n_ticks, None)?;
            let tmp = to.with_extension("wireskein.part");
            std::fs::write(&tmp, &bytes).map_err(|e| format!("{}: {e}", tmp.display()))?;
            std::fs::rename(&tmp, to).map_err(|e| format!("{}: {e}", to.display()))?;
            self.markers.dirty = false;
            self.settings_dirty = false;
            return Ok(());
        }
        std::fs::copy(path, to).map_err(|e| format!("{}: {e}", to.display()))?;
        let part = (self.n_file_parts() > 1).then(|| self.part_number());
        let n = wireskein_io::markers::n_parts(to)?;
        let entries = self.saved_entries(n, part, layout)?;
        let refs: Vec<(&str, &[u8])> = entries.iter().map(|(n, d)| (*n, d.as_bytes())).collect();
        wireskein_io::markers::put_all(to, &refs)?;
        self.markers.dirty = false;
        self.settings_dirty = false;
        if let Some(l) = layout {
            self.view_layout = Some(l.clone());
        }
        Ok(())
    }

    /// markers.json (and view/layout.json when a layout is given) for a file of `n` parts.
    fn saved_entries(
        &self,
        n: i64,
        part: Option<usize>,
        layout: Option<&Value>,
    ) -> Result<Vec<(&'static str, String)>, String> {
        let mut out = vec![(
            wireskein_io::markers::MARKERS,
            wireskein_io::markers::markers_entry(n, &self.markers.to_file(part))?,
        )];
        if let Some(l) = layout {
            let j = J::parse(&l.to_string())?;
            out.push((
                wireskein_io::markers::VIEW_LAYOUT,
                wireskein_io::markers::view_layout_entry(&j),
            ));
        }
        // the hints the analysis was steered with (§5.6), when there are or were some
        if let Some(h) = &self.view_hints {
            let j = J::parse(&h.to_string())?;
            out.push((
                wireskein_io::markers::VIEW_HINTS,
                wireskein_io::markers::view_hints_entry(&j),
            ));
        }
        // the pass conditions (§5.12), when there are some
        if let Some(c) = self.view_conditions.filter(|c| c.any()) {
            out.push((
                crate::plan::CONDITIONS_ENTRY,
                serde_json::to_string_pretty(&c.entry()).unwrap_or_default(),
            ));
        }
        // the ranges analyzed alone (§5.9), when there are or were some
        if let Some(r) = &self.view_analysis {
            let j = J::parse(&r.to_string())?;
            out.push((
                wireskein_io::markers::VIEW_ANALYSIS,
                wireskein_io::markers::view_analysis_entry(&j),
            ));
        }
        // the callouts (§5.10), when there are or were some
        if self.callouts.to_write() {
            out.push((
                wireskein_io::markers::VIEW_CALLOUTS,
                wireskein_io::markers::view_callouts_entry(self.callouts.to_file(part)),
            ));
        }
        // the measurements' quantities and limits (§5.7), when there are or were some
        if let Some(m) = &self.view_measures {
            let j = J::parse(&m.to_string())?;
            out.push((
                wireskein_io::markers::VIEW_MEASURES,
                wireskein_io::markers::view_measures_entry(&j),
            ));
        }
        // the mask (§5.11), when there is or was one
        if let Some(m) = &self.view_mask {
            let j = J::parse(&m.to_string())?;
            out.push((
                wireskein_io::markers::VIEW_MASK,
                wireskein_io::markers::view_mask_entry(&j),
            ));
        }
        Ok(out)
    }

    /// The recording written to a file at `to` (by its extension: .sr, .vcd, .csv, else WireSkein), which it comes
    /// from from then on (feature `native`): a capture held in memory at its first save, or one opened from another
    /// format's file, which stays as it is. In a WireSkein file its notes, markers and layout go with it; in another
    /// they stay here, still to save. `written`: the file as a thread wrote it before (`ahead::Writing`), taken when it
    /// is this recording's.
    #[cfg(feature = "native")]
    pub fn save_as(
        &mut self,
        to: &std::path::Path,
        layout: Option<&Value>,
        lang: crate::text::Lang,
        written: Option<crate::ahead::Writing>,
    ) -> Result<(), String> {
        use crate::text::tr;
        let said = |e: String| format!("{}: {e}", to.display());
        // (written ahead, and what it was written from is as it was then)
        let written = written.filter(|w| {
            w.to == to && w.generation == self.generation && w.carried == self.carried && !self.disk_changed()
        });
        match &self.source {
            Source::Memory(_) | Source::Path(_) if written.is_some() => {
                written.map_or(Ok(()), |w| w.put()).map_err(said)?
            }
            Source::Memory(cap) => wireskein_io::write::write(to, cap, &self.carried).map_err(said)?,
            Source::Path(from) if !self.in_wireskein() => {
                if to.exists() && std::fs::canonicalize(to).ok() == std::fs::canonicalize(from).ok() {
                    return Err(said(tr("save.same_file", lang).into()));
                }
                // every part as the file holds it; when the file changed since, the part in view as it was read
                let cap = if self.disk_changed() {
                    crate::export::range_capture(self, 0, self.n_ticks).map_err(|k| tr(k, lang))?
                } else {
                    wireskein_io::read(from)?
                };
                wireskein_io::write::write(to, &cap, &self.carried).map_err(said)?;
            }
            _ => return Err(tr("cap.save_memory_only", lang).into()),
        }
        self.kind = Some(kind_by_name(to));
        self.source = Source::Path(to.to_path_buf());
        self.title = to
            .file_name()
            .map(|s| s.to_string_lossy().to_string())
            .unwrap_or_default();
        self.disk = DiskStamp::of(to);
        if self.in_wireskein() {
            self.capture_id = wireskein_io::markers::read_header(to)
                .ok()
                .and_then(|h| h.get("id").s().map(str::to_string));
            self.carried.clear();
            self.notes_dirty = false;
            self.save_markers(layout)?;
        }
        Ok(())
    }

    /// Bytes of another format (.sr, .vcd, .csv), or a recording held in memory (a cut), made a WireSkein file's, with
    /// the notes added: what the recording comes from from then on, under a name of its own and of no place yet
    /// (`origin`: the file it came from stays as it is).
    fn make_wireskein(&mut self) -> Result<(), String> {
        let (name, mut cap) = match &self.source {
            Source::Bytes { name, bytes } => (name, wireskein_io::read_bytes(bytes)?),
            Source::Memory(cap) => (&self.title, (**cap).clone()),
            _ => return Err("not a file held in memory".into()),
        };
        let id = cap.id.take().unwrap_or_else(wireskein_io::write::new_id);
        cap.id = Some(id.clone());
        let mut out = std::io::Cursor::new(vec![]);
        wireskein_io::write::write_wireskein_to(&mut out, &cap, &self.carried)?;
        let name = wireskein_file(name);
        self.title = name.clone();
        self.source = Source::Bytes {
            name,
            bytes: Arc::new(out.into_inner()),
        };
        self.kind = Some(wireskein_io::Kind::WireSkein);
        self.capture_id = Some(id);
        self.origin = None;
        self.carried.clear();
        Ok(())
    }

    /// The markers (and the channel layout when given) written into a WireSkein file held in memory (opened from
    /// bytes: the web, which has no disk): its name and its new bytes, which the recording now comes from (another
    /// part opened again keeps them). The frontend gives them to the user to keep (a download, or a place the user
    /// is asked for: `placed`). Bytes of another format, and a cut held in memory, become a WireSkein file's first.
    pub fn save_markers_bytes(&mut self, layout: Option<&Value>) -> Result<(String, Arc<Vec<u8>>), String> {
        if !self.in_wireskein() {
            self.make_wireskein()?;
        }
        let part = (self.n_file_parts() > 1).then(|| self.part_number());
        let Source::Bytes { name, bytes } = &self.source else {
            return Err("not a file held in memory".into());
        };
        let n = wireskein_io::markers::n_parts_bytes(bytes, name)?;
        let entries = self.saved_entries(n, part, layout)?;
        let refs: Vec<(&str, &[u8])> = entries.iter().map(|(n, d)| (*n, d.as_bytes())).collect();
        let Source::Bytes { name, bytes } = &mut self.source else {
            unreachable!()
        };
        let new = Arc::new(wireskein_io::markers::put_all_bytes(bytes, name, &refs)?);
        *bytes = new.clone();
        self.given = (self.markers.dirty, self.notes_dirty, self.settings_dirty);
        self.markers.dirty = false;
        self.notes_dirty = false;
        self.settings_dirty = false;
        if let Some(l) = layout {
            self.view_layout = Some(l.clone());
        }
        let Source::Bytes { name, .. } = &self.source else {
            unreachable!()
        };
        Ok((wireskein_file(name), new))
    }

    /// How this recording's ticks map onto another's (`main`: its name, `id`: its capture's) kept in its file
    /// (`attach/alignment.json`, wireskein-format §5.1.1), the alignments to others as they were. Some: the new file
    /// of one held in memory, to be kept by the user (`save_markers_bytes`).
    pub fn save_alignment(&mut self, main: &str, id: &str, entry: &J) -> Result<Option<Given>, String> {
        use wireskein_io::alignment;
        let was = self.alignment.as_ref().map(|v| J::parse(&v.to_string())).transpose()?;
        let doc = alignment::with(was, main, id, entry);
        let text = alignment::text(&doc);
        let given = match &mut self.source {
            #[cfg(feature = "native")]
            Source::Path(path) => {
                if self.kind != Some(wireskein_io::Kind::WireSkein) {
                    return Err("an alignment is kept in a WireSkein file only (convert it to one)".into());
                }
                // (what else its file has by now stays: only this entry is written)
                let same = self.disk.is_none() || self.disk == DiskStamp::of(path);
                wireskein_io::markers::put(path, wireskein_io::markers::ALIGNMENT, text.as_bytes())?;
                if same {
                    self.disk = DiskStamp::of(path);
                }
                None
            }
            Source::Bytes { name, bytes } => {
                if self.kind != Some(wireskein_io::Kind::WireSkein) {
                    return Err("an alignment is kept in a WireSkein file only (convert it to one)".into());
                }
                let entry = wireskein_io::markers::ALIGNMENT;
                let new = Arc::new(wireskein_io::markers::put_bytes(bytes, name, entry, text.as_bytes())?);
                *bytes = new.clone();
                Some((wireskein_file(name), new))
            }
            _ => return Err("an alignment is kept in a file (save the recording first)".into()),
        };
        self.alignment = serde_json::from_str(&text).ok();
        Ok(given)
    }

    /// A note appended to the file's log (feature `native`, a WireSkein file on a disk; notes are never rewritten).
    #[cfg(feature = "native")]
    pub fn add_note(&mut self, text: &str) -> Result<(), String> {
        let Source::Path(path) = &self.source else {
            return Err("not a file on a disk".into());
        };
        if self.kind != Some(wireskein_io::Kind::WireSkein) {
            return Err("notes are kept in a WireSkein file only".into());
        }
        // a note is added to the file as it is now (nothing of another tool's is written over); the stamp follows
        // only when the file was as read, so that a change by another tool is still told at the next save
        let was = !self.disk_changed();
        wireskein_io::attach::note(path, &J::from(text), &[("by".into(), J::from("viewer"))])
            .map_err(|e| e.to_string())?;
        if was {
            self.disk = DiskStamp::of(path);
        }
        self.notes = wireskein_io::attach::notes(path)?.iter().map(Note::from_j).collect();
        Ok(())
    }

    /// A note added to a recording that is in no WireSkein file on a disk: `notes/NNNN.json` as `attach::note` writes
    /// it there (`{"time", "content", "by": "viewer"}`; `time` the frontend's, a wasm core has no clock of its own),
    /// written into a WireSkein file's bytes held in memory (the web; given back with the markers,
    /// `save_markers_bytes`), else (a capture in memory, another format's file) kept here until it is saved.
    pub fn add_note_held(&mut self, text: &str, time: &str) -> Result<(), String> {
        let entry = J::Dict(vec![
            ("time".into(), J::from(time)),
            ("content".into(), J::from(text)),
            ("by".into(), J::from("viewer")),
        ]);
        self.put_note(entry).map(|_| ())
    }

    /// A note's entry kept with the recording until it is saved (`add_note_held`): its number.
    fn put_note(&mut self, entry: J) -> Result<usize, String> {
        if matches!(self.source, Source::Live { .. } | Source::Synth { .. }) {
            return Err("nothing to keep a note with yet".into());
        }
        if !self.in_wireskein() {
            let n = self.carried.iter().filter(|(x, _)| x.starts_with("notes/")).count() + 1;
            self.carried
                .push((format!("notes/{n:04}.json"), entry.dumps_py().into_bytes()));
            self.notes.push(Note::from_j(&entry));
            self.notes_dirty = true;
            return Ok(n);
        }
        let Source::Bytes { name, bytes } = &mut self.source else {
            return Err("not a file held in memory".into());
        };
        let n = wireskein_io::wsk::names(&bytes[..])?
            .iter()
            .filter(|x| x.starts_with("notes/"))
            .count()
            + 1;
        let data = entry.dumps_py();
        let entry_name = format!("notes/{n:04}.json");
        let new = wireskein_io::markers::put_all_bytes(&bytes[..], name, &[(entry_name.as_str(), data.as_bytes())])?;
        *bytes = Arc::new(new);
        self.notes.push(Note::from_j(&entry));
        self.notes_dirty = true;
        Ok(n)
    }

    /// A note withdrawn (an added note's edit undone): a note of its own appended that says so, `{"kind":
    /// "withdraw", "note": N}` (notes are never rewritten nor removed, wireskein-format §5; `markers::withdrawn`).
    /// `time`: now, as the log writes it. The withdrawal's number (withdrawn in turn to put the note back).
    pub fn withdraw_note(&mut self, n: usize, time: &str) -> Result<usize, String> {
        if n == 0 || n > self.notes.len() {
            return Err(format!("no note {n}"));
        }
        let content = J::from(format!("note {n} withdrawn"));
        let fields: Vec<(String, J)> = vec![
            ("kind".into(), J::from("withdraw")),
            ("note".into(), J::from(n)),
            ("by".into(), J::from("viewer")),
        ];
        match &self.source {
            #[cfg(feature = "native")]
            Source::Path(path) if self.in_wireskein() => {
                let path = path.clone();
                let was = !self.disk_changed();
                let k = wireskein_io::attach::note_at(&path, &content, &fields, time).map_err(|e| e.to_string())?;
                if was {
                    self.disk = DiskStamp::of(&path);
                }
                self.notes = wireskein_io::attach::notes(&path)?.iter().map(Note::from_j).collect();
                Ok(k)
            }
            _ => {
                let mut entry = J::Dict(vec![("time".into(), J::from(time)), ("content".into(), content)]);
                for (k, v) in &fields {
                    entry.set(k, v.clone());
                }
                self.put_note(entry)
            }
        }
    }

    /// The parts the file has (a run of parts joined counts its parts).
    pub fn n_file_parts(&self) -> usize {
        self.parts
            .iter()
            .map(|p| p.run.map(|(a, b)| b - a + 1).unwrap_or(1))
            .sum()
    }
}

/// A `view/layout.json` entry's layout as JSON (None: not one this version reads).
/// A `view/hints.json` entry's hints as JSON (None: not one this version reads).
fn hints_value(data: &[u8]) -> Option<Value> {
    let j = wireskein_io::markers::view_hints_of(data)?;
    serde_json::from_str(&j.dumps()).ok()
}

/// A `view/mask.json` entry's mask as JSON (None: not one this version reads).
fn mask_value(data: &[u8]) -> Option<Value> {
    let j = wireskein_io::markers::view_mask_of(data)?;
    serde_json::from_str(&j.dumps()).ok()
}

/// A `view/measures.json` entry's setup as JSON (None: not one this version reads).
fn measures_value(data: &[u8]) -> Option<Value> {
    let j = wireskein_io::markers::view_measures_of(data)?;
    serde_json::from_str(&j.dumps()).ok()
}

fn analysis_value(data: &[u8]) -> Option<Value> {
    let j = wireskein_io::markers::view_analysis_of(data)?;
    serde_json::from_str(&j.dumps()).ok()
}

/// What a recording saved under that name is written as (`wireskein_io::write::write`).
pub(crate) fn kind_by_name(path: &std::path::Path) -> wireskein_io::Kind {
    match path.extension().and_then(|e| e.to_str()) {
        Some("sr") => wireskein_io::Kind::Sr,
        Some("vcd") => wireskein_io::Kind::Vcd,
        Some("csv") => wireskein_io::Kind::Csv,
        _ => wireskein_io::Kind::WireSkein,
    }
}

/// The name of the WireSkein file a recording's file (or bytes) of that name is saved as: `x.sr` as `x.wireskein`.
fn wireskein_file(name: &str) -> String {
    if name.to_ascii_lowercase().ends_with(".wireskein") {
        return name.into();
    }
    format!("{}.wireskein", name.rsplit_once('.').map(|x| x.0).unwrap_or(name))
}

fn layout_value(data: &[u8]) -> Option<Value> {
    let j = wireskein_io::markers::view_layout_of(data)?;
    serde_json::from_str(&j.dumps()).ok()
}

/// The range a job's request carries (`"range"`: [a, b]), if any.
fn range_of_request(request: &Value) -> Option<(Tick, Tick)> {
    let r = request.get("range")?.as_array()?;
    Some((r.first()?.as_i64()?, r.get(1)?.as_i64()?))
}

/// The lines over ticks [a, b] only: each at its level at `a` from the start, its changes in (a, b), then held to
/// the end (the ticks as they were: what is read over the range lies where it lies in the part).
pub fn cut_lines(lines: &[wireskein_io::Line], a: Tick, b: Tick) -> Vec<wireskein_io::Line> {
    lines
        .iter()
        .map(|l| {
            let from = l.edges.partition_point(|&e| e <= a);
            let to = l.edges.partition_point(|&e| e < b);
            wireskein_io::Line {
                name: l.name.clone(),
                initial: (l.initial & 1) ^ (from & 1) as u8,
                edges: l.edges[from..to.max(from)].to_vec(),
                step: l.step,
                phase: l.phase,
                reduction: l.reduction.clone(),
                acquisition: l.acquisition.clone(),
            }
        })
        .collect()
}
