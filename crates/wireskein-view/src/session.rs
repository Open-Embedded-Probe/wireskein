//! A session: the recording open and everything about how it is looked at, changed only by [`Command`]s through
//! [`Session::apply`]. A frontend holds one, draws what it gives ([`Session::scene`], [`Session::overview`],
//! [`Session::list_rows`], ...) and runs its jobs.

use crate::analysis::Analysis;
use crate::callouts::CalloutId;
use crate::capture::{CaptureCmd, CaptureTask};
use crate::command::{self, Command, CommandId, Cursor, TableFormat, UiAction, ViewId};
use crate::document::Document;
use crate::job::{Job, JobId, JobInfo, JobKind, JobOutput, JobState};
use crate::layout::{LaneKind, Layout, Radix};
use crate::list::{ListId, ListModel};
use crate::markers::MarkerId;
use crate::measure::{self, EdgeKind, PairMeasure, Pulse};
use crate::overview::{Overview, PartStrip};
use crate::run::{RunStatus, VerdictRow};
use crate::search::{ItemRef, Search};
use crate::shapes::Seg;
use crate::terminal::TermRow;
use crate::text::Lang;
use crate::tiles::TileCache;
use crate::time::{TimeAxis, TimeBase};
use crate::{Tick, Viewport};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::Arc;

/// A wave view: its window on time.
#[derive(Clone, Debug, PartialEq)]
pub struct WaveView {
    pub id: ViewId,
    pub vp: Viewport,
    /// the views before the last zooms and jumps (`ViewBack`)
    pub back: Vec<Viewport>,
    /// follows the other linked views' time
    pub linked: bool,
    /// moves to the item chosen in a list
    pub follow: bool,
    /// the lanes scrolled down by this many pixels (`Command::ScrollLanes`; read through `Session::lanes_scroll`)
    pub scroll_y: f32,
}

/// What `apply` gives back beside the change of state.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    None,
    /// text for the clipboard, and what to say once it is there ("12 rows copied")
    Copy {
        text: String,
        said: String,
    },
    /// text made for the user (an export): a file name to offer, its media type, its text
    Text {
        name: String,
        mime: &'static str,
        text: String,
    },
    /// something only the frontend does
    Ui(UiAction),
    /// a file made for the user to keep (the web: a download): a recording with its markers written in
    File {
        name: String,
        mime: &'static str,
        bytes: Arc<Vec<u8>>,
        /// where the recording's bytes came from (`Document::origin`: the web served by `wireskein gui`, its URL):
        /// the frontend writes the file back there; None: a download
        origin: Option<String>,
        /// written back even when the file there changed since it was fetched (`Answer::Overwrite`: the web sends
        /// `If-Match: *`); false: only when it is as fetched (the web sends the ETag it got with it)
        overwrite: bool,
    },
}

/// What the screen offers for the marker segments (`Session::marker_choices`).
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize)]
pub struct MarkerChoices {
    /// the UART data lines a marker stream may be on (the analysis in view's)
    pub lines: Vec<String>,
    /// the dialects it may be read with: WireSkein's `heading`, then those in use
    pub dialects: Vec<String>,
    /// the stream found (its bus, dialect and segments, `MarkersFound::list`), None: none (or none looked for)
    pub found: Option<crate::drafts::MarkersFound>,
    /// the segment the analysis in view is of (None: the whole part)
    pub segment: Option<crate::drafts::SegmentRow>,
    /// the segment asked for (`Command::AnalyzeSegment`; the analysis may not have come yet)
    pub asked: Option<String>,
    /// the stream as chosen (`Command::SetMarkerStream`; each None: found)
    pub stream: crate::drafts::MarkerStream,
}

/// What a job made for the frontend, handed over by `Session::take_delivery` (a frontend takes them each frame).
#[derive(Clone, Debug, PartialEq)]
pub enum Delivery {
    /// as a command's outcome: an export to save (`Outcome::Text`), a file to keep (`Outcome::File`)
    Outcome(Outcome),
    /// done, said so (a text key: `text::tr`)
    Notice(&'static str),
    /// said so in its own words (a rule's notice, `automation::Action::Notify`)
    Note(String),
    /// a sound to play (a rule's, `automation::Action::Sound`)
    Sound,
    /// it could not be done, and why
    Failed(String),
}

/// What a recording has that is kept nowhere else (the data-loss policy: what was taken is never lost silently).
#[derive(Clone, Debug, PartialEq)]
pub struct Unsaved {
    /// the recording's title
    pub title: String,
    /// a capture taken here, in memory, never written to a file
    pub capture: bool,
    /// a save makes a file of its own, so it needs a path (`Answer::Save`): a capture in memory, or a file on a disk
    /// of another format (.sr, .vcd, .csv), which cannot hold them and stays as it is
    pub new_file: bool,
    /// it was opened from another format's file (.sr, .vcd, .csv): it is saved as a WireSkein file
    pub other_format: bool,
    /// markers changed and not written back to the file (or, for a capture in memory, with it)
    pub markers: bool,
    /// notes added and in no file yet (`Document::add_note_held`)
    pub notes: bool,
    /// the measurements' setup or the hints changed and not written back (`Document::settings_dirty`)
    pub settings: bool,
    /// one captured with it moved in time, and its file does not have it yet (`Document::beside_moved`)
    pub moved: bool,
}

impl Unsaved {
    /// Something only a WireSkein file can hold.
    fn wants_wireskein(&self) -> bool {
        self.markers || self.notes || self.settings || self.moved
    }
    /// The settings and nothing else: the session keeps them over the same file read again.
    fn settings_alone(&self) -> bool {
        self.settings && !(self.capture || self.markers || self.notes || self.moved)
    }
}

/// What waits for the answer about an unsaved recording.
#[derive(Clone, Debug, PartialEq)]
pub enum Then {
    /// a command that would have let the recording go (open another, a new capture, close)
    Command(Box<Command>),
    /// the app closing
    Quit,
    /// nothing: a save asked on its own (`Command::SaveMarkers`, `Command::SaveRefused`) found the file changed
    Stay,
    /// a capture's recording that ended while another recording was open (`Session::finish_capture_task`): it is
    /// opened once answered; it cannot be cancelled (the capture's recording has to go somewhere)
    OpenCaptured,
}

/// Why the session asks (`Confirm::reason`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Reason {
    /// the recording is about to be let go with something unsaved: save / discard / cancel
    #[default]
    Unsaved,
    /// a save would write over a file another tool changed since the recording was read from it (a note added, a
    /// capture written over it): overwrite it anyway (`Answer::Overwrite`) / save a copy (`Answer::SaveCopy`: the
    /// web, a download; native, another file) / cancel. Nothing is written until answered.
    Changed,
    /// a capture is under way: closing stops it and lets go what it took (`Answer::Discard`) / cancel
    Capturing,
}

/// The session asks before an unsaved recording is let go, or before a save writes over a changed file
/// (`Session::confirm`).
#[derive(Clone, Debug, PartialEq)]
pub struct Confirm {
    pub unsaved: Unsaved,
    pub then: Then,
    pub reason: Reason,
}

impl Confirm {
    /// Whether the question offers to cancel (not when a capture's recording waits to be opened).
    pub fn can_cancel(&self) -> bool {
        self.then != Then::OpenCaptured
    }
}

/// The answer to `Session::confirm` (`Command::Unsaved`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Answer {
    /// saved first (a capture in memory to `path`; markers back to their file), then what waited
    Save { path: Option<String> },
    /// let go, then what waited
    Discard,
    /// nothing done: the recording stays
    Cancel,
    /// (`Reason::Changed`) written over the file anyway (what the other tool wrote in it is lost), then what waited
    Overwrite,
    /// (`Reason::Changed`) kept elsewhere, the file left as the other tool wrote it: the web, a download of the
    /// recording with its markers and notes (`path` not used); native, a copy of the file as it is now with the
    /// markers written in, at `path`; then what waited
    SaveCopy { path: Option<String> },
}

struct JobEntry {
    info: JobInfo,
    ctl: Arc<crate::job::JobControl>,
    /// the recording it was made for (`Document::generation`; 0: none)
    generation: u64,
}

/// The pixels a marker snaps across.
pub const SNAP_PX: f32 = 8.0;
/// The ticks a step of `Pan` moves by, as a share of the view.
const PAN_STEP: f32 = 0.1;
/// The views kept to go back to.
const BACK_MAX: usize = 64;

/// A recording open and how it is looked at.
pub struct Session {
    pub doc: Option<Document>,
    pub layout: Layout,
    pub views: Vec<WaveView>,
    pub focus: ViewId,
    pub time_base: TimeBase,
    /// the pointer over a wave view: its tick, the line under it
    pub hover: Option<(f64, Option<usize>)>,
    pub cursors: [Option<Tick>; 2],
    pub selection: Option<(Tick, Tick)>,
    /// every marker hidden (`Command::HideMarkers`; each marker's own `hidden` beside it); kept in the recording's
    /// file with the layout (`layout_for_file`), as a marker's own is with the markers
    pub markers_hidden: bool,
    /// the marker a range was selected from last (`SelectFrom(Marker)`): where `RangeFrom::To` starts
    pub marker_anchor: Option<crate::markers::MarkerId>,
    /// the range asked to be opened in a new tab, until the frontend takes it (`take_tab`)
    pub(crate) tab_range: Option<(Tick, Tick)>,
    /// each wave view's room for its lanes as last drawn, and the `fit_lanes` call that said so (`fit_calls`)
    fit_rooms: Vec<(ViewId, f32, u64)>,
    fit_calls: u64,
    /// the item chosen, and the list it was chosen in
    pub item: Option<ItemRef>,
    pub item_from: Option<ListId>,
    /// what the last command chose (`subject` gives it as long as it is there)
    pub(crate) chosen: crate::detail::Subject,
    pub search: Search,
    /// the buses of the reading in place, by which what holds one goes with it into the next (`follow`)
    pub(crate) buses: crate::follow::Buses,
    pub lists: Vec<ListModel>,
    /// markers placed or moved snap to edges
    pub snap: bool,
    /// pulses shorter than this are glitches (0: 100 ns)
    pub glitch_ticks: Tick,
    pub lang: Lang,
    pub keymap: command::Keymap,
    /// the commands applied, kept while `recording` (a replay log)
    pub recording: bool,
    pub log: Vec<Command>,
    /// the message of the last command that could not be done
    pub last_error: Option<String>,
    /// buses added by hand (read as given, the automatic analysis reading the lines they leave)
    pub manual: Vec<crate::protocols::ManualBus>,
    /// one was just added: shown in the results list as its reading comes
    bus_added: bool,
    /// what the user said of the reading (`hints`: "not this", "it is this", "one bus"): the automatic analysis
    /// steered by them; kept with the recording (`view/hints.json`)
    pub hints: Vec<crate::hints::Hint>,
    /// the definitions directories whose device packs the analysis reads (`Command::SetDefinitions`)
    pub definitions: Vec<crate::hints::Definitions>,
    /// the definitions written in the app (`drafts`: device packs, protocol tables, marker dialects; the app's, as
    /// the directories are: `Command::PutDraft`, `RemoveDraft`, `SetDrafts`)
    pub drafts: Vec<crate::hints::DefinitionFile>,
    /// the marker stream chosen (`Command::SetMarkerStream`; None: found), the recording's while it is open
    pub marker_stream: Option<crate::drafts::MarkerStream>,
    /// the segment of it analysed (`Command::AnalyzeSegment`; None: the whole part), the recording's while it is open
    pub segment: Option<String>,
    /// the terminals open (`terminal`)
    pub terminals: Vec<crate::terminal::TerminalModel>,
    /// what jobs made for the frontend (`take_delivery`)
    pub(crate) deliveries: VecDeque<Delivery>,
    /// the test run open, if any (its captures are the recordings opened from it)
    pub run: Option<crate::run::RunView>,
    /// the run's results and the recording's verdicts listed only where NG (`Command::RunNgOnly`)
    pub run_ng_only: bool,
    /// the run's results and the recording's verdicts sorted by a column, descending or not (`Command::RunSort`;
    /// None: in their order)
    pub run_sort: Option<(crate::run::RunColumn, bool)>,
    /// the lines as CSV at a row every so many seconds (`Command::SetCsvEvery`; None: a row where any changes)
    pub csv_every: Option<f64>,
    /// a second recording beside the main one, aligned in time (`compare`): its lanes under the main one's
    pub reference: Option<crate::compare::Reference>,
    /// the recordings captured with one opened from a disk are looked for beside it (`beside::find_beside`; off: a
    /// recording alone, as a picture or a report of one is made)
    pub with_beside: bool,
    /// another recording's line under the pointer (`Command::HoverReference`, `HoverBeside`; `hover` holds the tick)
    pub hover_ref: Option<usize>,
    /// which recording's it is (`Session::other`)
    pub hover_of: usize,
    /// the differences of the main recording and the reference, once found (a `JobKind::Compare` job, again each
    /// time either is opened or the reference aligned again; None meanwhile and without a reference)
    pub differences: Option<crate::compare::Differences>,
    /// the tolerance of the differences the user set, seconds (None: the default)
    pub diff_tolerance_s: Option<f64>,
    /// the lines the user paired for the differences: a main recording's line's name and the reference's line's
    /// (None: not compared). Others are paired by name (`diff_pairs`); kept while the recordings change, a pair
    /// naming a line one of them does not have left out
    pub diff_pairs: Vec<(String, Option<String>)>,
    /// the difference shown last (`NextDifference`, `ShowDifference`)
    pub difference: Option<usize>,
    /// the file's stamp the user chose to keep the recording open over (`Command::KeepOpenVersion`): not told
    /// again until it changes again
    #[cfg_attr(not(feature = "native"), allow(dead_code))]
    disk_kept: Option<crate::document::DiskStamp>,
    /// recordings read before they are opened (`read_ahead`)
    #[cfg(feature = "native")]
    ahead: Vec<crate::ahead::Ahead>,
    /// the recording open written before it is saved (`written`)
    #[cfg(feature = "native")]
    written: Option<crate::ahead::Writing>,
    /// the recording open read again by itself when its file changes on its disk (`watch_disk`;
    /// `Command::SetAutoReload`): what is unsaved asked about first
    pub auto_reload: bool,
    /// the file's stamp the last read by itself was for (each change read once; a question cancelled, or a file
    /// caught half written, waits for the next change or the bar)
    #[cfg_attr(not(feature = "native"), allow(dead_code))]
    auto_tried: Option<crate::document::DiskStamp>,
    /// the capture panel's model (devices, the form, the capture running; `Command::Capture`)
    pub capture: crate::capture::CaptureModel,
    /// ask before a recording with something unsaved is let go (`confirm`; on by default: both frontends draw
    /// the question; off: the recording goes without a word)
    pub ask_unsaved: bool,
    /// the frontend holds several recordings as tabs, a session each: a capture started while a recording is open
    /// here is not taken in its place but handed over (`Outcome::Ui(UiAction::CaptureInTab)`,
    /// `take_capture_handoff`) for a tab of its own, so starting a capture never asks about the recording open
    /// and never lets it go. Off (a session alone: a test, a script): it is taken in place, asking first as
    /// anything opened in a recording's place does. A rule's capture (`automation`) is always taken in place: its
    /// rule counts in this session
    pub capture_in_tab: bool,
    /// a capture waiting to be taken in another tab (`take_capture_handoff`)
    capture_handoff: Option<crate::capture::Handoff>,
    /// the rows of buses hidden on the waveform as last set here (`Layout::hidden_rows`): put into the fresh
    /// layout of a recording of other channels, so the same kind of bus has them hidden on the next capture
    kept_rows: Vec<crate::rows::HiddenRows>,
    /// a rule's action is being done (`automation`)
    pub(crate) in_rule: bool,
    /// the measurements table: its settings and what it found (`Command::Measure`, `measure_view`)
    pub measures: crate::stats::Measures,
    /// every period of a line: its settings and what it found (`Command::Periods`, `period_view`, `period_rows`)
    pub periods: crate::stats::Periods,
    /// the spectrum panel's line, window and scope (`Command::Spectrum`, `spectrum_view`), and the last spectrum
    /// worked out
    pub spectrum: crate::spectrum::SpectrumSet,
    pub(crate) spectrum_cache: crate::spectrum::Cache,
    /// the spectrum held over time (`SpectrumSet::hold`)
    pub(crate) spectrum_held: crate::spectrum::Held,
    /// the XY panel's lines and scope (`Command::Xy`, `xy_view`), and the last points worked out
    pub xy: crate::xy::XySet,
    pub(crate) xy_cache: crate::xy::Cache,
    /// the persistence panel's line, scope and periods (`Command::Persist`, `persist_view`), and the last sweeps
    /// counted
    pub persist: crate::persist::PersistSet,
    pub(crate) persist_cache: crate::persist::Cache,
    /// the channels picked, in the order they were picked (`Command::PickChannels`): moved, grouped and dragged
    /// together
    pub picked: Vec<String>,
    /// the channels' table's order and the words its rows are narrowed to (`Command::SortChannels`,
    /// `FilterChannels`): the table's alone, not kept in a file
    pub chan_view: crate::chantable::ChanView,
    /// what the screen shows beyond the recording: the ribbon's tab, the band folded, the list below in front
    /// (`Command::Screen`, `ribbon`)
    pub screen: crate::ribbon::Screen,
    /// the pattern searched for on the waveform and its hits (`Command::Pattern`)
    pub pattern: crate::pattern::PatternSearch,
    /// the delay between two lines: its settings and what it found (`Command::Delays`, `delay_view`, `delay_rows`)
    pub delays: crate::delay::Delays,
    /// which of the tools' findings are drawn as bands along the waveform's time axis (`Command::SetBands`)
    pub bands: crate::bands::BandsShown,
    /// counts the analyses put in place (what reads an analysis's words knows it changed)
    pub analysis_gen: u64,
    /// the rules of automated actions and what they did (`automation`; `Command::Auto`, `automate`)
    pub auto: crate::automation::Automation,
    /// the edits of every tool to undo and do again, in order (`Command::Undo` / `Redo`; `undo`)
    pub edits: crate::undo::Edits,
    /// the time now as the notes' log writes it ("2026-12-10T10:00:00+09:00"), where the core has no clock of its
    /// own (the web's wasm core gives the browser's); None: the system's (`native`)
    pub clock: Option<fn() -> String>,
    pub(crate) confirm: Option<Confirm>,
    /// a capture's recording waiting for the answer about the one open (`Then::OpenCaptured`)
    pub(crate) captured: Option<crate::capture::Captured>,
    /// the recording the user agreed to let go (its generation)
    discard_ok: Option<u64>,
    /// the app may close (`Command::Quit` with nothing unsaved, or once answered)
    quit: bool,
    /// the recording open before a capture began (back if the capture fails with nothing taken)
    live_before: Option<Document>,
    jobs: VecDeque<Job>,
    entries: Vec<JobEntry>,
    next_job: u64,
    next_id: u32,
    pub(crate) tiles: TileCache<(u64, usize), Vec<Seg>>,
    /// the lines drawn through their glitch filter (`ChannelStyle::glitch_s`), by (recording, line, width, ticks)
    pub(crate) glitch_lines: std::collections::HashMap<(u64, usize, Tick, Tick), Arc<crate::document::DLine>>,
}

impl Default for Session {
    fn default() -> Self {
        Session::new()
    }
}

/// How a reference lay on the recording open (`Session::reference_held`).
pub(crate) struct ReferenceHeld {
    generation: u64,
    offset: f64,
    scale: f64,
    by: crate::compare::AlignBy,
    cut_at: Tick,
}

impl Session {
    pub fn new() -> Self {
        Session {
            doc: None,
            layout: Layout::default(),
            views: vec![WaveView {
                id: ViewId(1),
                vp: Viewport::new(0.0, 1.0, 1000.0),
                back: vec![],
                linked: true,
                follow: true,
                scroll_y: 0.0,
            }],
            focus: ViewId(1),
            time_base: TimeBase::Start,
            hover: None,
            markers_hidden: false,
            marker_anchor: None,
            tab_range: None,
            fit_rooms: vec![],
            fit_calls: 0,
            cursors: [None, None],
            selection: None,
            item: None,
            item_from: None,
            chosen: Default::default(),
            search: Search::default(),
            buses: Default::default(),
            lists: vec![ListModel::new(ListId(1))],
            snap: false,
            glitch_ticks: 0,
            lang: Lang::En,
            keymap: command::Keymap::default(),
            recording: false,
            log: vec![],
            last_error: None,
            manual: vec![],
            bus_added: false,
            hints: vec![],
            definitions: vec![],
            drafts: vec![],
            marker_stream: None,
            segment: None,
            terminals: vec![],
            deliveries: VecDeque::new(),
            run: None,
            run_ng_only: false,
            run_sort: None,
            csv_every: None,
            reference: None,
            with_beside: true,
            hover_ref: None,
            hover_of: 0,
            differences: None,
            diff_tolerance_s: None,
            diff_pairs: vec![],
            difference: None,
            disk_kept: None,
            #[cfg(feature = "native")]
            ahead: vec![],
            #[cfg(feature = "native")]
            written: None,
            auto_reload: false,
            auto_tried: None,
            capture: Default::default(),
            ask_unsaved: true,
            capture_in_tab: false,
            capture_handoff: None,
            kept_rows: vec![],
            in_rule: false,
            measures: Default::default(),
            periods: Default::default(),
            spectrum: Default::default(),
            spectrum_cache: Default::default(),
            spectrum_held: Default::default(),
            xy: Default::default(),
            xy_cache: Default::default(),
            persist: Default::default(),
            persist_cache: Default::default(),
            picked: vec![],
            chan_view: Default::default(),
            screen: Default::default(),
            pattern: Default::default(),
            delays: Default::default(),
            bands: Default::default(),
            analysis_gen: 0,
            auto: Default::default(),
            edits: Default::default(),
            clock: None,
            confirm: None,
            captured: None,
            discard_ok: None,
            quit: false,
            live_before: None,
            jobs: VecDeque::new(),
            entries: vec![],
            next_job: 0,
            next_id: 1,
            tiles: TileCache::default(),
            glitch_lines: Default::default(),
        }
    }

    /// Every command of a log applied in turn (the first error stops it).
    pub fn replay(&mut self, cmds: &[Command]) -> Result<(), String> {
        for c in cmds {
            self.apply(c.clone())?;
        }
        Ok(())
    }

    fn fresh(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id
    }

    // -----------------------------------------------------------------------------------------------------------
    // reading the state

    /// The focused wave view.
    pub fn view(&self) -> &WaveView {
        self.views.iter().find(|v| v.id == self.focus).unwrap_or(&self.views[0])
    }
    fn view_mut(&mut self) -> &mut WaveView {
        let f = self.focus;
        let i = self.views.iter().position(|v| v.id == f).unwrap_or(0);
        &mut self.views[i]
    }
    pub fn view_by(&self, id: ViewId) -> Option<&WaveView> {
        self.views.iter().find(|v| v.id == id)
    }

    /// How far a view's lanes can scroll down when the frontend shows them `room` high: to the last lane's bottom with
    /// 20 pixels below it; not at all when they are all in sight.
    pub(crate) fn lanes_scroll_max(&self, room: f32) -> f32 {
        let total: f32 = self
            .doc
            .as_ref()
            .map(|_| self.lanes().iter().map(|l| l.height).sum())
            .unwrap_or(0.0);
        if total <= room + 0.5 { 0.0 } else { total - room + 20.0 }
    }

    /// The lanes fitted to view `id`, `room` pixels high, while their scale is not set by hand (`Layout::lane_scale`
    /// None): taller, up to `layout::FIT_MAX` times their own heights, while they leave room below; never lower
    /// than their own (more lanes than fit scroll). A frontend calls it as it draws the view, with the lanes' room;
    /// nothing is undone or kept for it. True when the scale changed (draw again). Of several views side by side or
    /// one above the other the lowest is fitted: they share the scale, and each would undo the other's.
    pub fn fit_lanes(&mut self, id: ViewId, room: f32) -> bool {
        if self.layout.lane_scale.is_some() || room <= 0.0 {
            return false;
        }
        // (a view not drawn any more, behind another tab, does not count: it did not call since the others did twice)
        self.fit_calls += 1;
        let now = self.fit_calls;
        let views = &self.views;
        let late = 2 * views.len() as u64;
        self.fit_rooms
            .retain(|(v, _, at)| *v != id && now - at < late && views.iter().any(|w| w.id == *v));
        self.fit_rooms.push((id, room, now));
        let room = self.fit_rooms.iter().map(|r| r.1).fold(room, f32::min);
        self.fit_lanes_to(room)
    }

    /// The lanes fitted to `room` pixels (`fit_lanes`, whatever other views there are).
    pub(crate) fn fit_lanes_to(&mut self, room: f32) -> bool {
        let Some(d) = self.doc.as_ref() else { return false };
        // (the hidden channels' thin lanes keep their height: the room they take is not the others')
        let lanes = self.layout.lanes_at_one(d);
        let thin: f32 = lanes.iter().filter(|l| l.thin).map(|l| l.height).sum();
        let total: f32 = lanes.iter().filter(|l| !l.thin).map(|l| l.height).sum();
        if total <= 0.0 {
            return false;
        }
        // a little room left below the last lane; the heights as drawn, each rounded to a pixel (`Layout::lanes`):
        // many lanes rounded up together are higher than the scale says
        let room = room - 8.0 - thin;
        let drawn = |n: i32| -> f32 {
            let k = n as f32 / 20.0;
            lanes.iter().filter(|l| !l.thin).map(|l| (l.height * k).round()).sum()
        };
        let mut n = ((room / total).clamp(1.0, crate::layout::FIT_MAX) * 20.0).floor() as i32;
        while n > 20 && drawn(n) > room {
            n -= 1;
        }
        let k = n as f32 / 20.0;
        if (k - self.layout.fit_scale).abs() < 1e-3 {
            return false;
        }
        self.layout.fit_scale = k;
        self.tiles.clear();
        true
    }

    /// How far view `id`'s lanes are scrolled down as drawn `room` high: kept within them (lanes hidden or made
    /// lower since, a taller panel).
    pub fn lanes_scroll(&self, id: ViewId, room: f32) -> f32 {
        let y = self.view_by(id).map(|v| v.scroll_y).unwrap_or(0.0);
        y.min(self.lanes_scroll_max(room))
    }
    pub fn list(&self, id: ListId) -> Option<&ListModel> {
        self.lists.iter().find(|l| l.id == id)
    }
    fn list_mut(&mut self, id: ListId) -> Result<&mut ListModel, String> {
        self.lists
            .iter_mut()
            .find(|l| l.id == id)
            .ok_or(format!("no list {}", id.0))
    }
    pub(crate) fn doc(&self) -> Result<&Document, String> {
        self.doc.as_ref().ok_or_else(|| "no recording open".into())
    }
    pub(crate) fn doc_mut(&mut self) -> Result<&mut Document, String> {
        self.doc.as_mut().ok_or_else(|| "no recording open".into())
    }
    /// The analysis of the part, once there is one.
    pub fn analysis(&self) -> Option<&Analysis> {
        self.doc.as_ref()?.analysis.as_ref()
    }

    /// Ticks to seconds under the time base.
    pub fn axis(&self) -> TimeAxis {
        let Some(d) = &self.doc else { return TimeAxis::new(1.0) };
        let mut a = TimeAxis::new(d.tick_hz);
        match self.time_base {
            TimeBase::Start => {}
            TimeBase::Shown => a.origin = d.bounds().0 as f64,
            TimeBase::Trigger => a.origin = d.part_info().trigger_tick.unwrap_or(0) as f64,
            TimeBase::Marker(id) => a.origin = d.markers.get(id).map(|m| m.t as f64).unwrap_or(0.0),
            TimeBase::Clock => {
                if let Some(ns) = d.part_info().start_ns {
                    a.offset_s = ns as f64 * 1e-9;
                }
            }
            TimeBase::Wall => {
                if let Some(ns) = d.wall_ns() {
                    a = TimeAxis::wall(d.tick_hz, ns);
                }
            }
        }
        a
    }

    /// The pulse under the pointer (when it is over a digital line).
    pub fn hover_pulse(&self) -> Option<Pulse> {
        let (t, line) = self.hover?;
        if let Some(rl) = self.hover_ref {
            // over another recording: its pulse, its ticks turned into the main one's (`Pulse::reference`)
            let r = self.other(self.hover_of)?;
            let p = measure::pulse(&r.doc, rl, r.to_ref(t).floor() as Tick)?;
            let m = |x: Option<Tick>| x.map(|x| r.to_main(x as f64).round() as Tick);
            return Some(Pulse {
                t: t.floor() as Tick,
                prev: m(p.prev),
                next: m(p.next),
                next2: m(p.next2),
                reference: true,
                ..p
            });
        }
        measure::pulse(self.doc.as_ref()?, line?, t.floor() as Tick)
    }
    /// What lies between the cursors (when both are placed).
    pub fn cursor_measure(&self) -> Option<PairMeasure> {
        let (a, b) = (self.cursors[0]?, self.cursors[1]?);
        Some(measure::pair(self.doc.as_ref()?, a, b))
    }
    /// What the reference recording's lines did between the cursors (the cursors are on the main one's time; the
    /// measure is in the reference's own ticks: `PairMeasure::a`, `b` and `dt`, its lines' `high`).
    pub fn reference_measure(&self) -> Option<PairMeasure> {
        let (a, b) = (self.cursors[0]?, self.cursors[1]?);
        let r = self.reference.as_ref()?;
        let (ra, rb) = crate::compare::ref_span(r, a, b);
        Some(measure::pair(&r.doc, ra, rb))
    }
    /// The command for the pointer at tick t (of the main recording) and y of a view's lanes: `Hover` over the main
    /// one's lanes, `HoverReference` over the reference's.
    pub fn hover_at(&self, t: f64, y: f32) -> Command {
        let at = self.lane_at(y);
        let line = match at.as_ref().map(|(l, _)| &l.kind) {
            Some(LaneKind::RefDigital { line, .. }) => Some(*line),
            _ => None,
        };
        match (at.as_ref().and_then(|(l, _)| l.kind.of()), at) {
            (Some(0), _) => Command::HoverReference { t, line },
            (Some(of), _) => Command::HoverBeside { of, t, line },
            (None, l) => Command::Hover {
                t,
                line: l.and_then(|l| l.1),
            },
        }
    }
    /// The ticks the chosen item spans.
    pub fn item_span(&self) -> Option<(Tick, Tick)> {
        let s = self.item?;
        let it = self.analysis()?.layer(s.claim, s.layer)?.track.item(s.row);
        Some((it.s, it.e))
    }

    /// Each job's state and progress.
    pub fn jobs(&self) -> Vec<JobInfo> {
        self.entries
            .iter()
            .map(|e| {
                let mut i = e.info.clone();
                if i.state == JobState::Running || i.state == JobState::Pending {
                    i.progress = e.ctl.progress();
                }
                i
            })
            .collect()
    }
    /// Whether jobs are queued or running.
    pub fn busy(&self) -> bool {
        self.entries
            .iter()
            .any(|e| matches!(e.info.state, JobState::Pending | JobState::Running))
    }
    /// The progress of a kind of job, 0 to 1 (1 when there is none).
    pub fn progress(&self, kind: JobKind) -> f64 {
        let v: Vec<f64> = self
            .entries
            .iter()
            .filter(|e| e.info.kind == kind && !matches!(e.info.state, JobState::Cancelled))
            .map(|e| {
                if e.info.state == JobState::Done {
                    1.0
                } else {
                    e.ctl.progress()
                }
            })
            .collect();
        if v.is_empty() {
            1.0
        } else {
            v.iter().sum::<f64>() / v.len() as f64
        }
    }

    /// The open run's verification while it runs: how far, 0 to 1 (None: none running).
    pub fn run_progress(&self) -> Option<f64> {
        Some(self.verify_entry()?.ctl.progress())
    }

    /// The open run's verification while it runs: the expected sections judged and in all (None: none running, or
    /// not counted yet).
    pub fn run_sections_judged(&self) -> Option<(usize, usize)> {
        self.verify_entry()?.ctl.count()
    }

    fn verify_entry(&self) -> Option<&JobEntry> {
        self.entries
            .iter()
            .find(|e| e.info.kind == JobKind::Verify && matches!(e.info.state, JobState::Pending | JobState::Running))
    }

    /// The reference's analysis, once there is one (its claims: `Reference::doc`'s; their items on its own ticks,
    /// `Reference::to_main` puts them on the main one's time).
    pub fn reference_analysis(&self) -> Option<&Analysis> {
        self.reference.as_ref()?.doc.analysis.as_ref()
    }

    /// An annotation of a lane (`LaneKind::Ann`, or the reference's `RefAnn`): its text, where it starts and ends on
    /// the main recording's time (ticks; the reference's put there through the alignment) and its status.
    pub fn lane_item(&self, kind: &LaneKind, row: usize) -> Option<(String, f64, f64, crate::ann::Status)> {
        // main tick = offset + scale × the layer's tick
        let (l, offset, scale) = match *kind {
            LaneKind::Ann { claim, layer } => (self.analysis()?.layer(claim, layer)?, 0.0, 1.0),
            LaneKind::RefAnn { of, claim, layer } => {
                let r = self.other(of)?;
                (r.doc.analysis.as_ref()?.layer(claim, layer)?, r.offset, r.scale)
            }
            _ => return None,
        };
        let to_main = |t: f64| offset + scale * t;
        if row >= l.len() {
            return None;
        }
        let it = l.track.item(row);
        Some((
            l.track.text(row).to_string(),
            to_main(it.s as f64),
            to_main(it.e as f64),
            it.status,
        ))
    }

    /// The rows of bus `claim` that can be on the waveform (the first `Layout::ann_layers` of its rows), each with
    /// whether it is shown: what the bus's details list with a tick each (`Command::HideRow`).
    pub fn bus_rows(&self, claim: usize) -> Vec<crate::rows::BusRow> {
        let Some(c) = self.analysis().and_then(|a| a.claims.get(claim)) else {
            return vec![];
        };
        let hidden = self.layout.hidden_rows_of(c);
        crate::rows::rows_of(c)
            .iter()
            .take(self.layout.ann_layers)
            .map(|r| crate::rows::BusRow {
                key: r.key.clone(),
                label: crate::rows::row_label(c, r, self.lang),
                shown: !hidden.contains(&r.key),
            })
            .collect()
    }

    /// The eye of a bus row's label: what it says ("Hide I2C bits") and what a press does. None: not a bus's row.
    pub fn row_eye(&self, lane: &crate::layout::Lane) -> Option<(String, Command)> {
        let LaneKind::Ann { claim, .. } = lane.kind else {
            return None;
        };
        if lane.row.is_empty() {
            return None;
        }
        let c = self.analysis()?.claims.get(claim)?;
        // (a row's label has its bus's name in front, or not: "UART bytes")
        let bus = crate::lane_info::protocol_name(&c.protocol);
        let name = if lane.label.starts_with(&bus) {
            lane.label.clone()
        } else {
            format!("{bus} {}", lane.label)
        };
        Some((
            crate::plan::fill(crate::text::tr("rows.hide", self.lang), &[("row", name)]),
            Command::HideRow {
                claim,
                row: lane.row.clone(),
                hidden: true,
            },
        ))
    }

    /// The "+N" of a bus's first row, while rows of it are hidden: as it is written, what it says ("2 rows hidden.
    /// Press to show") and what a press does.
    pub fn row_more(&self, lane: &crate::layout::Lane) -> Option<(String, String, Command)> {
        let LaneKind::Ann { claim, .. } = lane.kind else {
            return None;
        };
        (lane.more > 0).then(|| {
            (
                format!("+{}", lane.more),
                crate::plan::fill(crate::text::tr("rows.more", self.lang), &[("n", lane.more.to_string())]),
                Command::ShowRows { claim: Some(claim) },
            )
        })
    }

    /// The item of an annotation lane at tick `t` as the lane is drawn in view `vp` (a press there chooses it): of
    /// an I2C bus's one row the word, the START / STOP or the transaction (`rows::hit`), of another its layer's.
    pub fn ann_hit(&self, kind: &LaneKind, t: Tick, vp: &Viewport) -> Option<ItemRef> {
        let LaneKind::Ann { claim, layer } = *kind else {
            return None;
        };
        crate::rows::hit(self.analysis()?.claims.get(claim)?, claim, layer, t, vp)
    }

    /// A claim's lines named by their roles (`Command::NameByRoles`).
    fn name_by_roles(&mut self, i: usize) -> Result<(), String> {
        let c = self.analysis().and_then(|a| a.claims.get(i)).ok_or("no such bus")?;
        let named: Vec<(String, String)> = c
            .roles
            .iter()
            .map(|(r, l)| (l.clone(), crate::plan::role_name(&c.protocol, r)))
            .collect();
        for (line, base) in named {
            let used = |n: &str| {
                self.layout
                    .channels
                    .iter()
                    .any(|c| c.key != line && c.shown_name() == n)
            };
            let name = std::iter::once(base.clone())
                .chain((2..).map(|k| format!("{base}{k}")))
                .find(|n| !used(n))
                .unwrap_or(base);
            if let Some(s) = self.layout.style_mut(&line) {
                s.label = (name != line).then_some(name);
            }
        }
        Ok(())
    }

    /// Where a row of the summary leads (`Command::ShowSummaryTarget`): a bus's first item in the waveform and the
    /// first results list; a loss's place (the start of the part after it, or the end of the part it ended); a tick
    /// with cursor A on it.
    fn show_summary_target(&mut self, t: crate::summary::Target) -> Result<(), String> {
        use crate::summary::Target;
        match t {
            Target::Bus { claim } => {
                let a = self.analysis().ok_or("no analysis")?;
                let c = a.claims.get(claim).ok_or("no such bus")?;
                if c.layers.is_empty() {
                    return Err("the bus has no items".into());
                }
                if let Some(l) = self.lists.first().map(|l| l.id) {
                    self.apply(Command::ListShow {
                        list: l,
                        claim,
                        layer: 0,
                    })?;
                }
                let item = crate::search::ItemRef {
                    claim,
                    layer: 0,
                    row: 0,
                };
                self.select_item(item, None, false)?;
            }
            Target::Findings { claim } => {
                let a = self.analysis().ok_or("no analysis")?;
                let c = a.claims.get(claim).ok_or("no such bus")?;
                let layer = c
                    .layers
                    .iter()
                    .position(|l| l.name == crate::findings::LAYER)
                    .ok_or("nothing found on the bus")?;
                if let Some(list) = self.lists.first().map(|l| l.id) {
                    self.apply(Command::ListShow { list, claim, layer })?;
                }
                self.select_item(crate::search::ItemRef { claim, layer, row: 0 }, None, false)?;
            }
            Target::Section { path, capture } => {
                let r = self.run.as_ref().ok_or("no test run open")?;
                let i = r
                    .sections
                    .iter()
                    .position(|s| s.path == path && s.file.is_some() && (capture.is_none() || s.file == capture))
                    .ok_or("no such section on a capture")?;
                self.apply(Command::ShowSection(i))?;
            }
            Target::Loss { index } => {
                let d = self.doc()?;
                let loss = d.losses.get(index).ok_or("no such loss")?;
                // the part after it, else the last part, at its end
                let after = d.parts.iter().position(|p| p.number as i64 > loss.after_part);
                let (part, at_end) = match after {
                    Some(i) => (i, false),
                    None => (d.parts.len().saturating_sub(1), true),
                };
                if part != d.part {
                    self.apply(Command::OpenPart(part))?;
                }
                let n = self.doc()?.n_ticks;
                let t = if at_end { n.saturating_sub(1) } else { 0 };
                self.cursors[0] = Some(t);
                self.apply(Command::CenterOn { t: t as f64 })?;
            }
            Target::Tick { tick } => {
                self.cursors[0] = Some(tick);
                self.apply(Command::CenterOn { t: tick as f64 })?;
            }
        }
        Ok(())
    }

    /// Whether the analysis of the recording open is queued or running (analyze or decode).
    pub fn analysing(&self) -> bool {
        let Some(g) = self.doc.as_ref().map(|d| d.generation) else {
            return false;
        };
        self.entries.iter().any(|e| {
            e.generation == g
                && matches!(e.info.kind, JobKind::Analysis | JobKind::Decode)
                && matches!(e.info.state, JobState::Pending | JobState::Running)
        })
    }

    /// Whether the reference's analysis is queued or running.
    pub fn reference_analysing(&self) -> bool {
        let Some(g) = self.reference.as_ref().map(|r| r.doc.generation) else {
            return false;
        };
        self.entries.iter().any(|e| {
            e.generation == g
                && matches!(e.info.kind, JobKind::Analysis | JobKind::Decode)
                && matches!(e.info.state, JobState::Pending | JobState::Running)
        })
    }

    /// A line of the main recording, or of the reference, as the lists of the comparison write it: by its own name (the
    /// one the two are paired by), a digital line made of a voltage by what it is ("CS digital").
    pub fn compared_name(&self, key: &str, reference: bool) -> String {
        match self.reference.as_ref().filter(|_| reference) {
            Some(r) => r.full_name(key, &self.layout, self.lang),
            None if self.layout.made_of(key).is_some() => self.layout.full_name(key, self.lang),
            None => key.to_string(),
        }
    }
    /// What a difference is on: the line, or both where they have other names.
    pub fn difference_name(&self, x: &crate::compare::Difference) -> String {
        let main = self.compared_name(&x.name, false);
        if x.ref_name.is_empty() || x.ref_name == x.name {
            return main;
        }
        format!("{main} – {}", self.compared_name(&x.ref_name, true))
    }
    /// Each digital line of the main recording and the reference's line its differences are found against: the one
    /// the user paired with it (`Command::SetDiffPair`), else the one of the same name (empty without both).
    pub fn diff_pairs(&self) -> Vec<crate::compare::DiffPair> {
        let (Some(d), Some(r)) = (&self.doc, &self.reference) else {
            return vec![];
        };
        d.lines
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let set = self
                    .diff_pairs
                    .iter()
                    .find(|(m, x)| *m == l.name && x.as_ref().is_none_or(|x| r.doc.line_index(x).is_some()));
                let (reference, by_name) = match set {
                    Some((_, x)) => (x.clone(), false),
                    None => (r.doc.line_index(&l.name).map(|_| l.name.clone()), true),
                };
                let ref_line = reference.as_deref().and_then(|x| r.doc.line_index(x));
                crate::compare::DiffPair {
                    main: l.name.clone(),
                    line: i,
                    reference,
                    ref_line,
                    by_name,
                }
            })
            .collect()
    }

    /// The overview at `width` pixels (with the run's NG sections on this recording).
    pub fn overview(&self, width: usize) -> Option<Overview> {
        let d = self.doc.as_ref()?;
        let vps: Vec<Viewport> = self.views.iter().map(|v| v.vp).collect();
        let (lo, hi) = d.bounds();
        let mut o = Overview::build(d, width, (lo, hi), &self.search.ticks, self.selection, &vps, &|m| {
            self.marker_drawn(m)
        });
        let fit = Viewport::fit_in(lo, hi, o.width as f32);
        for (_, s) in self.run_sections() {
            if s.status == crate::run::RunStatus::Ng {
                let (a, b) = s.window.unwrap_or((0, d.n_ticks));
                let x0 = fit.x_of(a as f64);
                o.marks.push(crate::overview::Mark::new(
                    x0,
                    fit.x_of(b as f64).max(x0 + 1.0),
                    crate::overview::MarkKind::Ng,
                ));
            }
        }
        let others = self
            .others()
            .map(|(_, r)| crate::overview::RefOverview::build(r, &fit, o.width));
        o.reference = others.reduce(|a, b| a.with(b));
        o.ring_kept = self.ring_kept().map(|(a, b)| (fit.x_of(a as f64), fit.x_of(b as f64)));
        // the failures of the measurements' limits, each at least a pixel (many in a pixel: one mark)
        if let Some(t) = self.measures.table.as_ref().filter(|_| self.measures.on) {
            let mut last: Option<(f32, f32)> = None;
            for f in &t.fails {
                // a value of the whole range: a mark where it is shown (its start, an analog extreme's sample)
                let (a, b) = if (f.t0, f.t1) == t.range {
                    (f.at, f.at)
                } else {
                    (f.t0, f.t1)
                };
                let x0 = fit.x_of(a as f64);
                let x1 = fit.x_of(b as f64).max(x0 + 1.0);
                if last.is_some_and(|(a, b)| x0 >= a && x1 <= b) {
                    continue;
                }
                last = Some((x0.floor(), x1.ceil()));
                o.marks
                    .push(crate::overview::Mark::new(x0, x1, crate::overview::MarkKind::Limit));
            }
        }
        // the pattern's hits, each at least a pixel (many in a pixel: one mark)
        if let Some(f) = &self.pattern.found {
            let mut last: Option<(f32, f32)> = None;
            for h in &f.hits {
                let x0 = fit.x_of(h.t0 as f64);
                let x1 = fit.x_of(h.t1 as f64).max(x0 + 1.0);
                if last.is_some_and(|(a, b)| x0 >= a && x1 <= b) {
                    continue;
                }
                last = Some((x0.floor(), x1.ceil()));
                o.marks
                    .push(crate::overview::Mark::new(x0, x1, crate::overview::MarkKind::Pattern));
            }
        }
        // the differences of the two, each at least a pixel (many in a pixel: one mark)
        if let Some(df) = &self.differences {
            let mut last: Option<(f32, f32)> = None;
            for x in &df.items {
                let x0 = fit.x_of(x.t0 as f64);
                let x1 = fit.x_of(x.t1 as f64).max(x0 + 1.0);
                if last.is_some_and(|(a, b)| x0 >= a && x1 <= b) {
                    continue;
                }
                last = Some((x0.floor(), x1.ceil()));
                o.marks.push(crate::overview::Mark::new(
                    x0,
                    x1,
                    crate::overview::MarkKind::Difference,
                ));
            }
        }
        Some(o)
    }

    /// The file name of the recording open (the name a run's captures go by).
    pub fn file_name(&self) -> Option<String> {
        let d = self.doc.as_ref()?;
        match &d.source {
            #[cfg(feature = "native")]
            crate::document::Source::Path(p) => p.file_name().map(|n| n.to_string_lossy().to_string()),
            _ => Some(d.title.clone()),
        }
    }

    /// The run's sections on the recording open (their index in `RunView::sections`), in time order; with no run
    /// open, the verdicts the recording keeps (`Document::verdicts`, `wireskein verify --mark`: their index there).
    pub fn run_sections(&self) -> Vec<(usize, &crate::run::RunSection)> {
        let Some(d) = &self.doc else {
            return vec![];
        };
        let part = d.part_number();
        let mut v: Vec<(usize, &crate::run::RunSection)> = match &self.run {
            Some(run) => {
                let Some(file) = self.file_name() else {
                    return vec![];
                };
                run.sections
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| s.file.as_deref() == Some(file.as_str()) && s.part == part)
                    .collect()
            }
            None => d.verdicts.iter().enumerate().filter(|(_, s)| s.part == part).collect(),
        };
        v.sort_by_key(|(_, s)| s.window.map(|w| w.0).unwrap_or(0));
        v
    }
    /// The verdicts the recording keeps (`Document::verdicts`, every part's) as the rows of a table: a check of a
    /// section a row, a section of no checks a row of its own; only those of NG with `run_ng_only`. In the file's
    /// order (by part, then time), unless sorted by a column (`run_sort`).
    pub fn verdict_rows(&self) -> Vec<VerdictRow> {
        let Some(d) = &self.doc else {
            return vec![];
        };
        let axis = self.axis();
        let mut rows = vec![];
        for (i, v) in d.verdicts.iter().enumerate() {
            let k = d.part_of_number(v.part);
            let here = k == Some(d.part);
            let (a, b) = v.window.unwrap_or((0, 0));
            // on another part: its own time from its start
            let at = if here {
                axis.label(a as f64)
            } else {
                crate::time::fmt_time(a as f64 / d.tick_hz)
            };
            let length = axis.duration((b - a) as f64);
            let mut row = |status: RunStatus, check: &str, reason: &str| {
                if !self.run_ng_only || status == RunStatus::Ng {
                    rows.push(VerdictRow {
                        section: i,
                        part: v.part,
                        here,
                        at: at.clone(),
                        length: length.clone(),
                        t0: a,
                        ticks: b.saturating_sub(a),
                        path: v.path.clone(),
                        section_status: v.status,
                        status,
                        check: check.into(),
                        reason: reason.into(),
                    });
                }
            };
            if v.checks.is_empty() {
                row(v.status, "", "");
            }
            for c in &v.checks {
                row(c.status, &c.check, &c.reason);
            }
        }
        crate::run::sort_rows(&mut rows, self.run_sort, |r, c| r.key(c));
        rows
    }

    /// The run's results as its table lists them: only those of NG with `run_ng_only`, sorted by a column if asked
    /// (`run_sort`; else in the run's order).
    pub fn run_results(&self) -> Vec<&crate::run::RunResult> {
        let Some(r) = &self.run else { return vec![] };
        let mut rows: Vec<_> = r
            .results
            .iter()
            .filter(|x| !self.run_ng_only || x.status == crate::run::RunStatus::Ng)
            .collect();
        crate::run::sort_rows(&mut rows, self.run_sort, |r, c| r.key(c));
        rows
    }

    /// A run open on a recording that keeps verdicts of its own (`verify --mark`): the run's results on it beside
    /// them, by section and check (`run::compare_rows`; `CompareRow::differs` tells where they are not the same);
    /// empty when either is missing.
    pub fn run_vs_recorded(&self) -> Vec<crate::run::CompareRow> {
        let (Some(r), Some(d)) = (&self.run, &self.doc) else {
            return vec![];
        };
        if d.verdicts.is_empty() {
            return vec![];
        }
        let Some(file) = self.file_name() else { return vec![] };
        crate::run::compare_rows(&r.results, &file, &d.verdicts)
    }

    /// The sections shown are the recording's own verdicts (no run open, and it keeps some: `run_sections`).
    pub fn sections_recorded(&self) -> bool {
        self.run.is_none() && self.doc.as_ref().is_some_and(|d| !d.verdicts.is_empty())
    }
    /// The whole recording's parts, gaps and losses along `width` pixels.
    pub fn part_strip(&self, width: f32) -> Option<PartStrip> {
        Some(PartStrip::build(self.doc.as_ref()?, width))
    }

    /// Whether the lists below the waveform are unfolded now: as they were left, or with no recording open only once
    /// asked for (the start screen's steps have the height).
    pub fn lists_open(&self) -> bool {
        if self.doc.is_some() {
            self.screen.bottom_open
        } else {
            self.screen.start_open
        }
    }

    /// The commands matching a palette query, in the session's language.
    pub fn palette(&self, query: &str) -> Vec<command::PaletteEntry> {
        command::palette(query, self.lang, &self.keymap)
    }
    /// The command a key calls, in the session's context.
    pub fn command_for_key(&self, k: &command::KeyChord) -> Option<Command> {
        let id = self.keymap.lookup(k)?;
        let c = self.command_for(&id.0)?;
        // the zoom by its key, the pointer over the waveform: about the pointer, as the wheel's (`ZoomAt`). A
        // button's (`ZoomIn` / `ZoomOut` as they are) keeps the view's left edge (docs/design.md §6)
        let factor = match c {
            Command::ZoomIn => 2.0,
            Command::ZoomOut => 0.5,
            _ => return Some(c),
        };
        let v = self.view().vp;
        let x = self.hover.map(|h| v.x_of(h.0)).filter(|x| (0.0..=v.width).contains(x));
        Some(match x {
            Some(x) => Command::ZoomAt { x, factor },
            None => c,
        })
    }

    /// The tick a command at "here" means: the pointer, else the focused view's centre.
    fn here(&self) -> f64 {
        self.hover.map(|h| h.0).unwrap_or_else(|| {
            let v = self.view().vp;
            v.t_of(v.width / 2.0)
        })
    }
    fn hover_line(&self) -> usize {
        self.hover.and_then(|h| h.1).unwrap_or(0)
    }
    fn glitch_width(&self) -> Tick {
        if self.glitch_ticks > 0 {
            return self.glitch_ticks;
        }
        let hz = self.doc.as_ref().map(|d| d.tick_hz).unwrap_or(1e9);
        ((hz * 100e-9).round() as Tick).max(2)
    }

    /// The command of a catalogue id, in the session's context (the pointer, the focused view and list).
    pub fn command_for(&self, id: &str) -> Option<Command> {
        let list = self.lists.first().map(|l| l.id);
        let part = self.doc.as_ref().map(|d| d.part).unwrap_or(0);
        Some(match id {
            "app.palette" => Command::Ui(UiAction::OpenPalette),
            "app.keys" => Command::Ui(UiAction::ShowKeys),
            "app.settings" => Command::Ui(UiAction::Settings),
            "app.open" => Command::Ui(UiAction::OpenFile),
            // a capture in memory, another format's file: asked where at its first save; else its markers, notes, hints and layout written
            // into its file (or, opened from bytes, the file given back)
            "app.save" if self.doc.is_none() => return None,
            "app.save" if self.asks_path() => Command::Ui(UiAction::SaveRecording),
            "app.save" => Command::SaveMarkers,
            "app.summary" => Command::Ui(UiAction::ShowSummary),
            "app.theme" => Command::Ui(UiAction::ToggleTheme),
            // the languages in the settings' order, around (the settings list them all)
            "app.lang_next" => {
                let all: Vec<Lang> = Lang::all().collect();
                let at = all.iter().position(|l| *l == self.lang).unwrap_or(0);
                Command::SetLang(all[(at + 1) % all.len()])
            }
            "file.close" => Command::Close,
            "app.open_run" => Command::Ui(UiAction::OpenRun),
            "app.capture" => Command::Ui(UiAction::Capture),
            "reference.open" => Command::Ui(UiAction::OpenReference),
            "reference.close" => Command::CloseReference,
            "reference.align" => Command::AlignReference(crate::compare::AlignBy::Auto),
            "reference.save" => Command::SaveReferenceAlignment,
            "file.reload" => Command::Reload,
            "reference.next_diff" => Command::NextDifference,
            "reference.prev_diff" => Command::PrevDifference,
            // (F5 starts, or says why it cannot and shows the setting to put right: it never opens a panel instead;
            // `Session::capture_blocked`, `CaptureModel::nudge`)
            "capture.start" => Command::Capture(CaptureCmd::Start),
            "capture.new" => Command::NewCapture {
                source: None,
                preset: None,
            },
            "capture.demo" => Command::Capture(CaptureCmd::TryDemo),
            "analysis.use_for_capture" => Command::UseForCapture,
            "capture.stop" => Command::Capture(CaptureCmd::Stop),
            "capture.force" => Command::Capture(CaptureCmd::ForceTrigger),
            "capture.repeat" => Command::Capture(CaptureCmd::RepeatLast),
            "capture.refresh" => Command::Capture(CaptureCmd::Refresh),
            "analysis.manual" => Command::Ui(UiAction::AddAnalysis),
            "run.next_ng" => Command::NextNg,
            "run.prev_ng" => Command::PrevNg,
            "export.png" => Command::Ui(UiAction::ExportPng),
            "export.range" => Command::Ui(UiAction::ExportRange),
            "export.csv" => Command::ExportCsv,
            "export.svg_light" => Command::ExportPicture {
                theme: crate::picture::Theme::Light,
            },
            "export.svg_dark" => Command::ExportPicture {
                theme: crate::picture::Theme::Dark,
            },
            "export.svg_mono" => Command::ExportPicture {
                theme: crate::picture::Theme::Mono,
            },
            "file.next_part" => Command::OpenPart(part + 1),
            "file.prev_part" => Command::OpenPart(part.checked_sub(1)?),
            "analysis.run" => Command::Analyze {
                hints: self.analysis_hints(),
            },
            "analysis.range" => Command::AnalyzeRange {
                range: Some(self.selection?),
            },
            "analysis.whole" => Command::AnalyzeRange { range: None },
            "analysis.export" => Command::ExportAnalysis,
            "analysis.save_annotations" => Command::SaveAnnotations,
            "analysis.clear_hints" => Command::ClearHints,
            "analysis.settings" => Command::Ui(UiAction::AnalysisSettings),
            "terminal.add" => Command::Ui(UiAction::AddTerminal),
            "job.cancel_all" => Command::CancelAllJobs,
            "view.zoom_in" => Command::ZoomIn,
            "view.zoom_out" => Command::ZoomOut,
            "view.fit" => Command::Fit,
            "view.lanes_taller" => Command::SetLaneScale {
                scale: Some(crate::layout::lane_step(self.layout.scale(), true)),
            },
            "view.lanes_shorter" => Command::SetLaneScale {
                scale: Some(crate::layout::lane_step(self.layout.scale(), false)),
            },
            "view.lanes_fit" => Command::SetLaneScale { scale: None },
            "view.hidden_out" => Command::OmitHidden(!self.layout.omit_hidden),
            "view.read_marks" => Command::ReadMarks(self.layout.read_marks_off),
            "view.findings" => Command::Findings(self.layout.findings_off),
            "view.show_hidden" => Command::EditChannels {
                keys: self.layout.hidden_keys(),
                edit: crate::chantable::ChanEdit::Shown(true),
            },
            "view.autoset" => Command::Autoset,
            "view.back" => Command::ViewBack,
            "view.pan_left" => Command::Pan {
                px: -self.view().vp.width * PAN_STEP,
            },
            "view.pan_right" => Command::Pan {
                px: self.view().vp.width * PAN_STEP,
            },
            "view.page_left" => Command::PageLeft,
            "view.page_right" => Command::PageRight,
            "view.zoom_range" => Command::ZoomToRange,
            "range.narrow" => Command::Narrow(crate::range::RangeFrom::Auto),
            "range.whole" => Command::ShowWhole,
            "range.narrow_active" => Command::Narrow(crate::range::RangeFrom::Active),
            "range.open_tab" => Command::OpenRangeTab(crate::range::RangeFrom::Auto),
            "export.by_markers" => Command::Ui(UiAction::ExportByMarkers),
            "marker.from_range" => {
                let (t0, t1) = self.selection.filter(|(a, b)| a != b)?;
                Command::AddSpanMarker { t0, t1, name: None }
            }
            // the marker chosen, else the one nearest the pointer (or the view's centre)
            "marker.select" => {
                let id = match self.subject() {
                    crate::detail::Subject::Marker(id) => id,
                    _ => {
                        let here = self.here().round() as Tick;
                        let d = self.doc.as_ref()?;
                        d.markers
                            .iter()
                            .filter(|m| self.marker_drawn(m))
                            .min_by_key(|m| (m.t - here).abs())?
                            .id
                    }
                };
                Command::SelectFrom(crate::range::RangeFrom::Marker(id))
            }
            "marker.hide_all" => Command::HideMarkers(!self.markers_hidden),
            "marker.show_all" => Command::ShowMarkers,
            // the row of the item chosen (None: none chosen), every hidden row (None: none hidden)
            "lanes.row_hide" => {
                let it = self.item?;
                let c = self.analysis()?.claims.get(it.claim)?;
                let row = crate::rows::rows_of(c).into_iter().find(|r| match r.kind {
                    crate::rows::RowKind::Layer(li) => li == it.layer,
                    crate::rows::RowKind::Merged(m) => m.has(it.layer),
                })?;
                Command::HideRow {
                    claim: it.claim,
                    row: row.key,
                    hidden: true,
                }
            }
            "lanes.rows_show" => {
                if self.layout.hidden_rows.is_empty() {
                    return None;
                }
                Command::ShowRows { claim: None }
            }
            "time.shown" => Command::SetTimeBase(TimeBase::Shown),
            "range.crop" => Command::CropToRange,
            "range.delete_before" => Command::DeleteBefore,
            "range.delete_after" => Command::DeleteAfter,
            "range.crop_view" => Command::CropToView,
            "view.add" => Command::AddView,
            "time.start" => Command::SetTimeBase(TimeBase::Start),
            "time.trigger" => Command::SetTimeBase(TimeBase::Trigger),
            "time.marker" => {
                let here = self.here() as Tick;
                let m = self.doc.as_ref()?.markers.iter().min_by_key(|m| (m.t - here).abs())?;
                Command::SetTimeBase(TimeBase::Marker(m.id))
            }
            "time.clock" => Command::SetTimeBase(TimeBase::Clock),
            "time.wall" => Command::SetTimeBase(TimeBase::Wall),
            "cursor.a" => Command::CursorHere(Cursor::A),
            "cursor.b" => Command::CursorHere(Cursor::B),
            "cursor.clear" => Command::ClearCursors,
            "marker.add" => Command::AddMarker { t: None, name: None },
            "callout.add" => Command::AddCallout {
                t: None,
                line: None,
                text: String::new(),
                range: None,
            },
            "callout.add_range" => Command::AddCallout {
                t: None,
                line: None,
                text: String::new(),
                range: Some(self.selection?),
            },
            "marker.next" => Command::NextMarker,
            "marker.prev" => Command::PrevMarker,
            "marker.snap" => Command::SetSnap(!self.snap),
            "file.auto_reload" => Command::SetAutoReload(!self.auto_reload),
            "marker.save" => Command::SaveMarkers,
            "error.next" => Command::NextError,
            "error.prev" => Command::PrevError,
            "search.focus" => Command::Ui(UiAction::FocusSearch),
            "search.next" => Command::SearchNext,
            "search.prev" => Command::SearchPrev,
            "edge.next" => Command::NextEdge {
                line: None,
                kind: EdgeKind::Any,
            },
            "edge.prev" => Command::PrevEdge {
                line: None,
                kind: EdgeKind::Any,
            },
            "edge.next_rising" => Command::NextEdge {
                line: None,
                kind: EdgeKind::Rising,
            },
            "edge.next_falling" => Command::NextEdge {
                line: None,
                kind: EdgeKind::Falling,
            },
            "glitch.next" => Command::NextGlitch {
                line: None,
                max_ticks: self.glitch_width(),
            },
            "glitch.prev" => Command::PrevGlitch {
                line: None,
                max_ticks: self.glitch_width(),
            },
            "range.clear" => Command::ClearRange,
            "list.add" => Command::AddList,
            "list.layer_next" => self.list_layer_step(list?, 1)?,
            "list.layer_prev" => self.list_layer_step(list?, -1)?,
            "list.detach" => Command::Ui(UiAction::DetachList),
            "list.copy" => Command::CopyTable { list: list? },
            "list.export_csv" => Command::ExportTable {
                list: list?,
                format: TableFormat::Csv,
            },
            "list.export_json" => Command::ExportTable {
                list: list?,
                format: TableFormat::Json,
            },
            "radix.hex" => Command::SetRadix(Radix::Hex),
            "radix.dec" => Command::SetRadix(Radix::Dec),
            "radix.bin" => Command::SetRadix(Radix::Bin),
            "radix.ascii" => Command::SetRadix(Radix::Ascii),
            "view.time" => Command::Ui(UiAction::FocusViewTime),
            "stats.show" => Command::Ui(UiAction::ShowStats),
            "periods.show" => Command::Ui(UiAction::ShowPeriods),
            "spectrum.show" => Command::Ui(UiAction::ShowSpectrum),
            "xy.show" => Command::Ui(UiAction::ShowXy),
            "persist.show" => Command::Ui(UiAction::ShowPersist),
            "auto.show" => Command::Ui(UiAction::ShowAuto),
            "edit.undo" => Command::Undo,
            "edit.redo" => Command::Redo,
            "mask.undo" => Command::Persist(crate::persist::PersistCmd::Mask(crate::mask::MaskCmd::Undo)),
            "mask.redo" => Command::Persist(crate::persist::PersistCmd::Mask(crate::mask::MaskCmd::Redo)),
            "periods.next_outlier" => Command::Periods(crate::stats::PeriodCmd::NextOutlier),
            "stats.next_fail" => Command::Measure(crate::stats::MeasureCmd::NextFail),
            "stats.prev_fail" => Command::Measure(crate::stats::MeasureCmd::PrevFail),
            "delays.show" => Command::Ui(UiAction::ShowDelays),
            "tab.rename" => Command::Ui(UiAction::RenameTab),
            "tab.detach" => Command::Ui(UiAction::DetachTab),
            "stats.export_csv" => Command::ExportTool {
                table: crate::tables::ToolTable::Measures,
                format: TableFormat::Csv,
            },
            "stats.export_fails_csv" => Command::ExportTool {
                table: crate::tables::ToolTable::LimitFails,
                format: TableFormat::Csv,
            },
            "periods.export_csv" => Command::ExportTool {
                table: crate::tables::ToolTable::Periods,
                format: TableFormat::Csv,
            },
            "delays.export_csv" => Command::ExportTool {
                table: crate::tables::ToolTable::Delays,
                format: TableFormat::Csv,
            },
            "pattern.export_csv" => Command::ExportTool {
                table: crate::tables::ToolTable::PatternHits,
                format: TableFormat::Csv,
            },
            "bands.limits" | "bands.pattern" | "bands.delays" => {
                let kind = match id {
                    "bands.limits" => crate::bands::BandKind::Limits,
                    "bands.pattern" => crate::bands::BandKind::Pattern,
                    _ => crate::bands::BandKind::Delays,
                };
                Command::SetBands {
                    kind,
                    on: !self.bands.get(kind),
                }
            }
            "pattern.show" => Command::Ui(UiAction::ShowPattern),
            "pattern.next" => Command::Pattern(crate::pattern::PatternCmd::Next),
            "pattern.prev" => Command::Pattern(crate::pattern::PatternCmd::Prev),
            "pattern.mark_hits" => Command::Pattern(crate::pattern::PatternCmd::Mark),
            "tab.new" => Command::Ui(UiAction::NewTab),
            "tab.close" => Command::Ui(UiAction::CloseTab),
            "tab.next" => Command::Ui(UiAction::NextTab),
            "tab.prev" => Command::Ui(UiAction::PrevTab),
            _ => return None,
        })
    }

    // -----------------------------------------------------------------------------------------------------------
    // jobs

    pub(crate) fn queue(&mut self, mut job: Job) -> JobId {
        // a reading asked for takes the place of the one before it, not yet done: were both to run, the one that ends
        // last would be what is shown (a whole recording's, after its range's)
        let reads = |k: JobKind| matches!(k, JobKind::Analysis | JobKind::Decode);
        if reads(job.kind) {
            let before: Vec<JobId> = (self.entries.iter())
                .filter(|e| e.generation == job.generation && reads(e.info.kind))
                .filter(|e| matches!(e.info.state, JobState::Pending | JobState::Running))
                .map(|e| e.info.id)
                .collect();
            for id in before {
                self.cancel_quietly(id);
            }
        }
        self.next_job += 1;
        job.id = JobId(self.next_job);
        self.entries.push(JobEntry {
            info: JobInfo {
                id: job.id,
                kind: job.kind,
                label: job.label.clone(),
                state: JobState::Pending,
                progress: 0.0,
            },
            ctl: job.ctl.clone(),
            generation: job.generation,
        });
        let id = job.id;
        self.jobs.push_back(job);
        id
    }
    fn entry(&mut self, id: JobId) -> Option<&mut JobEntry> {
        self.entries.iter_mut().find(|e| e.info.id == id)
    }

    /// Up to `max_steps` steps of the queued jobs, round in turn; a job done is finished here. True while work is
    /// left. For a frontend without threads (the web), called in its frame with a budget it can afford.
    pub fn step_jobs(&mut self, max_steps: usize) -> bool {
        for _ in 0..max_steps {
            let Some(mut job) = self.jobs.pop_front() else { break };
            if let Some(e) = self.entry(job.id) {
                e.info.state = JobState::Running;
            }
            if job.step() {
                self.jobs.push_back(job);
            } else {
                self.finish_job(job);
            }
        }
        !self.jobs.is_empty()
    }

    /// The next queued job, for the frontend to run on a thread of its own (`Job::run`) and give back with
    /// `finish_job`.
    pub fn take_job(&mut self) -> Option<Job> {
        let job = self.jobs.pop_front()?;
        if let Some(e) = self.entry(job.id) {
            e.info.state = JobState::Running;
        }
        Some(job)
    }

    /// The next queued job that can run apart from the session (`Job::request`), with its request: the web runs
    /// analyze and decode in a worker of its own (`Document::job_document` there, `job::output_of` here) and gives
    /// the job back with `finish_job_with`. The other jobs stay queued.
    pub fn take_remote_job(&mut self) -> Option<(Job, serde_json::Value)> {
        self.take_remote_job_if(|_| true)
    }

    /// As `take_remote_job`, of the jobs `which` picks (the web hands out summaries only when it has workers for
    /// them).
    pub fn take_remote_job_if(&mut self, which: impl Fn(&Job) -> bool) -> Option<(Job, serde_json::Value)> {
        let i = self.jobs.iter().position(|j| which(j) && j.request().is_some())?;
        let job = self.jobs.remove(i)?;
        let req = job.request()?;
        if let Some(e) = self.entry(job.id) {
            e.info.state = JobState::Running;
        }
        Some((job, req))
    }

    /// A job taken by `take_remote_job` that could not be done elsewhere: finished without an output, failed with
    /// `error`.
    pub fn fail_job(&mut self, job: Job, error: &str) {
        let id = job.id;
        self.finish_job_with(job, None);
        if let Some(e) = self.entry(id) {
            e.info.state = JobState::Failed(error.to_string());
        }
    }

    /// A job taken by `take_remote_job` given back with the output worked out elsewhere (None: it was not run);
    /// as `finish_job`.
    pub fn finish_job_with(&mut self, job: Job, out: Option<JobOutput>) {
        let cancelled = job.ctl.is_cancelled();
        self.finish_output(job.id, job.generation, cancelled, if cancelled { None } else { out });
    }

    /// A job given back (run to its end, or cancelled): its result applied, unless the recording it was made for
    /// is no longer open.
    pub fn finish_job(&mut self, job: Job) {
        let (id, generation) = (job.id, job.generation);
        let cancelled = job.ctl.is_cancelled();
        let out = if cancelled { None } else { job.output() };
        self.finish_output(id, generation, cancelled, out);
    }

    fn finish_output(&mut self, id: JobId, generation: u64, cancelled: bool, out: Option<JobOutput>) {
        let current = self.doc.as_ref().is_some_and(|d| d.generation == generation);
        let mut state = if cancelled { JobState::Cancelled } else { JobState::Done };
        // a run's verification is not tied to a recording: it goes to the run open, if it is still that run
        let out = match out {
            Some(JobOutput::Run { dir, run }) => {
                if let Err(e) = &run {
                    state = JobState::Failed(e.clone());
                }
                if let Some(open) = self.run.as_mut().filter(|r| r.dir == dir) {
                    match run {
                        Ok(r) => {
                            *open = r;
                            self.auto.runs_done += 1;
                        }
                        Err(e) => open.error = Some(e),
                    }
                }
                None
            }
            o => o,
        };
        // the reference's analysis goes to the reference, while it is still that recording
        let out = match out {
            Some(JobOutput::Analysis(a)) if !current => {
                let beside = self.doc.iter_mut().flat_map(|d| &mut d.beside);
                let mut others = beside.chain(self.reference.as_mut());
                if let Some(r) = others.find(|r| r.doc.generation == generation) {
                    if let Some(e) = &a.error {
                        state = JobState::Failed(e.clone());
                    }
                    r.layout.find_hidden(&a.claims);
                    r.doc.analysis = Some(a);
                }
                None
            }
            o => o,
        };
        if let Some(out) = out.filter(|_| current) {
            match out {
                JobOutput::Summary { .. } | JobOutput::Run { .. } => {}
                JobOutput::Measures(t) => self.take_measures(id, t),
                JobOutput::Periods(t) => self.take_periods(id, t),
                JobOutput::Delays(t) => self.take_delays(id, t),
                JobOutput::Pattern(h) => self.take_pattern(id, h),
                JobOutput::Differences(d) => {
                    self.differences = Some(d);
                    self.difference = None;
                }
                JobOutput::Analysis(a) => {
                    if let Some(e) = &a.error {
                        state = JobState::Failed(e.clone());
                    }
                    self.set_analysis(a);
                }
                JobOutput::Export { what, text } => {
                    let got = text.and_then(|t| self.deliver_export(what, t));
                    match got {
                        Ok(d) => self.deliveries.push_back(d),
                        Err(e) => {
                            state = JobState::Failed(e.clone());
                            self.deliveries.push_back(Delivery::Failed(e));
                        }
                    }
                }
            }
        }
        if let Some(e) = self.entry(id) {
            e.info.state = state;
            e.info.progress = 1.0;
        }
        // the measurements follow the view: their jobs come and go with it, the done ones not kept in the list
        self.entries.retain(|e| {
            !(matches!(e.info.kind, JobKind::Measure | JobKind::Periods | JobKind::Delays)
                && e.info.state == JobState::Done)
        });
    }

    /// A job queued (the stats' and the pattern search's).
    pub(crate) fn queue_job(&mut self, job: Job) -> JobId {
        self.queue(job)
    }

    /// A job cancelled and forgotten (a newer one replaces it): taken out of the queue and the list of jobs; one on
    /// a thread is dropped when it comes back.
    pub(crate) fn cancel_quietly(&mut self, id: JobId) {
        if let Some(e) = self.entry(id) {
            e.ctl.cancel();
        }
        if let Some(i) = self.jobs.iter().position(|j| j.id == id) {
            self.jobs.remove(i);
        }
        self.entries.retain(|e| e.info.id != id);
    }

    /// The focused view showing ticks [a, b) (the view before kept to go back to).
    pub(crate) fn show_ticks(&mut self, a: f64, b: f64) {
        let w = self.view().vp.width;
        self.set_view(Viewport::showing(a, b, w), true);
    }

    /// The focused view centred on tick t at its zoom.
    pub(crate) fn center_on(&mut self, t: f64) {
        let v = self.view().vp;
        self.set_view(
            Viewport {
                t0: t - v.span() / 2.0,
                ..v
            },
            true,
        );
    }

    /// The focused view set by times on the time base's axis, in seconds: a start and an end, or either with a
    /// width, or a width alone (about the view's centre), or a start or an end alone (the zoom kept).
    fn view_time(&mut self, start: Option<f64>, end: Option<f64>, width: Option<f64>) -> Result<(), String> {
        let n = self.doc()?.n_ticks;
        let ax = self.axis();
        let v = self.view().vp;
        let wt = width.map(|w| w * ax.tick_hz);
        if wt.is_some_and(|w| !(w > 0.0 && w.is_finite())) {
            return Err(crate::text::tr("msg.bad_width", self.lang).into());
        }
        let (a, b) = match (start.map(|s| ax.tick(s)), end.map(|s| ax.tick(s)), wt) {
            (Some(a), Some(b), _) => (a, b),
            (Some(a), None, Some(w)) => (a, a + w),
            (None, Some(b), Some(w)) => (b - w, b),
            (None, None, Some(w)) => {
                let c = v.t_of(v.width / 2.0);
                (c - w / 2.0, c + w / 2.0)
            }
            (Some(a), None, None) => (a, a + v.span()),
            (None, Some(b), None) => (b - v.span(), b),
            (None, None, None) => return Err(crate::text::tr("msg.bad_time", self.lang).into()),
        };
        if !(a.is_finite() && b.is_finite()) || b <= a {
            return Err(crate::text::tr("msg.bad_time", self.lang).into());
        }
        if b <= 0.0 || a >= n as f64 {
            return Err(crate::text::tr("msg.time_outside", self.lang).into());
        }
        self.show_ticks(a, b);
        Ok(())
    }

    /// The focused view's window as `ViewTimeText` takes it ("start..end" on the time base's axis).
    pub fn view_time_text(&self) -> String {
        let ax = self.axis();
        let v = self.view().vp;
        format!("{}..{}", ax.label(v.t0), ax.label(v.t1()))
    }

    // -----------------------------------------------------------------------------------------------------------
    // capture

    /// The kinds of capture device the panel knows (the native app: wireskein-sources' `builtin()`; a test: the
    /// demo; the web: none yet).
    pub fn set_capture_registry(&mut self, r: wireskein_capture::Registry) {
        self.capture.set_registry(r);
    }

    /// The next capture task (a listing, a device opened, a capture), for the frontend to run on a thread of its
    /// own (`CaptureTask::run`) and give back with `finish_capture_task`.
    pub fn take_capture_task(&mut self) -> Option<CaptureTask> {
        self.capture.take_task()
    }

    /// A capture task given back: a listing or a device's caps kept, a capture's recording opened (true then, in
    /// place of its growing one). A capture that ends while another recording with something unsaved is open (one
    /// opened while it ran) asks first (`confirm`, `Then::OpenCaptured`: save or discard, no cancel), as opening
    /// it by hand would; its recording is opened once answered (false here then).
    pub fn finish_capture_task(&mut self, task: CaptureTask) -> bool {
        let out = self.capture.finish(task).map(|c| self.with_marks_placed(c));
        let ended = self.capture.ended.take();
        match out {
            Some(c) => {
                self.live_before = None;
                if self.ask_unsaved
                    && let Some(u) = self.unsaved()
                {
                    // a question asked before (about a command) gives way: that command is not done
                    self.captured = Some(c);
                    self.confirm = Some(Confirm {
                        unsaved: u,
                        then: Then::OpenCaptured,
                        reason: Reason::Unsaved,
                    });
                    return false;
                }
                self.open_captured(c);
                true
            }
            None => {
                if let Some(l) = ended {
                    self.live_ended(l);
                }
                self.start_wanted();
                false
            }
        }
    }

    /// A capture's recording with the markers placed on its growing one while it ran. Where a software trigger's
    /// windows, or a ring's, lie on the growing one's time is not told: none is put on them, and that is said.
    fn with_marks_placed(&mut self, mut c: crate::capture::Captured) -> crate::capture::Captured {
        let live = |d: &&Document| matches!(d.source, crate::document::Source::Live { .. });
        let Some(d) = self.doc.as_ref().filter(live).filter(|d| !d.markers.is_empty()) else {
            return c;
        };
        let windows = |s: &crate::capture::Settings| s.soft.is_some() || s.mode == crate::capture::CaptureMode::Ring;
        let none = self.capture.run.as_ref().is_some_and(|r| windows(&r.settings));
        let mut left = false;
        let k = c.doc.tick_hz / d.tick_hz;
        let at = |t: Tick| (t as f64 * k).round() as Tick;
        for m in d.markers.iter() {
            let (t, end) = (at(m.t), m.end.map(at));
            // (of a part after a stretch lost, say: another recording's time)
            if none || end.unwrap_or(t) > c.doc.n_ticks {
                left = true;
                continue;
            }
            let id = c.doc.markers.add(Some(&m.name), t, end);
            let was = m.clone();
            c.doc
                .markers
                .edit(id, |x| *x = crate::markers::Marker { id, t, end, ..was });
        }
        if left {
            let said = crate::text::tr("cap.marks_not_kept", self.lang).into();
            self.push_delivery(Delivery::Failed(said));
        }
        c
    }

    /// A capture's recording opened, and under it those of the devices taken with it (`capture::Settings::also`).
    fn open_captured(&mut self, c: crate::capture::Captured) {
        self.drop_run();
        let look = std::mem::replace(&mut self.with_beside, false);
        self.open(c.doc);
        self.with_beside = look;
        if let Some((path, why)) = c.unwritten {
            let said = crate::text::tr("cap.unwritten", self.lang);
            self.push_delivery(Delivery::Failed(said.replace("{path}", &path).replace("{why}", &why)));
        }
        #[cfg(feature = "native")]
        for p in c.beside {
            let there = self.recording_at(std::path::Path::new(&p), 0);
            if let Err(e) = there.and_then(|d| self.put_beside(d)) {
                self.push_delivery(Delivery::Failed(e));
            }
        }
    }

    /// A capture that failed or was stopped before it began: its growing recording kept as far as it came (marked
    /// failed), or, with nothing taken, the recording open before it back.
    fn live_ended(&mut self, mut l: crate::capture::LiveState) {
        let mine = self.doc.as_ref().is_some_and(|d| d.generation == l.build.generation);
        if !mine {
            self.live_before = None;
            return;
        }
        // what was still on its way
        let (lives, missed) = l.inbox.drain();
        l.build.missed += missed;
        for x in &lives {
            l.build.put(x);
        }
        if l.build.n_ticks == 0 {
            self.doc = None;
            match self.live_before.take() {
                Some(d) => {
                    let _ = self.open_inner(d, false);
                    self.queue_missing();
                }
                None => self.tiles.clear(),
            }
            return;
        }
        self.live_before = None;
        if let Some(d) = self.doc.as_mut() {
            l.build.update(d);
            d.complete = false;
            d.title = format!(
                "{} ({})",
                d.title.trim_end_matches(" …"),
                crate::text::tr("cap.state_failed", self.lang)
            );
        }
        self.tiles.clear();
    }

    /// What the capture running has taken since the last call put into its growing recording (the frontend calls
    /// it each frame while a capture runs; true when something came). The views follow its end unless one was
    /// moved (`CaptureCmd::FollowLive`).
    pub fn pump_live(&mut self) -> bool {
        let Some(l) = self.capture.live.as_mut() else {
            return false;
        };
        let (lives, missed) = l.inbox.drain();
        l.build.missed += missed;
        let Some(d) = self.doc.as_mut().filter(|d| d.generation == l.build.generation) else {
            return false;
        };
        if lives.is_empty() {
            return false;
        }
        for x in &lives {
            l.build.put(x);
        }
        l.build.update(d);
        self.tiles.clear();
        // a view moved along time at the same zoom since the session last put it: the user's, no more following
        for v in &self.views {
            if let Some((_, r)) = l.followed.iter().find(|(id, _)| *id == v.id)
                && r.tpp == v.vp.tpp
                && (r.t0 - v.vp.t0).abs() > 0.5
            {
                l.follow = false;
            }
        }
        if l.follow {
            let end = l.build.n_ticks as f64;
            l.followed.clear();
            for v in &mut self.views {
                if end > v.vp.t1() {
                    v.vp.t0 = end - v.vp.span();
                    v.vp = v.vp.clamped(d.n_ticks);
                }
                l.followed.push((v.id, v.vp));
            }
        }
        // the measurements over the recording as it grows
        self.measures.key = None;
        self.refresh_stats();
        true
    }

    /// A ring capture running (`CaptureMode::Ring`): the ticks of its growing recording it would keep if stopped now
    /// (its last ones, as long as asked: all while it is shorter).
    pub fn ring_kept(&self) -> Option<(Tick, Tick)> {
        let l = self.capture.live.as_ref()?;
        let len = l.ring?;
        let d = self.doc.as_ref().filter(|d| d.generation == l.build.generation)?;
        Some(((d.n_ticks - len).max(0), d.n_ticks))
    }

    /// A capture's growing recording opened in place of the one before (kept aside until the capture ends: back
    /// if it fails with nothing taken). No jobs: its summaries grow as it comes, its analysis is the capture's.
    fn open_live(&mut self, doc: Document) {
        let expected = doc.n_ticks;
        let before = self.open_inner(doc, false);
        // a growing recording before (a capture that ended oddly) is not kept
        self.live_before = before.filter(|d| !matches!(d.source, crate::document::Source::Live { .. }));
        for v in &mut self.views {
            v.vp = Viewport::fit(expected, v.vp.width);
        }
        if let Some(l) = self.capture.live.as_mut() {
            l.followed = self.views.iter().map(|v| (v.id, v.vp)).collect();
        }
    }

    // -----------------------------------------------------------------------------------------------------------
    // what is unsaved

    /// What the recording open has that is kept nowhere else (None: nothing): a capture held in memory, markers
    /// not written back (to the file on a disk, or for a recording opened from bytes into a file given to the user;
    /// of another format's file, to a WireSkein file of its own). A growing capture is not (its recording comes when
    /// it ends); nor are markers that could not be kept anyway (a made-up recording).
    pub fn unsaved(&self) -> Option<Unsaved> {
        let d = self.doc.as_ref()?;
        if self.discard_ok == Some(d.generation) {
            return None;
        }
        use crate::document::Source;
        let capture = matches!(d.source, Source::Memory(_));
        let keeps = match &d.source {
            Source::Memory(_) => true,
            // the web: written into the bytes and given to the user to keep (`Outcome::File`)
            Source::Bytes { .. } => true,
            #[cfg(feature = "native")]
            Source::Path(_) => true,
            _ => false,
        };
        let markers = keeps && d.markers.dirty;
        let notes = keeps && d.notes_dirty;
        let settings = keeps && d.settings_dirty;
        let moved = d.beside_moved();
        (capture || markers || notes || settings || moved).then(|| Unsaved {
            title: d.title.clone(),
            capture,
            new_file: self.asks_path(),
            other_format: !capture && !d.in_wireskein(),
            markers,
            notes,
            settings,
            moved,
        })
    }

    /// Whether a save of the recording open needs a path from the user (`Document::saved_as_new`): not where the
    /// recordings are a file's bytes (the web: `CaptureModel::as_bytes`), whose save gives a file (`Outcome::File`).
    fn asks_path(&self) -> bool {
        !self.capture.as_bytes && self.doc.as_ref().is_some_and(|d| d.saved_as_new())
    }

    /// The file open looked at on its disk (a frontend asks every second or so instead of `file_changed_on_disk`):
    /// whether it changed and the user has not kept the recording over it (the bar to show). With `auto_reload`, a
    /// change is read again at once, once a change (`Command::Reload`: the part and views kept, what is unsaved
    /// asked about first; a question cancelled, or a file that does not read yet, leaves the bar until the next
    /// change, and its error given back to show).
    pub fn watch_disk(&mut self) -> (bool, Option<String>) {
        if !self.file_changed_on_disk() {
            return (false, None);
        }
        if self.reload_due() {
            let err = self.apply(Command::Reload).err();
            return (self.file_changed_on_disk(), err);
        }
        (true, None)
    }

    /// Whether the file that changed is to be read again by itself now: with `auto_reload`, once a change, and not while
    /// a question waits. The caller reloads it (`watch_disk`, or a frontend that reads a long one ahead).
    pub fn reload_due(&mut self) -> bool {
        #[cfg(feature = "native")]
        if self.auto_reload && self.confirm.is_none() {
            let now = match self.doc.as_ref().map(|d| &d.source) {
                Some(crate::document::Source::Path(p)) => crate::document::DiskStamp::of(p),
                _ => None,
            };
            if now.is_some() && now != self.auto_tried {
                self.auto_tried = now;
                return true;
            }
        }
        false
    }

    /// Whether the file of the recording open changed on its disk since it was read or written here (another tool
    /// wrote it, or it is gone), and the user has not kept the recording over this change (`KeepOpenVersion`).
    /// A stat of the file: a frontend asks every second or so and offers `Command::Reload` / `KeepOpenVersion`.
    /// False when not a file on a disk (the web) or its stamp is not known.
    pub fn file_changed_on_disk(&self) -> bool {
        #[cfg(feature = "native")]
        {
            let Some(d) = self.doc.as_ref() else { return false };
            let (crate::document::Source::Path(p), Some(read)) = (&d.source, d.disk) else {
                return false;
            };
            let now = crate::document::DiskStamp::of(p);
            now != Some(read) && (now.is_none() || now != self.disk_kept)
        }
        #[cfg(not(feature = "native"))]
        false
    }

    /// The question waiting for an answer (`Command::Unsaved`): what is unsaved and what waits for it. A frontend
    /// shows it as a dialog: save / discard / cancel.
    pub fn confirm(&self) -> Option<&Confirm> {
        self.confirm.as_ref()
    }

    /// Whether closing now would lose something: what is unsaved, or a capture under way.
    pub fn at_stake(&self) -> bool {
        self.unsaved().is_some() || self.capture.under_way()
    }

    /// The app stays open after all: what was answered "discard" on the way to closing is asked about again.
    pub fn stay_open(&mut self) {
        self.discard_ok = None;
        self.quit = false;
    }

    /// Whether the app may close now (`Command::Quit` with nothing unsaved, or answered); asked once.
    pub fn take_quit(&mut self) -> bool {
        std::mem::take(&mut self.quit)
    }

    /// Whether `cmd` lets the recording open go.
    /// A capture started now goes to a tab of its own (`capture_in_tab`): a recording or a run is open here, and
    /// it is not a rule's.
    fn captures_in_tab(&self) -> bool {
        self.capture_in_tab && !self.in_rule && (self.doc.is_some() || self.run.is_some())
    }

    /// What a capture started here carries to the tab it is taken in: the capture's (`CaptureModel::handoff`) and
    /// the rows of buses hidden here.
    fn handoff(&self) -> crate::capture::Handoff {
        crate::capture::Handoff {
            rows: self.layout.hidden_rows.clone(),
            ..self.capture.handoff()
        }
    }

    /// The capture started here while a recording was open (`Outcome::Ui(UiAction::CaptureInTab)`), once: what
    /// the frontend gives the session of a new tab (`CaptureCmd::StartFrom`).
    pub fn take_capture_handoff(&mut self) -> Option<crate::capture::Handoff> {
        self.capture_handoff.take()
    }

    /// A capture started while a recording is open, for a tab of its own: checked here as it would be started
    /// (its problem said in this tab, no tab made for it), then handed over.
    fn capture_to_tab(&mut self, repeat: bool) -> Result<Outcome, String> {
        let lang = self.lang;
        if self.capture.capturing() {
            return Err(crate::text::tr("cap.running", lang).into());
        }
        if let Some(why) = self.capture.unavailable(lang) {
            return Err(why.into());
        }
        if repeat {
            self.capture.restore_last(lang)?;
        }
        if let Err(p) = self.capture.check(lang) {
            let text = p.text.clone();
            self.capture.refused = Some(p);
            return Err(self.not_started(text));
        }
        self.capture.refused = None;
        self.capture_handoff = Some(self.handoff());
        self.capture.last = Some(self.capture.settings.clone());
        Ok(Outcome::Ui(UiAction::CaptureInTab))
    }

    /// A capture asked for that could not start: the frontends shown the setting to put right (`nudge`), and why in
    /// the words every "Capture" button says while it is greyed (`capture_blocked`; `e`: the form's own otherwise).
    fn not_started(&mut self, e: String) -> String {
        self.capture.nudge = self.capture.nudge.wrapping_add(1);
        self.capture_blocked().map(|b| b.text).unwrap_or(e)
    }

    /// The capture a session was handed (`CaptureCmd::StartFrom`) started once its device is open.
    fn start_wanted(&mut self) {
        if !self.capture.start_wanted || self.capture.busy() {
            return;
        }
        self.capture.start_wanted = false;
        if let Err(e) = self.apply(Command::Capture(CaptureCmd::Start)) {
            self.last_error = Some(e);
        }
    }

    fn lets_go(&self, cmd: &Command) -> bool {
        use Command as C;
        match cmd {
            // read again only from a file on a disk (else refused without asking)
            C::Reload => self.doc.as_ref().is_some_and(|d| d.disk.is_some()),
            C::OpenPath { .. }
            | C::OpenBytes { .. }
            | C::OpenBytesFrom { .. }
            | C::OpenSynth { .. }
            | C::Close
            | C::OpenRun { .. }
            | C::OpenRunCapture(_)
            | C::OpenRunCaptureBytes { .. }
            | C::Quit => true,
            // cut down to a range there is (else refused without asking). The recording before stays in the edits'
            // journal (`Undo`), so one held in memory is not asked about; a file's markers not written back would
            // go with the cut's save, so those are
            C::CropToRange => self.selection.is_some() && self.cut_asks(),
            C::DeleteBefore => self.cut_at(true).is_some() && self.cut_asks(),
            C::DeleteAfter => self.cut_at(false).is_some() && self.cut_asks(),
            C::CropToView => self.view_range().is_some() && self.cut_asks(),
            // a capture's recording replaces the one open, where it is taken in place (a session alone, a rule's:
            // `capture_in_tab`); a frontend with tabs takes it in a tab of its own and nothing is let go
            C::Capture(CaptureCmd::Start | CaptureCmd::RepeatLast | CaptureCmd::TryDemo) => {
                !self.capture.capturing() && !self.captures_in_tab()
            }
            // another part read again from its source: the markers not written back go
            C::OpenPart(_) => self
                .doc
                .as_ref()
                .is_some_and(|d| d.markers.dirty && !matches!(d.source, crate::document::Source::Memory(_))),
            // a verdict of another part: that part read again as `OpenPart`
            C::ShowSection(i) => self.run.is_none() && self.verdict_elsewhere(*i),
            C::ShowCompared { path } => match self.compared_target(path) {
                Some(Compared::Verdict(i)) => self.verdict_elsewhere(i),
                _ => false,
            },
            _ => false,
        }
    }

    /// The answer to the question: saved or let go, then what waited; or nothing. A save that makes a file for
    /// the user (markers of a recording opened from bytes) is the outcome (`Outcome::File`).
    fn answer(&mut self, a: Answer) -> Result<Outcome, String> {
        let c = self.confirm.clone().ok_or("nothing asked")?;
        let mut saved = Outcome::None;
        if c.reason == Reason::Capturing {
            return match a {
                Answer::Cancel => {
                    self.confirm = None;
                    Ok(Outcome::None)
                }
                Answer::Discard => {
                    self.confirm = None;
                    self.capture.abandon();
                    // (the recording open before it, where it was taken in place: asked about as any)
                    if let Some(d) = self.live_before.take() {
                        self.open_inner(d, false);
                    }
                    match c.then {
                        Then::Command(cmd) => self.apply_inner(*cmd),
                        _ => self.apply_inner(Command::Quit),
                    }
                }
                _ => Err(crate::text::tr("cap.running", self.lang).into()),
            };
        }
        let discarded = a == Answer::Discard;
        match a {
            Answer::Cancel => {
                if !c.can_cancel() {
                    return Err(crate::text::tr("unsaved.no_cancel", self.lang).into());
                }
                self.confirm = None;
                return Ok(Outcome::None);
            }
            Answer::Discard => {
                if let Some(d) = &self.doc {
                    self.discard_ok = Some(d.generation);
                }
            }
            Answer::Save { path } | Answer::SaveCopy { path } if c.unsaved.new_file => {
                let p = path.filter(|p| !p.trim().is_empty());
                let p = p.ok_or_else(|| crate::text::tr("unsaved.need_path", self.lang).to_string())?;
                // (another format would let the markers and notes go: said, and still asked)
                let kind = crate::document::kind_by_name(std::path::Path::new(p.trim()));
                if c.unsaved.wants_wireskein() && kind != wireskein_io::Kind::WireSkein {
                    return Err(crate::text::tr("save.cannot_hold", self.lang).into());
                }
                self.save_captured(p.trim())?;
            }
            Answer::Save { .. } => {
                // (a capture's: a cut held in memory, given as a file)
                if c.unsaved.wants_wireskein() || c.unsaved.capture || c.reason == Reason::Changed {
                    match self.save_markers(false)? {
                        Some(o) => saved = o,
                        None => {
                            // the file changed since it was read: asked again, nothing written, nothing let go
                            self.confirm = Some(Confirm {
                                reason: Reason::Changed,
                                ..c
                            });
                            return Ok(Outcome::None);
                        }
                    }
                    self.save_beside()?;
                }
            }
            Answer::Overwrite => {
                saved = self.save_markers(true)?.unwrap_or(Outcome::None);
                self.save_beside()?;
            }
            Answer::SaveCopy { path } => saved = self.save_markers_copy(path)?,
        }
        self.confirm = None;
        let then = match c.then {
            Then::Quit => {
                self.quit = true;
                Ok(Outcome::None)
            }
            Then::Stay => Ok(Outcome::None),
            Then::Command(cmd) => {
                let done = self.apply_inner(*cmd);
                // (still open: it could not be done, and what is unsaved is asked about again)
                if discarded {
                    self.discard_ok = None;
                }
                done
            }
            Then::OpenCaptured => {
                if let Some(c) = self.captured.take() {
                    self.open_captured(c);
                }
                Ok(Outcome::None)
            }
        };
        match (saved, then) {
            (Outcome::None, r) => r,
            (file, Ok(_)) => Ok(file),
            (_, Err(e)) => {
                // the file made was not given to the user: its markers are still to keep
                if let Some(d) = self.doc.as_mut() {
                    d.markers.dirty = true;
                }
                Err(e)
            }
        }
    }

    /// The layout as it goes into a recording's file (`view/layout.json`'s `layout`): the channels' layout, and with
    /// it that every marker is hidden (`markers_hidden`, written when set: a row's own hiding is in the markers).
    pub(crate) fn layout_for_file(&self) -> Option<serde_json::Value> {
        let mut v = serde_json::to_value(&self.layout).ok()?;
        if self.markers_hidden
            && let Some(o) = v.as_object_mut()
        {
            o.insert("markers_hidden".into(), true.into());
        }
        Some(v)
    }

    /// The markers written back: to the file on a disk (feature `native`), or, for a recording opened from bytes,
    /// into a file given back to keep (`Outcome::File`; `overwrite` goes with it, the frontend's write is checked
    /// where the file is). None: nothing written, the file on the disk changed since it was read and `overwrite`
    /// is not given (the caller asks: `Reason::Changed`).
    fn save_markers(&mut self, overwrite: bool) -> Result<Option<Outcome>, String> {
        let lang = self.lang;
        // the channel layout goes with them (`view/layout.json`)
        let layout = self.layout_for_file();
        let layout = layout.as_ref();
        // (a recording of the web's held in memory, a cut, is given as a file too)
        let given = self.capture.as_bytes;
        let d = self.doc_mut()?;
        if d.held_as_bytes() || (given && d.saved_as_new()) {
            let (name, bytes) = d.save_markers_bytes(layout)?;
            return Ok(Some(Outcome::File {
                name,
                mime: "application/zip",
                bytes,
                origin: d.origin.clone(),
                overwrite,
            }));
        }
        #[cfg(feature = "native")]
        {
            let _ = lang;
            if !overwrite && d.disk_changed() {
                return Ok(None);
            }
            d.save_markers(layout)?;
            Ok(Some(Outcome::None))
        }
        #[cfg(not(feature = "native"))]
        Err(crate::text::tr("msg.native_only", lang).into())
    }

    /// The markers kept elsewhere than the file that changed (`Answer::SaveCopy`): for a recording opened from
    /// bytes, a file given to the user (`Outcome::File` without its origin: a download); on a disk (feature
    /// `native`), at `path`: a copy of the file with them written in, or, when the file changed since it was read,
    /// the part open as it was read (from memory) with them.
    fn save_markers_copy(&mut self, path: Option<String>) -> Result<Outcome, String> {
        let lang = self.lang;
        let layout = self.layout_for_file();
        let layout = layout.as_ref();
        // (a recording of the web's held in memory, a cut, is given as a file too)
        let given = self.capture.as_bytes;
        let d = self.doc_mut()?;
        if d.held_as_bytes() || (given && d.saved_as_new()) {
            let (name, bytes) = d.save_markers_bytes(layout)?;
            return Ok(Outcome::File {
                name,
                mime: "application/zip",
                bytes,
                origin: None,
                overwrite: false,
            });
        }
        #[cfg(feature = "native")]
        {
            let p = path.filter(|p| !p.trim().is_empty());
            let p = p.ok_or_else(|| crate::text::tr("unsaved.need_path", lang).to_string())?;
            d.save_markers_copy(std::path::Path::new(p.trim()), layout)?;
            Ok(Outcome::None)
        }
        #[cfg(not(feature = "native"))]
        {
            let _ = path;
            Err(crate::text::tr("msg.native_only", lang).into())
        }
    }

    /// Asked before a save writes over a file changed since it was read (`Reason::Changed`); `then` waits for it.
    fn ask_changed(&mut self, then: Then) {
        let Some(d) = self.doc.as_ref() else { return };
        let unsaved = self.unsaved().unwrap_or_else(|| Unsaved {
            title: d.title.clone(),
            capture: false,
            new_file: false,
            other_format: false,
            markers: d.markers.dirty,
            notes: d.notes_dirty,
            settings: d.settings_dirty,
            moved: d.beside_moved(),
        });
        self.confirm = Some(Confirm {
            unsaved,
            then,
            reason: Reason::Changed,
        });
    }

    /// Every capture task queued, run here in turn (a test, or a frontend without threads): true when a recording
    /// was opened.
    pub fn step_capture_tasks(&mut self) -> bool {
        let mut opened = false;
        while let Some(mut t) = self.take_capture_task() {
            t.run();
            opened |= self.finish_capture_task(t);
        }
        opened
    }

    /// The device tasks queued before the first capture (a listing, a device opened) run here in turn, and the
    /// capture after them taken (its run is `Running` from here on) but not run: a frontend without threads (the
    /// web) shows that it captures first, then runs it (`CaptureTask::run`) and gives it back
    /// (`finish_capture_task`), so the press is answered on the screen before the work begins. A task `apart` says
    /// so of (its kind, its device) is taken and not run either: one that waits on the browser.
    pub fn step_device_tasks(
        &mut self,
        apart: impl Fn(crate::capture::TaskKind, Option<&str>) -> bool,
    ) -> Option<CaptureTask> {
        use crate::capture::TaskKind;
        while let Some(k) = self.capture.next_task() {
            let held = k == TaskKind::Capture || apart(k, self.capture.next_source());
            let mut t = self.take_capture_task()?;
            if held {
                return Some(t);
            }
            t.run();
            self.finish_capture_task(t);
        }
        None
    }

    /// The glitch filter's width in ticks of line `line` of the recording open (`ChannelStyle::glitch_s`); 0: none.
    pub fn glitch_ticks(&self, doc: &Document, line: usize) -> Tick {
        let Some(s) = doc
            .lines
            .get(line)
            .and_then(|l| self.layout.style(&l.name))
            .and_then(|c| c.glitch_s)
        else {
            return 0;
        };
        (s * doc.tick_hz).ceil() as Tick
    }

    /// Line `line` as drawn through a glitch filter of `width` ticks: its changes with the shorter pulses left out
    /// (`digital::deglitch`), its summary built at once; kept while the recording, the width and its length stay.
    pub(crate) fn glitch_line(&mut self, doc: &Document, line: usize, width: Tick) -> Arc<crate::document::DLine> {
        use crate::digital::EdgeSource;
        let l = &doc.lines[line];
        let n = l.src.n_ticks();
        let key = (doc.generation, line, width, n);
        if let Some(d) = self.glitch_lines.get(&key) {
            return d.clone();
        }
        let mut e = vec![];
        l.src.edges_in(0, n, usize::MAX, &mut e);
        let kept = crate::digital::deglitch(l.src.initial(), &e, n, width);
        let src = Arc::new(crate::digital::VecEdges::new(l.src.initial(), n, kept));
        let s0 = crate::digital::shift_for(n, src.approx_edges(), crate::document::PER_BUCKET);
        let lod = crate::digital::build_lod(src.as_ref(), s0);
        let d = crate::document::DLine::new(&l.name, src);
        *d.lod.write().unwrap_or_else(|e| e.into_inner()) = lod;
        let d = Arc::new(d);
        self.glitch_lines.retain(|k, _| k.0 == doc.generation && k.1 != line);
        self.glitch_lines.insert(key, d.clone());
        d
    }

    /// Whether a cut asks about what is unsaved first: the recording is a file's (not one held in memory).
    fn cut_asks(&self) -> bool {
        self.doc
            .as_ref()
            .is_some_and(|d| !matches!(d.source, crate::document::Source::Memory(_)))
    }

    /// Where "delete before" (`before`) or "delete after" cuts: the selection's start or end, else cursor A, else B;
    /// None where there is nothing to cut there (the recording's start or end, or past it) or no recording.
    pub fn cut_at(&self, before: bool) -> Option<Tick> {
        let n = self.doc.as_ref()?.n_ticks;
        let t = match self.selection {
            Some((a, b)) if before => a.min(b),
            Some((a, b)) => a.max(b),
            None => self.cursors[0].or(self.cursors[1])?,
        };
        (t > 0 && t < n).then_some(t)
    }

    /// The ticks the focused view shows, within the recording: what "keep only what the view shows" keeps; None
    /// where it shows the whole of it (nothing to cut) or there is no recording.
    pub fn view_range(&self) -> Option<(Tick, Tick)> {
        let n = self.doc.as_ref()?.n_ticks;
        let vp = &self.view().vp;
        let (a, b) = ((vp.t0.floor() as Tick).max(0), (vp.t1().ceil() as Tick).min(n));
        (b > a && (a > 0 || b < n)).then_some((a, b))
    }

    /// The recording cut down to its ticks [a, b): opened as a recording of its own in memory, to be saved as a
    /// capture's is (`cut_document`). The recording before, with its views, selection and cursors, goes into the
    /// edits' journal: `Undo` puts it back, `Redo` the cut again (`undo::Kept::Cut`).
    fn crop(&mut self, a: Tick, b: Tick) -> Result<(), String> {
        let mut doc = self.cut_document(a, b)?;
        let d = self.doc()?;
        doc.title = format!("{} [{}]", d.title, crate::text::tr("range.cut", self.lang));
        doc.cut_at = d.cut_at + a.min(b).clamp(0, d.n_ticks);
        let state = (self.views.clone(), self.selection, self.cursors);
        let held = self.reference_held();
        self.drop_run();
        // (the journal is kept across this opening: the edits before the cut are undone after its undo)
        let edits = std::mem::take(&mut self.edits);
        let mut before = self.open_inner(doc, true);
        if let Some(b) = before.as_mut() {
            self.bring_beside(b);
        }
        self.keep_reference(held);
        self.edits = edits;
        if let (Some(before), Some(now)) = (before, self.doc.as_ref()) {
            self.edits.made(
                crate::undo::Edit {
                    what: "edit.what.cut",
                    generation: Some(now.generation),
                    kept: crate::undo::Kept::Cut(crate::undo::CutSlot::new(before, state.0, state.1, state.2)),
                },
                None,
            );
        }
        Ok(())
    }

    /// The part's ticks [a, b) as a recording of its own in memory, titled by the range, with what it carries of
    /// that range (`export::carried_range`: its markers, annotation rows, notes, attachments, the hints and
    /// measurements as the session has them). The recording open is not touched.
    pub(crate) fn cut_document(&self, a: Tick, b: Tick) -> Result<Document, String> {
        use wireskein_io::j::J;
        use wireskein_io::markers::{MARKERS, VIEW_ANALYSIS, VIEW_CALLOUTS, VIEW_HINTS, VIEW_LAYOUT, VIEW_MEASURES};
        let d = self.doc()?;
        let cap = crate::export::range_capture(d, a, b).map_err(|k| crate::text::tr(k, self.lang))?;
        let title = self.range_title(a, b);
        let carried = crate::export::carried_range(d, a, b)?;
        let parse = |data: &[u8]| J::parse(&String::from_utf8_lossy(data));
        let markers = match carried.iter().find(|(n, _)| n == MARKERS) {
            Some((_, m)) => parse(m)?.get("markers").list().to_vec(),
            None => vec![],
        };
        let notes = carried
            .iter()
            .filter(|(n, _)| n.starts_with("notes/"))
            .map(|(_, x)| parse(x))
            .collect::<Result<Vec<J>, String>>()?;
        let (hints, measures, mask) = (d.view_hints.clone(), d.view_measures.clone(), d.view_mask.clone());
        let conditions = d.view_conditions;
        // the range analyzed alone: the cut's own (the carried entry cut to it), as its markers are
        let analysis = carried
            .iter()
            .find(|(n, _)| n == VIEW_ANALYSIS)
            .and_then(|(_, v)| wireskein_io::markers::view_analysis_of(v))
            .and_then(|j| serde_json::from_str::<serde_json::Value>(&j.dumps()).ok());
        let callouts = carried
            .iter()
            .find(|(n, _)| n == VIEW_CALLOUTS)
            .and_then(|(_, v)| wireskein_io::markers::view_callouts_of(v));
        let mut doc = Document::from_capture(
            cap.clone(),
            &title,
            crate::document::Source::Memory(Arc::new(cap)),
            0,
            &markers,
            &notes,
        )?;
        // (the verdicts cut as convert cuts them: shown on the cut too)
        if let Some((_, v)) = carried.iter().find(|(n, _)| n == wireskein_io::markers::VERDICTS) {
            doc.verdicts = crate::run::verdicts_of(v);
        }
        // (the markers and the view's entries go with the session's, written at the save)
        doc.carried = carried
            .into_iter()
            .filter(|(n, _)| {
                ![
                    MARKERS,
                    VIEW_HINTS,
                    VIEW_MEASURES,
                    VIEW_LAYOUT,
                    VIEW_ANALYSIS,
                    VIEW_CALLOUTS,
                    wireskein_io::markers::VIEW_MASK,
                ]
                .contains(&n.as_str())
            })
            .collect();
        doc.view_hints = hints;
        doc.view_conditions = conditions;
        doc.view_measures = measures;
        doc.view_mask = mask;
        doc.keep_analysis(analysis);
        doc.keep_callouts(callouts);
        doc.markers.dirty = false;
        Ok(doc)
    }

    /// "Use for the next capture": the hints given ("It is…"), else the buses found (confirmed or likely), as the
    /// capture's buses to measure, on the form's lines of the same names (a line not found left for the user to
    /// choose: the form says so); the recording's pass conditions with them; the rate from them again.
    fn use_for_capture(&mut self) -> Result<(), String> {
        let mut given: Vec<crate::hints::Hint> = self
            .hints
            .iter()
            .filter(|h| matches!(h, crate::hints::Hint::Is(_)))
            .cloned()
            .collect();
        if given.is_empty()
            && let Some(a) = self.analysis()
        {
            use crate::analysis::Verdict;
            for c in a
                .claims
                .iter()
                .filter(|c| matches!(c.verdict, Verdict::Confirmed | Verdict::Likely))
            {
                let mut b = crate::hints::Hint::is_claim(c);
                // a claim numbers SPI's data lines; the form names them as the decode does
                if b.protocol == "spi" {
                    for (r, _) in &mut b.pins {
                        match r.as_str() {
                            "data0" => *r = "mosi".into(),
                            "data1" => *r = "miso".into(),
                            _ => {}
                        }
                    }
                }
                for k in ["baud", "freq_hz", "bitrate"] {
                    if let Some(v) = c.params.get(k).filter(|v| v.is_number()) {
                        b.params.insert(k.into(), v.clone());
                    }
                }
                given.push(crate::hints::Hint::Is(b));
            }
        }
        if given.is_empty() {
            return Err(crate::text::tr("plan.nothing_to_use", self.lang).into());
        }
        let lang = self.lang;
        let conditions = self.doc.as_ref().and_then(|d| d.view_conditions);
        // the device line each was captured from (a capture's `probe_channels`: name → id)
        let recorded = self
            .doc
            .as_ref()
            .and_then(|d| d.meta.get("probe_channels"))
            .and_then(|v| v.as_object())
            .cloned()
            .unwrap_or_default();
        let m = &mut self.capture;
        m.apply(CaptureCmd::ClearBuses, lang)?;
        m.settings.buses = crate::plan::buses_of_hints(&given, &m.settings.lines, &recorded);
        if let Some(c) = conditions {
            m.settings.conditions = c;
        }
        crate::plan::apply_pins(&mut m.settings);
        m.apply(CaptureCmd::SetRateAuto(true), lang)?;
        m.apply(CaptureCmd::Shown, lang)?;
        Ok(())
    }

    /// The recording a capture gave (in memory), or one opened from another format's file, written to a file and
    /// kept there (its markers and notes with it; `Document::save_as`).
    fn save_captured(&mut self, path: &str) -> Result<(), String> {
        #[cfg(feature = "native")]
        {
            let lang = self.lang;
            let layout = self.layout_for_file();
            let written = self.written.take();
            let d = self.doc_mut()?;
            let capture = matches!(d.source, crate::document::Source::Memory(_));
            d.save_as(std::path::Path::new(path), layout.as_ref(), lang, written)?;
            if capture && let Some(r) = self.capture.run.as_mut().filter(|r| r.saved.is_none()) {
                r.saved = Some(path.into());
            }
            Ok(())
        }
        #[cfg(not(feature = "native"))]
        {
            let _ = path;
            Err(crate::text::tr("msg.native_only", self.lang).into())
        }
    }

    /// The recording open, when a note can be kept with it: not one that still grows, nor a made-up one.
    fn keeps_notes(&mut self) -> Result<&mut Document, String> {
        use crate::document::Source;
        let lang = self.lang;
        let d = self.doc_mut()?;
        match d.source {
            Source::Live { .. } | Source::Synth { .. } => Err(crate::text::tr("note.nothing_to_keep", lang).into()),
            _ => Ok(d),
        }
    }

    fn set_analysis(&mut self, mut a: Analysis) {
        let Some(d) = self.doc.as_mut() else { return };
        a.word_findings(d.tick_hz, &self.layout, self.lang);
        d.analysis = Some(a);
        self.analysis_gen += 1;
        self.item = None;
        self.follow_buses();
        for l in &mut self.lists {
            l.invalidate();
        }
        for t in &mut self.terminals {
            t.invalidate();
        }
        let q = self.search.query.clone();
        self.search = Search::run(&q, self.analysis());
        self.show_bus_added();
    }

    /// The bus just added by hand shown in the first results list, once its reading is there.
    fn show_bus_added(&mut self) {
        use crate::analysis::{Origin, Verdict};
        let Some(a) = self.analysis().filter(|a| self.bus_added && a.origin == Origin::Decode) else {
            return;
        };
        let place = self.manual.last().and_then(|b| {
            (a.claims.iter()).rposition(|c| {
                c.verdict == Verdict::Declared
                    && c.protocol == b.protocol
                    && !c.layers.is_empty()
                    && c.roles.iter().all(|r| b.pins.contains(r))
            })
        });
        self.bus_added = false;
        if let (Some(claim), Some(list)) = (place, self.lists.first().map(|l| l.id)) {
            // (a list and a layer that are there)
            let _ = self.show_in_list(list, claim, 0);
        }
    }

    /// A results list put to a claim's layer, all its columns shown.
    fn show_in_list(&mut self, list: ListId, claim: usize, layer: usize) -> Result<(), String> {
        let l = self.list_mut(list)?;
        l.claim = claim;
        l.layer = layer;
        l.away = None;
        l.hidden.clear();
        l.invalidate();
        self.sync_list_terminals();
        Ok(())
    }

    /// The language of what the session says, the words of what was found among it (`Analysis::word_findings`).
    fn set_lang(&mut self, lang: Lang) {
        self.lang = lang;
        if let Some(d) = self.doc.as_mut()
            && let Some(a) = d.analysis.as_mut().filter(|a| !a.findings.is_empty())
        {
            a.word_findings(d.tick_hz, &self.layout, lang);
            for l in &mut self.lists {
                l.invalidate();
            }
        }
    }

    fn cancel_all(&mut self) {
        self.cancel_where(|_, _| true);
    }

    /// The jobs of the recording open cancelled (another is opened): a run's verification goes on (the run's
    /// captures are opened in turn while it runs), and so do the reference's summaries.
    fn cancel_doc_jobs(&mut self) {
        let r = self.reference.as_ref().map(|r| r.doc.generation);
        self.cancel_where(|k, g| k != JobKind::Verify && Some(g) != r);
    }

    /// The run let go: its verification cancelled.
    fn drop_run(&mut self) {
        self.run = None;
        self.cancel_where(|k, _| k == JobKind::Verify);
    }

    /// The reference's math and threshold lines made again (`derive_reference`), its tiles drawn again; when its
    /// threshold lines changed, their summaries built and the differences looked for again.
    fn derive_reference(&mut self) {
        let Some(r) = self.reference.as_mut() else { return };
        let digital = derive_reference(&self.layout, r);
        self.tiles.clear();
        if digital {
            let jobs = r.doc.summary_jobs_from(r.doc.n_own_lines());
            for j in jobs {
                self.queue(j);
            }
            if self.doc.is_some() {
                self.compare_again();
            }
        }
    }

    /// The reference let go: its summaries cancelled.
    fn drop_reference(&mut self) {
        if let Some(r) = self.reference.take() {
            let g = r.doc.generation;
            self.cancel_where(|_, x| x == g);
        }
        self.hover_ref = None;
        self.cancel_where(|k, _| k == JobKind::Compare);
        self.differences = None;
        self.difference = None;
    }

    /// How the reference lies on the recording open, for `keep_reference`: whose, its alignment, and where the
    /// recording was cut from.
    pub(crate) fn reference_held(&self) -> Option<ReferenceHeld> {
        let (d, r) = (self.doc.as_ref()?, self.reference.as_ref()?);
        Some(ReferenceHeld {
            generation: r.doc.generation,
            offset: r.offset,
            scale: r.scale,
            by: r.by.clone(),
            cut_at: d.cut_at,
        })
    }

    /// The reference left where it was on the signal, once the recording was cut or put back whole (opening aligns
    /// it afresh by what each says of its tick 0, which an offset given by hand or a marker does not follow).
    pub(crate) fn keep_reference(&mut self, held: Option<ReferenceHeld>) {
        let (Some(h), Some(d)) = (held, self.doc.as_ref()) else {
            return;
        };
        let (on, hz) = ((d.cut_at - h.cut_at) as f64, d.tick_hz);
        let Some(r) = self.reference.as_mut().filter(|r| r.doc.generation == h.generation) else {
            return;
        };
        r.offset = h.offset - on;
        r.scale = h.scale;
        r.by = match h.by {
            crate::compare::AlignBy::Offset { .. } => crate::compare::AlignBy::Offset { seconds: r.offset / hz },
            by => by,
        };
        if matches!(r.asked, crate::compare::AlignBy::Offset { .. }) {
            r.asked = r.by.clone();
        }
        self.compare_again();
    }

    /// The differences of the main recording and the reference looked for again (the ones before let go).
    fn compare_again(&mut self) {
        self.cancel_where(|k, _| k == JobKind::Compare);
        self.differences = None;
        self.difference = None;
        let pairs: Vec<(usize, usize)> = self
            .diff_pairs()
            .iter()
            .filter_map(|p| p.ref_line.map(|j| (p.line, j)))
            .collect();
        if let (Some(d), Some(r)) = (&self.doc, &self.reference) {
            let j = crate::job::CompareWork::job_paired(d, r, self.diff_tolerance_s, &pairs);
            self.queue(j);
        }
    }

    /// The differences of the two (`Command::NextDifference`): the next or previous from the one shown, else from
    /// the view's centre; past the last, the first again (and before the first, the last).
    fn jump_difference(&mut self, forward: bool) -> Result<(), String> {
        let v = self.view().vp;
        let c = v.t_of(v.width / 2.0);
        let d = self
            .differences
            .as_ref()
            .ok_or_else(|| crate::text::tr("ref.diff_finding", self.lang).to_string())?;
        // the one shown counts only while it is still in view
        let shown = self.difference.filter(|&i| {
            d.items
                .get(i)
                .is_some_and(|x| (x.t1 as f64) >= v.t0 && (x.t0 as f64) <= v.t1())
        });
        // past the last (or before the first) it goes round to the other end, as a search does; none at all: said
        let i = match d.next_from(c, shown, forward) {
            Some(i) => i,
            None if !d.items.is_empty() => {
                if forward {
                    0
                } else {
                    d.items.len() - 1
                }
            }
            None => return Err(crate::text::tr("ref.no_more_diffs", self.lang).to_string()),
        };
        self.show_difference(i)
    }

    /// A difference shown: the view on it with as much again on each side (at least the tolerance's 20 times, so a
    /// short one is seen with the edges around it).
    fn show_difference(&mut self, i: usize) -> Result<(), String> {
        let d = self.differences.as_ref().ok_or("no differences")?;
        let x = d.items.get(i).ok_or("no such difference")?;
        let len = (x.t1 - x.t0) as f64;
        let pad = len.max(d.tolerance * 10.0).max(8.0);
        let w = self.view().vp.width;
        self.set_view(Viewport::showing(x.t0 as f64 - pad, x.t1 as f64 + pad, w), true);
        self.difference = Some(i);
        Ok(())
    }

    /// A recording opened as the reference (in place of one before), aligned to the main one, its summaries and its
    /// analysis queued (a job as the main one's: its claims go to `Reference::doc` when it comes back, its annotations
    /// drawn under its lines).
    fn open_reference(&mut self, d: Document) -> Result<(), String> {
        let main = self.doc()?;
        let mut r = crate::compare::Reference::new(d);
        r.align(main, &crate::compare::AlignBy::Auto)?;
        // its math lines (the main one's expressions), its analog lines shown as the main one's of the same name
        // (probe, offset, unit)
        derive_reference(&self.layout, &mut r);
        let mut jobs = r.doc.summary_jobs();
        jobs.push(r.doc.analysis_job(serde_json::json!({})));
        self.drop_reference();
        self.reference = Some(r);
        for j in jobs {
            self.queue(j);
        }
        self.compare_again();
        Ok(())
    }

    pub(crate) fn cancel_where(&mut self, which: impl Fn(JobKind, u64) -> bool) {
        for e in &self.entries {
            if which(e.info.kind, e.generation) && matches!(e.info.state, JobState::Pending | JobState::Running) {
                e.ctl.cancel();
            }
        }
        // the queued ones finish here (cancelled); those on a thread when they come back
        let mut keep = VecDeque::new();
        while let Some(j) = self.jobs.pop_front() {
            if which(j.kind, j.generation) {
                self.finish_job(j);
            } else {
                keep.push_back(j);
            }
        }
        self.jobs = keep;
    }

    // -----------------------------------------------------------------------------------------------------------
    // changing the state

    /// A recording opened in place of the one before: its layout kept when it has the same channels, its views
    /// fit, its summaries and analysis queued.
    pub fn open(&mut self, doc: Document) {
        // a cut's recording before is another recording's now: not kept for an undo that cannot come
        self.edits.drop_cuts();
        let before = self.open_inner(doc, true);
        self.find_beside();
        // (the same part read again: those there before stay where nothing was found)
        if let (Some(mut b), Some(now)) = (before, self.doc.as_ref())
            && now.beside.is_empty()
            && now.same_file(&b)
            && now.capture_id == b.capture_id
            && now.part == b.part
        {
            self.bring_beside(&mut b);
        }
    }

    /// `open`, its jobs queued or not; the recording before given back.
    pub(crate) fn open_inner(&mut self, mut doc: Document, jobs: bool) -> Option<Document> {
        self.cancel_doc_jobs();
        self.entries
            .retain(|e| !matches!(e.info.state, JobState::Done | JobState::Cancelled));
        let same = self.doc.as_ref().is_some_and(|d| {
            d.lines[..d.n_own_lines()]
                .iter()
                .map(|l| &l.name)
                .eq(doc.lines.iter().map(|l| &l.name))
        });
        // the layout kept in the file first (unless it is the file open, whose layout is as the user left it), then
        // the one before when the channels are the same, else a fresh one; a frontend may put its own (the user's
        // settings) over a fresh one (`layout_from_file`)
        let again = self.doc.as_ref().is_some_and(|d| d.same_file(&doc));
        // (the setup and the hints stay as the user left them, so what of them is unsaved stays so)
        doc.settings_dirty |= again && self.doc.as_ref().is_some_and(|d| d.settings_dirty);
        let kept = doc
            .view_layout
            .as_ref()
            .filter(|_| !again)
            .and_then(|v| serde_json::from_value::<Layout>(v.clone()).ok());
        // every marker hidden, as the file's layout has it (a file that keeps a layout says so either way; one
        // without, or the file open read again, leaves it as it is)
        if let Some(v) = doc.view_layout.as_ref().filter(|_| !again && kept.is_some()) {
            self.markers_hidden = v.get("markers_hidden").and_then(|h| h.as_bool()) == Some(true);
        }
        // the derived lines the layout names made before it is fitted (their channels kept)
        if let Some(l) = kept {
            derive(&l, &mut doc);
            self.layout = fit_layout(l, &doc);
        } else if !same {
            self.layout = Layout::for_document(&doc);
            // (the rows of buses hidden before: the same kind of bus has them hidden here too)
            self.layout.hidden_rows = self.kept_rows.clone();
        } else {
            derive(&self.layout, &mut doc);
            self.layout = fit_layout(std::mem::take(&mut self.layout), &doc);
        }
        // an analog line that is a digital signal's is read as one without being asked (while a capture runs its
        // samples are still coming: at its end)
        if !matches!(doc.source, crate::document::Source::Live { .. }) && !doc.analog.is_empty() {
            analog_maps(&self.layout, &mut doc);
            let l = &self.layout;
            let taken = |k: &str| l.derived.iter().any(|x| x.from == k) || l.digital_off.iter().any(|x| x == k);
            let auto = doc.auto_derived(taken);
            if !auto.is_empty() {
                self.layout.derived.extend(auto);
                derive(&self.layout, &mut doc);
                self.layout = fit_layout(std::mem::take(&mut self.layout), &doc);
            }
        }
        let (lo, hi) = doc.bounds();
        for v in &mut self.views {
            v.vp = Viewport::fit_in(lo, hi, v.vp.width);
            v.back.clear();
        }
        if doc.active.is_none() && !matches!(doc.source, crate::document::Source::Live { .. }) {
            doc.active = doc.find_active();
        }
        self.marker_anchor = None;
        self.tab_range = None;
        self.hover = None;
        self.cursors = [None, None];
        self.selection = None;
        self.item = None;
        self.item_from = None;
        self.search = Search {
            query: self.search.query.clone(),
            ..Default::default()
        };
        // the pattern's hits were the recording before's (the pattern kept)
        self.pattern.found = None;
        self.pattern.cur = None;
        self.pattern.job = None;
        self.periods.shown = None;
        self.delays.shown = None;
        // the measurements' quantities and limits: the file's, else the ones before for the same lines
        self.measure_setup_on_open(doc.view_measures.as_ref(), same, again);
        if !self.measures.setup.is_empty() || doc.view_measures.is_some() {
            doc.view_measures = self.setup_kept();
        }
        // the mask's: the file's, else the one before
        self.mask_on_open(&mut doc, again);
        if matches!(self.time_base, TimeBase::Marker(_)) || self.time_base == TimeBase::Wall && doc.wall_ns().is_none()
        {
            self.time_base = TimeBase::Start;
        }
        for l in &mut self.lists {
            l.invalidate();
        }
        analog_maps(&self.layout, &mut doc);
        self.tiles.clear();
        self.glitch_lines.clear();
        let names: Vec<String> = doc.lines.iter().map(|l| l.name.clone()).collect();
        if self.manual.iter().any(|b| crate::protocols::check(b, &names).is_some()) {
            self.manual.clear();
        }
        // the hints kept in the file (unless it is the file open: as the user left them); another recording starts
        // with none; one naming a line the recording has not is let go
        match doc.view_hints.as_ref().filter(|_| !again) {
            Some(h) => self.hints = crate::hints::from_analyze(h),
            None if !again => self.hints.clear(),
            None => {}
        }
        self.hints.retain(|h| h.check(&names).is_none());
        // the marker stream chosen and the segment analysed are the recording's (another starts with neither)
        if !again {
            self.marker_stream = None;
            self.segment = None;
        }
        if !self.hints.is_empty() || doc.view_hints.is_some() {
            doc.view_hints = Some(self.hints_entry());
        }
        for t in &mut self.terminals {
            t.invalidate();
        }
        // the reference aligned afresh to the new main one, as it was asked (else as both allow); its analog lines
        // shown as the main one's
        let mut ref_jobs = Vec::new();
        if let Some(r) = self.reference.as_mut()
            && derive_reference(&self.layout, r)
        {
            ref_jobs = r.doc.summary_jobs_from(r.doc.n_own_lines());
        }
        for j in ref_jobs {
            self.queue(j);
        }
        if let Some(r) = self.reference.as_mut() {
            let asked = r.asked.clone();
            if r.align(&doc, &asked).is_err() {
                let _ = r.align(&doc, &crate::compare::AlignBy::Auto);
            }
        }
        // the differences were the recording before's (found again below with the jobs)
        self.differences = None;
        self.difference = None;
        if !same {
            self.forget_buses();
        }
        if !jobs {
            let before = self.doc.replace(doc);
            // (its reading is there: a cut taken back)
            self.follow_buses();
            return before;
        }
        let summaries = doc.summary_jobs();
        let analysis = self.reading_job(&doc);
        let before = self.doc.replace(doc);
        for j in summaries {
            self.queue(j);
        }
        self.queue(analysis);
        if self.reference.is_some() {
            self.compare_again();
        }
        before
    }

    /// What a recording put back in place (a cut undone) lacks worked out: the summaries of lines not summarised
    /// to their end, and its analysis when it has none (it was let go before it came).
    pub(crate) fn queue_missing(&mut self) {
        let Some(d) = self.doc.as_ref() else { return };
        let n = d.n_ticks;
        let first = d
            .lines
            .iter()
            .position(|l| l.lod().built_until < n)
            .unwrap_or(d.lines.len());
        let mut jobs = if first < d.lines.len() {
            d.summary_jobs_from(first)
        } else {
            vec![]
        };
        if d.analysis.is_none() {
            jobs.push(self.reading_job(d));
        }
        for j in jobs {
            self.queue(j);
        }
    }

    /// The job that reads a recording: the automatic analysis, or the buses added by hand read as given and the lines
    /// they leave by the automatic analysis.
    fn reading_job(&self, d: &Document) -> Job {
        if self.manual.is_empty() {
            return d.analysis_job(self.job_hints());
        }
        // (a hint of a line that a bus added by hand has says nothing of the others)
        let given: Vec<&str> = (self.manual.iter())
            .flat_map(|b| b.pins.iter().map(|(_, l)| l.as_str()))
            .collect();
        let hints: Vec<crate::hints::Hint> = (self.hints.iter())
            .filter(|h| !h.lines().iter().any(|l| given.contains(l)))
            .cloned()
            .collect();
        let mut rest = self.job_hints_with(&hints);
        // (a segment is of the automatic analysis alone)
        crate::drafts::take_segment(&mut rest);
        d.decode_job(crate::protocols::spec(&self.manual), Some(rest))
    }

    /// The part read again (`reading_job`).
    pub(crate) fn decode_manual(&mut self) -> Result<(), String> {
        let j = self.reading_job(self.doc()?);
        self.queue(j);
        Ok(())
    }

    // -----------------------------------------------------------------------------------------------------------
    // the reading steered, its export, the terminals

    /// The hints analyze is told: the user's (`hints`) and the definitions directories' device packs (on a disk
    /// `device_dirs`, read without one `device_packs`).
    pub fn analysis_hints(&self) -> serde_json::Value {
        self.analysis_hints_with(&self.hints)
    }

    fn analysis_hints_with(&self, hints: &[crate::hints::Hint]) -> serde_json::Value {
        let mut h = crate::hints::analyze_hints(hints, &crate::hints::device_dirs(&self.definitions));
        // the device packs written in the app after those of the definitions chosen
        let mut defs = self.definitions.clone();
        defs.extend(crate::drafts::definitions(&self.drafts));
        if let (Some(p), Some(m)) = (crate::hints::device_packs(&defs), h.as_object_mut()) {
            m.insert("device_packs".into(), p);
        }
        h
    }

    /// The protocol tables in use: the definitions directories', then those written in the
    /// app. The analysis runs them, and a test run's checks of a protocol of one's own read by them.
    pub fn protocol_tables(&self) -> Vec<crate::hints::DefinitionFile> {
        let mut t = crate::hints::protocol_tables(&self.definitions);
        t.extend(crate::drafts::tables(&self.drafts));
        t
    }

    /// The hints the analysis job is given: `analysis_hints`, the protocol tables run after the engine
    /// (`drafts::HINTS_KEY`) and the marker dialects after them (`drafts::DIALECTS_KEY`): the definitions
    /// directories' (`hints::protocol_tables`, `marker_dialects`), then those written in the app.
    pub fn job_hints(&self) -> serde_json::Value {
        self.job_hints_with(&self.hints)
    }

    fn job_hints_with(&self, hints: &[crate::hints::Hint]) -> serde_json::Value {
        let mut h = self.analysis_hints_with(hints);
        let t = self.protocol_tables();
        let mut d = crate::hints::marker_dialects(&self.definitions);
        d.extend(crate::drafts::dialects(&self.drafts));
        for (key, v) in [(crate::drafts::HINTS_KEY, t), (crate::drafts::DIALECTS_KEY, d)] {
            if !v.is_empty()
                && let Some(m) = h.as_object_mut()
            {
                m.insert(key.into(), serde_json::json!(v));
            }
        }
        // the marker stream chosen and the segment analysed (`drafts::STREAM_KEY`, `SEGMENT_KEY`)
        if let Some(m) = h.as_object_mut() {
            if let Some(s) = &self.marker_stream {
                m.insert(crate::drafts::STREAM_KEY.into(), serde_json::json!(s));
            }
            if let Some(s) = &self.segment {
                m.insert(crate::drafts::SEGMENT_KEY.into(), serde_json::json!(s));
            }
        }
        h
    }

    /// The part read again when what the analysis is given changed.
    fn job_hints_changed(&mut self, before: serde_json::Value) -> Result<(), String> {
        if self.job_hints() != before && self.doc.is_some() {
            self.decode_manual()?;
        }
        Ok(())
    }

    /// The drafts changed: the part read again when what the analysis is given did.
    fn drafts_changed(&mut self, drafts: Vec<crate::hints::DefinitionFile>) -> Result<(), String> {
        let before = self.job_hints();
        self.drafts = drafts;
        self.job_hints_changed(before)
    }

    /// The drafts as the analysis settings list them, with what they did on the analysis in view.
    pub fn draft_rows(&self) -> Vec<crate::drafts::DraftRow> {
        crate::drafts::rows(&self.drafts, self.doc.as_ref().and_then(|d| d.analysis.as_ref()))
    }

    /// What the screen offers for the marker segments (§18.151): the UART data lines of the analysis in view and the
    /// dialects in use (WireSkein's `heading` first) to choose the marker stream from, the stream found and its
    /// segments, the segment analysed.
    pub fn marker_choices(&self) -> MarkerChoices {
        let mut lines: Vec<String> = vec![];
        for c in self.analysis().map(|a| a.claims.as_slice()).unwrap_or_default() {
            if c.protocol == "uart"
                && c.bus.is_none()
                && let Some((_, n)) = c.roles.iter().find(|(r, _)| r == "data")
                && !lines.contains(n)
            {
                lines.push(n.clone());
            }
        }
        let mut files = crate::hints::marker_dialects(&self.definitions);
        files.extend(crate::drafts::dialects(&self.drafts));
        let dialects = crate::drafts::dialects_read(&files)
            .0
            .into_iter()
            .map(|d| d.name)
            .collect();
        let a = self.analysis();
        MarkerChoices {
            lines,
            dialects,
            found: a.and_then(|a| a.segments.as_ref()).and_then(|r| r.found.clone()),
            segment: a.and_then(|a| a.segment.clone()),
            asked: self.segment.clone(),
            stream: self.marker_stream.clone().unwrap_or_default(),
        }
    }

    /// The protocol tables and marker dialects of each definitions directory in use as the settings list them under
    /// it, with what they did on the analysis in view (`definitions`' order).
    pub fn definition_rows(&self) -> Vec<Vec<crate::drafts::DraftRow>> {
        let a = self.doc.as_ref().and_then(|d| d.analysis.as_ref());
        self.definitions
            .iter()
            .map(|d| crate::drafts::table_rows(d, a))
            .collect()
    }

    /// The definitions directories on a disk read again (their protocol tables as they are now; their device packs
    /// are read by the engine each time).
    fn reread_definitions(&mut self) {
        for d in self.definitions.iter_mut().filter(|d| !d.from_files) {
            *d = crate::hints::definitions(&d.dir);
        }
    }

    /// The definitions in use changed: the part read again when the packs or the tables they give did.
    fn definitions_changed(&mut self, defs: Vec<crate::hints::Definitions>) -> Result<(), String> {
        use crate::hints::{device_dirs, device_packs, marker_dialects, protocol_tables};
        let again = device_dirs(&defs) != device_dirs(&self.definitions)
            || device_packs(&defs) != device_packs(&self.definitions)
            || protocol_tables(&defs) != protocol_tables(&self.definitions)
            || marker_dialects(&defs) != marker_dialects(&self.definitions);
        self.definitions = defs;
        if again && self.doc.is_some() {
            self.decode_manual()?;
        }
        Ok(())
    }

    /// The user's hints as the recording keeps them (`view/hints.json`: an analyze hints object, no directories).
    fn hints_entry(&self) -> serde_json::Value {
        crate::hints::analyze_hints(&self.hints, &[])
    }

    /// The hints changed: kept with the recording (written with its markers), the part read again.
    pub(crate) fn hints_changed(&mut self) -> Result<(), String> {
        let entry = self.hints_entry();
        let none = self.hints.is_empty();
        let d = self.doc_mut()?;
        d.settings_dirty |= d.view_hints.as_ref().map_or(!none, |h| *h != entry);
        d.view_hints = Some(entry);
        self.decode_manual()
    }

    /// Something for the frontend to take with the jobs' (`take_delivery`): an automated action's outcome.
    pub(crate) fn push_delivery(&mut self, d: Delivery) {
        self.deliveries.push_back(d);
    }

    /// What a job made for the frontend, in turn (an export to save, a file to keep, a notice, a failure).
    pub fn take_delivery(&mut self) -> Option<Delivery> {
        self.deliveries.pop_front()
    }

    /// Whether something waits to be taken (`take_delivery`).
    pub fn has_delivery(&self) -> bool {
        !self.deliveries.is_empty()
    }

    /// An export's text handed over: the analysis document to save, the annotation rows into the recording.
    fn deliver_export(&mut self, what: crate::analysis_export::ExportWhat, text: String) -> Result<Delivery, String> {
        use crate::analysis_export::ExportWhat;
        let lang = self.lang;
        let d = self.doc.as_mut().ok_or("no recording open")?;
        match what {
            ExportWhat::Analysis => {
                let stem = d.title.rsplit_once('.').map(|x| x.0).unwrap_or(&d.title).to_string();
                Ok(Delivery::Outcome(Outcome::Text {
                    name: format!("{stem}.analysis.json"),
                    mime: "application/json",
                    text,
                }))
            }
            ExportWhat::Segments => {
                let stem = d.title.rsplit_once('.').map(|x| x.0).unwrap_or(&d.title).to_string();
                Ok(Delivery::Outcome(Outcome::Text {
                    name: format!("{stem}.segments.json"),
                    mime: "application/json",
                    text,
                }))
            }
            ExportWhat::Annotations => match &d.source {
                crate::document::Source::Bytes { .. } => {
                    let (name, bytes) = d.put_annotations_bytes(&text)?;
                    Ok(Delivery::Outcome(Outcome::File {
                        name,
                        mime: "application/zip",
                        bytes,
                        origin: d.origin.clone(),
                        overwrite: false,
                    }))
                }
                #[cfg(feature = "native")]
                crate::document::Source::Path(_) => {
                    d.put_annotations(&text)?;
                    Ok(Delivery::Notice("msg.annotations_saved"))
                }
                _ => Err(crate::text::tr("save.as_wireskein_first", lang).into()),
            },
        }
    }

    /// The terminal a results list reads its bus as text in (`ListModel::text`; None: the list was never switched
    /// to text).
    pub fn list_terminal(&self, list: ListId) -> Option<crate::terminal::TermId> {
        self.terminals.iter().find(|t| t.of_list == Some(list)).map(|t| t.id)
    }

    /// Every list that reads as text has its terminal, showing the list's bus (made when first wanted, kept with
    /// its filter and its hex or text while the list is a table again, gone with the list).
    pub(crate) fn sync_list_terminals(&mut self) {
        use crate::terminal::{TermId, TermSource, TerminalModel};
        let wants: Vec<(ListId, usize)> = self.lists.iter().filter(|l| l.text).map(|l| (l.id, l.claim)).collect();
        for (list, claim) in wants {
            let source = Some(TermSource::Claim(claim));
            match self.terminals.iter_mut().find(|t| t.of_list == Some(list)) {
                Some(t) if t.source != source => {
                    t.source = source;
                    t.selected = None;
                    t.invalidate();
                }
                Some(_) => {}
                None => {
                    let mut t = TerminalModel::new(TermId(self.fresh()), source);
                    t.of_list = Some(list);
                    self.terminals.push(t);
                }
            }
        }
    }

    /// The terminals a recording's analysis can show, with their titles.
    pub fn terminal_sources(&self) -> Vec<(crate::terminal::TermSource, String)> {
        self.analysis().map(crate::terminal::sources).unwrap_or_default()
    }

    pub fn terminal(&self, id: crate::terminal::TermId) -> Option<&crate::terminal::TerminalModel> {
        self.terminals.iter().find(|t| t.id == id)
    }
    fn terminal_mut(&mut self, id: crate::terminal::TermId) -> Result<&mut crate::terminal::TerminalModel, String> {
        self.terminals
            .iter_mut()
            .find(|t| t.id == id)
            .ok_or(format!("no terminal {}", id.0))
    }

    /// The rows a terminal shows (its filter's).
    pub fn terminal_len(&mut self, id: crate::terminal::TermId) -> usize {
        let Some(a) = self.doc.as_ref().and_then(|d| d.analysis.as_ref()) else {
            return 0;
        };
        let Some(t) = self.terminals.iter_mut().find(|t| t.id == id) else {
            return 0;
        };
        t.rows(a).len()
    }

    /// Rows [first, first + count) of a terminal: each line with its time under the time base, its text, its side.
    pub fn terminal_rows(&mut self, id: crate::terminal::TermId, first: usize, count: usize) -> Vec<TermRow> {
        let axis = self.axis();
        let Some(a) = self.doc.as_ref().and_then(|d| d.analysis.as_ref()) else {
            return vec![];
        };
        let Some(t) = self.terminals.iter_mut().find(|t| t.id == id) else {
            return vec![];
        };
        let (lines, hex) = t.lines(a);
        let rows = t.rows(a);
        rows.iter()
            .enumerate()
            .skip(first)
            .take(count)
            .map(|(k, &i)| {
                let l = &lines[i];
                TermRow {
                    row: k,
                    line: i,
                    time: axis.label(l.s as f64),
                    text: l.text(hex),
                    side: l.side,
                    error: l.error,
                    complete: l.complete,
                    selected: t.selected == Some(i),
                }
            })
            .collect()
    }

    /// A terminal's rows as text to copy: a line each, its time, its side (a pair's: > or <) and its text.
    pub fn terminal_text(&mut self, id: crate::terminal::TermId) -> String {
        let pair = self
            .terminal(id)
            .and_then(|t| self.analysis().and_then(|a| t.source_in(a)))
            .is_some_and(|s| matches!(s, crate::terminal::TermSource::Relation(_)));
        let n = self.terminal_len(id);
        self.terminal_rows(id, 0, n)
            .iter()
            .map(|r| {
                let side = if !pair {
                    ""
                } else if r.side == 0 {
                    "> "
                } else {
                    "< "
                };
                format!("{}\t{side}{}\n", r.time, r.text)
            })
            .collect()
    }

    /// The row a terminal should bring into view, taken (a frontend scrolls to it once): the one asked for (a line
    /// chosen, the item chosen elsewhere), else, while it follows, the line at the focused view's centre when the
    /// view moved since.
    pub fn take_terminal_scroll(&mut self, id: crate::terminal::TermId) -> Option<usize> {
        let vp = self.view().vp;
        let centre = vp.t_of(vp.width / 2.0) as Tick;
        let a = self.doc.as_ref().and_then(|d| d.analysis.as_ref())?;
        let t = self.terminals.iter_mut().find(|t| t.id == id)?;
        if let Some(r) = t.scroll_to.take() {
            t.followed = Some(centre);
            return Some(r);
        }
        if !t.follow || t.followed == Some(centre) {
            return None;
        }
        t.followed = Some(centre);
        t.row_at(a, centre)
    }

    fn show_terminal_line(&mut self, id: crate::terminal::TermId, row: usize) -> Result<(), String> {
        let a = self
            .doc
            .as_ref()
            .and_then(|d| d.analysis.as_ref())
            .ok_or("no analysis")?;
        let t = self
            .terminals
            .iter_mut()
            .find(|t| t.id == id)
            .ok_or("no such terminal")?;
        let (lines, _) = t.lines(a);
        let rows = t.rows(a);
        let i = *rows.get(row).ok_or(format!("row {row} of {}", rows.len()))?;
        t.selected = Some(i);
        let (s, e) = (lines[i].s, lines[i].e.max(lines[i].s + 1));
        // a line lost in the view (out of it, or under a twentieth of it): zoomed until it takes a third of it
        let vp = self.view().vp;
        let w = (e - s) as f64;
        if (s as f64) < vp.t0 || (e as f64) > vp.t1() || w * 20.0 < vp.span() {
            let span = (w * 3.0).max(vp.width as f64 / crate::MAX_PX_PER_TICK);
            let c = (s + e) as f64 / 2.0;
            self.set_view(Viewport::showing(c - span / 2.0, c + span / 2.0, vp.width), true);
        }
        // the view moved to it: the terminal stays where it was clicked
        let vp = self.view().vp;
        if let Ok(t) = self.terminal_mut(id) {
            t.followed = Some(vp.t_of(vp.width / 2.0) as Tick);
        }
        Ok(())
    }

    /// The next / previous NG section of the run on this recording from the view's centre, shown.
    fn jump_ng(&mut self, forward: bool) -> Result<(), String> {
        let v = self.view().vp;
        let c = v.t_of(v.width / 2.0);
        let n = self.doc()?.n_ticks;
        let ng: Vec<(usize, (Tick, Tick))> = self
            .run_sections()
            .into_iter()
            .filter(|(_, s)| s.status == crate::run::RunStatus::Ng)
            .map(|(i, s)| (i, s.window.unwrap_or((0, n))))
            .collect();
        let mid = |w: &(Tick, Tick)| (w.0 + w.1) as f64 / 2.0;
        let pick = if forward {
            ng.iter().find(|(_, w)| mid(w) > c + v.tpp)
        } else {
            ng.iter().rev().find(|(_, w)| mid(w) < c - v.tpp)
        };
        let (i, _) = pick.ok_or("no more NG")?;
        self.show_section(*i)
    }

    /// A section of the run shown (its capture opened when another is open).
    /// Whether verdict `i` of the recording is on another part than the one in view, with markers not written
    /// back (showing it reads that part again: asked first).
    fn verdict_elsewhere(&self, i: usize) -> bool {
        self.doc.as_ref().is_some_and(|d| {
            d.markers.dirty
                && !matches!(d.source, crate::document::Source::Memory(_))
                && d.verdicts
                    .get(i)
                    .and_then(|v| d.part_of_number(v.part))
                    .is_some_and(|k| k != d.part)
        })
    }

    /// Where a row of the run beside the recording's verdicts goes (`Command::ShowCompared`): the run's section of
    /// that path on this recording (the part in view first), else the recording's verdict (the part in view first).
    fn compared_target(&self, path: &str) -> Option<Compared> {
        let d = self.doc.as_ref()?;
        let part = d.part_number();
        let file = self.file_name();
        if let Some(r) = &self.run {
            let mine: Vec<(usize, &crate::run::RunSection)> = r
                .sections
                .iter()
                .enumerate()
                .filter(|(_, s)| s.path == path && s.file.is_some() && s.file == file)
                .collect();
            if let Some((i, _)) = mine.iter().find(|(_, s)| s.part == part).or(mine.first()) {
                return Some(Compared::Run(*i));
            }
        }
        let v: Vec<(usize, &crate::run::RunSection)> =
            d.verdicts.iter().enumerate().filter(|(_, s)| s.path == path).collect();
        v.iter()
            .find(|(_, s)| s.part == part)
            .or(v.first())
            .map(|(i, _)| Compared::Verdict(*i))
    }

    fn show_section(&mut self, i: usize) -> Result<(), String> {
        if self.run.is_none() {
            return self.show_verdict(i);
        }
        self.show_run_section(i)
    }

    /// Verdict `i` of the recording open shown: its part opened first when another is in view.
    fn show_verdict(&mut self, i: usize) -> Result<(), String> {
        {
            let d = self.doc()?;
            let s = d.verdicts.get(i).ok_or("no such section")?;
            let window = s.window;
            match d.part_of_number(s.part) {
                Some(k) if k != d.part => {
                    let d = d.reopen(k)?;
                    self.open(d);
                }
                Some(_) => {}
                None => return Err(format!("no part {} in the recording", s.part)),
            }
            let (a, b) = window.unwrap_or((0, self.doc()?.n_ticks));
            let pad = ((b - a) as f64 * 0.05).max(1.0);
            let w = self.view().vp.width;
            self.set_view(Viewport::showing(a as f64 - pad, b as f64 + pad, w), true);
            Ok(())
        }
    }

    /// Section `i` of the run shown (its capture opened first when it is not the one in view).
    fn show_run_section(&mut self, i: usize) -> Result<(), String> {
        let s = self
            .run
            .as_ref()
            .and_then(|r| r.sections.get(i))
            .ok_or("no such section")?;
        let file = s.file.clone().ok_or_else(|| s.why.clone())?;
        let (part, window) = (s.part, s.window);
        let here = self.file_name().as_deref() == Some(file.as_str()) && self.doc()?.part_number() == part;
        if !here {
            #[cfg(feature = "native")]
            {
                let dir = self.run.as_ref().map(|r| r.dir.clone()).unwrap_or_default();
                let mut d = Document::open_path(&std::path::Path::new(&dir).join(&file), 0)?;
                if let Some(k) = d.parts.iter().position(|p| p.number == part).filter(|&k| k != 0) {
                    d = d.reopen(k)?;
                }
                self.open(d);
            }
            #[cfg(not(feature = "native"))]
            return Err(crate::text::tr("msg.native_only", self.lang).into());
        }
        let n = self.doc()?.n_ticks;
        let (a, b) = window.unwrap_or((0, n));
        let pad = ((b - a) as f64 * 0.05).max(1.0);
        let w = self.view().vp.width;
        self.set_view(Viewport::showing(a as f64 - pad, b as f64 + pad, w), true);
        Ok(())
    }

    /// The focused view set (kept inside the part), the one before kept to go back to; linked views follow.
    fn set_view(&mut self, vp: Viewport, remember: bool) {
        let (lo, hi) = self.bounds();
        let vp = vp.clamped_in(lo, hi);
        let v = self.view_mut();
        if remember && v.vp != vp {
            v.back.push(v.vp);
            if v.back.len() > BACK_MAX {
                v.back.remove(0);
            }
        }
        v.vp = vp;
        let (id, linked) = (v.id, v.linked);
        if linked {
            for o in self.views.iter_mut().filter(|o| o.id != id && o.linked) {
                o.vp = Viewport::showing(vp.t0, vp.t1(), o.vp.width).clamped_in(lo, hi);
            }
        }
    }

    /// The focused view moved so tick t is in it (centred when it was out of it).
    pub(crate) fn reveal(&mut self, a: Tick, b: Tick) {
        let vp = self.view().vp;
        if (a as f64) < vp.t0 || (b as f64) > vp.t1() {
            let mut v = vp;
            if ((b - a) as f64) > vp.span() * 0.9 {
                v = Viewport::showing(a as f64, b as f64, vp.width).zoomed(0.8, vp.width / 2.0);
            } else {
                v.t0 = (a + b) as f64 / 2.0 - vp.span() / 2.0;
            }
            self.set_view(v, true);
        }
    }

    fn snapped(&self, t: Tick) -> Tick {
        if !self.snap {
            return t;
        }
        let Some(d) = &self.doc else { return t };
        let within = (self.view().vp.tpp * SNAP_PX as f64).ceil().max(1.0) as Tick;
        if let (Some(rl), Some(r)) = (self.hover_ref, self.other(self.hover_of)) {
            // over a line of another recording: its nearest edge, on the main one's time
            let rt = r.to_ref(t as f64).round() as Tick;
            let rw = ((within as f64) / r.scale).ceil().max(1.0) as Tick;
            return measure::nearest_edge(&r.doc, Some(rl), rt, rw)
                .map(|e| r.to_main(e as f64).round() as Tick)
                .unwrap_or(t);
        }
        measure::nearest_edge(d, self.hover.and_then(|h| h.1), t, within).unwrap_or(t)
    }

    /// A results list shows what `item` is one of, its bus and its layer: the one that does already, else the first
    /// that follows. `front`: it was pressed on the waveform - the results come to the front of the lists (folded,
    /// they stay so), and a filter that leaves the item out is let go, so its row is there to be chosen.
    fn list_to(&mut self, item: ItemRef, front: bool) {
        let shows = |l: &ListModel| (l.claim, l.layer) == (item.claim, item.layer);
        let Some(a) = self.doc.as_ref().and_then(|d| d.analysis.as_ref()) else {
            return;
        };
        if a.layer(item.claim, item.layer).is_none_or(|l| item.row >= l.len()) {
            return;
        }
        let at = self.lists.iter().position(|l| l.follow && shows(l));
        let Some(at) = at.or_else(|| self.lists.iter().position(|l| l.follow)) else {
            return;
        };
        let l = &mut self.lists[at];
        if !shows(l) {
            (l.claim, l.layer, l.away) = (item.claim, item.layer, None);
            l.hidden.clear();
            l.invalidate();
        }
        if front {
            if !l.filter.is_empty() && l.position_of(a, item.row).is_none() {
                l.filter.clear();
                l.invalidate();
            }
            self.screen.bottom = crate::ribbon::Bottom::Results;
        }
        self.sync_list_terminals();
    }

    /// An item chosen: the lists and terminals that follow go to it, the view is moved so that it is seen. `pressed`: on
    /// the waveform.
    fn select_item(&mut self, item: ItemRef, from: Option<ListId>, pressed: bool) -> Result<(), String> {
        let a = self.analysis().ok_or("no analysis")?;
        let l = a.layer(item.claim, item.layer).ok_or("no such layer")?;
        if item.row >= l.len() {
            return Err(format!("row {} of {}", item.row, l.len()));
        }
        let (it, instant) = (*l.track.item(item.row), l.track.instant());
        self.item = Some(item);
        self.item_from = from;
        // the lists that follow: to its row, or the row at its time
        let doc = self.doc.as_ref().ok_or("no recording open")?;
        let a = doc.analysis.as_ref().ok_or("no analysis")?;
        for list in &mut self.lists {
            if !list.follow || Some(list.id) == from {
                continue;
            }
            let row = if (list.claim, list.layer) == (item.claim, item.layer) {
                Some(item.row)
            } else {
                list.layer(a).and_then(|l| l.track.index_at(it.s))
            };
            list.scroll_to = row.and_then(|r| list.position_of(a, r));
        }
        // and the terminals that follow: to the line at its time
        for t in &mut self.terminals {
            if t.follow {
                t.scroll_to = t.row_at(a, it.s);
            }
        }
        if self.view().follow || from.is_none() {
            let vp = self.view().vp;
            // (one pressed on the waveform was seen there, and an event at an instant - a START, a STOP - has no width
            // to zoom to: the view keeps its zoom)
            if ((it.e - it.s) as f64) < 3.0 * vp.tpp && !instant && !pressed {
                // too narrow to see: zoomed in until it takes a twentieth of the view
                let span = ((it.e - it.s) as f64 * 20.0).max(vp.width as f64 / crate::MAX_PX_PER_TICK);
                let c = (it.s + it.e) as f64 / 2.0;
                self.set_view(Viewport::showing(c - span / 2.0, c + span / 2.0, vp.width), true);
            } else {
                self.reveal(it.s, it.e);
            }
        }
        Ok(())
    }

    fn jump_error(&mut self, forward: bool) -> Result<(), String> {
        let a = self.analysis().ok_or(crate::text::tr("msg.no_analysis", self.lang))?;
        let vp = self.view().vp;
        let center = vp.t_of(vp.width / 2.0) as Tick;
        let mut best: Option<(Tick, ItemRef)> = None;
        for (ci, c) in a.claims.iter().enumerate() {
            let Some(l) = c.layers.first() else { continue };
            let cur = self.item.filter(|s| s.claim == ci && s.layer == 0).map(|s| s.row);
            let got = if forward {
                l.track.next_bad(cur, center)
            } else {
                l.track.prev_bad(cur, center)
            };
            if let Some(i) = got {
                let s = l.track.item(i).s;
                if best.is_none_or(|(bs, _)| (forward && s < bs) || (!forward && s > bs)) {
                    best = Some((
                        s,
                        ItemRef {
                            claim: ci,
                            layer: 0,
                            row: i,
                        },
                    ));
                }
            }
        }
        let (s, item) = best.ok_or("no more errors")?;
        self.list_to(item, false);
        self.select_item(item, None, false)?;
        let v = self.view().vp;
        self.set_view(
            Viewport {
                t0: s as f64 - v.span() / 2.0,
                ..v
            },
            true,
        );
        Ok(())
    }

    fn go_to(&mut self, t: Tick) {
        let v = self.view().vp;
        self.set_view(
            Viewport {
                t0: t as f64 - v.span() / 2.0,
                ..v
            },
            true,
        );
    }

    /// A change of state. An error leaves the state as it was (and is kept in `last_error`).
    pub fn apply(&mut self, cmd: Command) -> Result<Outcome, String> {
        if self.recording {
            self.log.push(cmd.clone());
        }
        let by = crate::detail::chosen_by(&cmd);
        let was = crate::detail::Before::of(self);
        let r = self.apply_journaled(cmd).map_err(|e| crate::text::said(&e, self.lang));
        if r.is_ok() {
            self.choose_after(by, was);
        }
        self.last_error = r.as_ref().err().cloned();
        self.refresh_stats();
        r
    }

    pub(crate) fn apply_inner(&mut self, cmd: Command) -> Result<Outcome, String> {
        use Command as C;
        if self.captured.is_some() && self.lets_go(&cmd) {
            // a capture's recording waits for the answer about the one open
            return Err(crate::text::tr("unsaved.answer_first", self.lang).into());
        }
        if self.ask_unsaved && matches!(cmd, C::Close | C::Quit) && self.capture.under_way() {
            let title = self.capture.run.as_ref().map(|r| r.name.clone()).unwrap_or_default();
            self.confirm = Some(Confirm {
                unsaved: Unsaved {
                    title,
                    capture: false,
                    new_file: false,
                    other_format: false,
                    markers: false,
                    notes: false,
                    settings: false,
                    moved: false,
                },
                then: match cmd {
                    C::Quit => Then::Quit,
                    c => Then::Command(Box::new(c)),
                },
                reason: Reason::Capturing,
            });
            return Ok(Outcome::None);
        }
        if self.ask_unsaved
            && self.lets_go(&cmd)
            && let Some(u) = self.unsaved()
            && !(matches!(cmd, C::Reload) && u.settings_alone())
        {
            // asked first (`confirm`); the command waits for the answer
            self.confirm = Some(Confirm {
                unsaved: u,
                then: match cmd {
                    C::Quit => Then::Quit,
                    c => Then::Command(Box::new(c)),
                },
                reason: Reason::Unsaved,
            });
            return Ok(Outcome::None);
        }
        // (a capture handed over from another tab: the rows of buses hidden there are hidden in its recording too)
        if let C::Capture(CaptureCmd::StartFrom(h)) = &cmd {
            self.kept_rows = h.rows.clone();
        }
        match cmd {
            C::Quit => self.quit = true,
            // the journal's (`undo`), here only when one waited for the answer about an unsaved recording
            c @ (C::Undo | C::Redo | C::EndDrag) => return self.apply_journaled(c),
            C::Unsaved(a) => return self.answer(a),
            C::OpenPath { path, part } => {
                #[cfg(feature = "native")]
                {
                    let p = std::path::Path::new(&path);
                    let d = self.recording_at(p, part)?;
                    let in_run = self
                        .run
                        .as_ref()
                        .is_some_and(|r| p.parent().is_some_and(|d| d == std::path::Path::new(&r.dir)));
                    if !in_run {
                        self.drop_run();
                    }
                    self.open(d);
                }
                #[cfg(not(feature = "native"))]
                {
                    let _ = (path, part);
                    return Err(crate::text::tr("msg.native_only", self.lang).into());
                }
            }
            C::Reload => {
                #[cfg(feature = "native")]
                {
                    let d = self.doc()?;
                    let crate::document::Source::Path(p) = &d.source else {
                        return Err(crate::text::tr("disk.not_a_file", self.lang).into());
                    };
                    let p = p.clone();
                    // the same part when the file still has it
                    let part = d.part;
                    let nd = (self.taken_ahead(&p, part))
                        .unwrap_or_else(|| Document::open_path(&p, part))
                        .or_else(|_| Document::open_path(&p, 0))?;
                    let views: Vec<Viewport> = self.views.iter().map(|v| v.vp).collect();
                    self.open(nd);
                    self.disk_kept = None;
                    // the views where they were (as far as the file now goes)
                    let (lo, hi) = self.bounds();
                    for (v, vp) in self.views.iter_mut().zip(views) {
                        v.vp = vp.clamped_in(lo, hi);
                    }
                }
                #[cfg(not(feature = "native"))]
                return Err(crate::text::tr("msg.native_only", self.lang).into());
            }
            C::KeepOpenVersion => {
                #[cfg(feature = "native")]
                {
                    let d = self.doc()?;
                    if let crate::document::Source::Path(p) = &d.source {
                        self.disk_kept = crate::document::DiskStamp::of(p);
                    }
                }
            }
            C::OpenBytes { name, bytes, part } => {
                let d = self.recording(&name, bytes, part)?;
                self.drop_run();
                self.open(d);
            }
            C::CropToRange => {
                let (a, b) = self.selection.ok_or("no range selected")?;
                self.crop(a.min(b), a.max(b))?;
            }
            C::DeleteBefore => {
                let t = self
                    .cut_at(true)
                    .ok_or_else(|| crate::text::tr("msg.no_cut", self.lang).to_string())?;
                let n = self.doc()?.n_ticks;
                self.crop(t, n)?;
            }
            C::DeleteAfter => {
                let t = self
                    .cut_at(false)
                    .ok_or_else(|| crate::text::tr("msg.no_cut", self.lang).to_string())?;
                self.crop(0, t)?;
            }
            C::CropToView => {
                let (a, b) = self
                    .view_range()
                    .ok_or_else(|| crate::text::tr("msg.no_cut", self.lang).to_string())?;
                self.crop(a, b)?;
            }
            C::OpenBytesFrom {
                name,
                bytes,
                part,
                origin,
            } => {
                let mut d = self.recording(&name, bytes, part)?;
                d.origin = Some(origin);
                self.drop_run();
                self.open(d);
            }
            C::OpenSynth { changes, lines } => self.open(Document::synth(changes, lines)),
            C::OpenPart(k) => {
                let d = self.doc()?.reopen(k)?;
                self.open(d);
            }
            C::Capture(CaptureCmd::Save { path }) => self.save_captured(&path)?,
            C::Capture(c @ CaptureCmd::SetHow(crate::rate::How::Hand)) => {
                // by hand: where it is set, shown (with nothing open the start screen has it in place: nothing
                // drops over the setup)
                self.capture.apply(c, self.lang)?;
                if self.doc.is_some() || self.run.is_some() {
                    return Ok(Outcome::Ui(UiAction::Capture));
                }
            }
            C::Capture(CaptureCmd::Start) if self.captures_in_tab() => return self.capture_to_tab(false),
            C::Capture(CaptureCmd::RepeatLast) if self.captures_in_tab() => return self.capture_to_tab(true),
            C::Capture(CaptureCmd::TryDemo) if self.captures_in_tab() => {
                // (the demo's form here too; its capture in a tab of its own: opened and fitted there)
                self.capture.apply(CaptureCmd::Demo, self.lang)?;
                self.capture_handoff = Some(self.handoff());
                return Ok(Outcome::Ui(UiAction::CaptureInTab));
            }
            C::Capture(CaptureCmd::Demo) => {
                self.capture.apply(CaptureCmd::Demo, self.lang)?;
                return Ok(Outcome::Ui(UiAction::Capture));
            }
            C::Capture(CaptureCmd::ExportPresets) => {
                return Ok(Outcome::Text {
                    name: "wireskein-presets.json".into(),
                    mime: "application/json",
                    text: crate::capture::presets_text(&self.capture.presets),
                });
            }
            C::Capture(CaptureCmd::SoftFromPattern) => {
                // the pattern panel's pattern (and stages) as the stream's software trigger, lines by name
                let (pattern, stages) = (self.pattern.pattern.clone(), self.pattern.stages.clone());
                if pattern.is_empty() {
                    return Err(crate::text::tr("soft.no_pattern", self.lang).into());
                }
                let mut f = self.capture.settings.soft.clone().unwrap_or_default();
                f.what = crate::capture::SoftWhat::Pattern { pattern, stages };
                self.capture.apply(CaptureCmd::SetSoft(Some(*f)), self.lang)?;
            }
            C::Capture(c) => {
                let lang = self.lang;
                let follow = matches!(c, CaptureCmd::FollowLive(true));
                let starts = matches!(c, CaptureCmd::Start | CaptureCmd::RepeatLast) && !self.capture.capturing();
                let mut r = self.capture.apply(c, lang);
                if starts && let Err(e) = r {
                    r = Err(self.not_started(e));
                }
                if let Some(d) = self.capture.live_doc.take() {
                    self.open_live(d);
                }
                if let Some(l) = self.capture.ended.take() {
                    self.live_ended(l);
                }
                r?;
                if follow {
                    self.pump_live();
                }
            }
            C::Close => {
                self.drop_reference();
                self.cancel_all();
                self.doc = None;
                self.drop_run();
                self.tiles.clear();
            }
            C::OpenRun { path, capture } => {
                #[cfg(feature = "native")]
                {
                    // run.json read and the capture opened at once; the verification (every capture judged) is a
                    // job: its results and sections come to the run when it is done
                    let p = std::path::Path::new(&path);
                    let run = crate::run::RunView::read(p)?;
                    let k = capture.unwrap_or(0);
                    let file = run.captures.get(k).ok_or("the run has no such capture")?;
                    let d = Document::open_path(&std::path::Path::new(&run.dir).join(file), 0)?;
                    self.drop_run();
                    self.run = Some(run);
                    self.open(d);
                    self.queue(crate::job::VerifyWork::job_with(p, self.protocol_tables()));
                }
                #[cfg(not(feature = "native"))]
                {
                    let _ = (path, capture);
                    return Err(crate::text::tr("msg.native_only", self.lang).into());
                }
            }
            C::OpenRunCapture(k) => {
                #[cfg(feature = "native")]
                {
                    let run = self.run.as_ref().ok_or("no run open")?;
                    let file = run.captures.get(k).ok_or("the run has no such capture")?;
                    let d = Document::open_path(&std::path::Path::new(&run.dir).join(file), 0)?;
                    self.open(d);
                }
                #[cfg(not(feature = "native"))]
                {
                    let _ = k;
                    return Err(crate::text::tr("msg.native_only", self.lang).into());
                }
            }
            C::OpenRunGiven { dir, captures } => {
                self.drop_run();
                self.run = Some(crate::run::RunView::given(&dir, captures));
            }
            C::OpenRunText { dir, run_json } => {
                let run = crate::run::RunView::parse(&dir, &run_json)?;
                self.drop_run();
                self.run = Some(run);
            }
            C::RunVerified {
                dir,
                report,
                sections,
                error,
            } => {
                let run = self.run.as_mut().filter(|r| r.dir == dir).ok_or("not the run open")?;
                match error {
                    Some(e) => run.error = Some(e),
                    None => {
                        run.given_report(&report, &sections);
                        self.auto.runs_done += 1;
                    }
                }
                self.tiles.clear();
            }
            C::OpenRunCaptureBytes {
                capture,
                bytes,
                part,
                origin,
            } => {
                let run = self.run.as_ref().ok_or("no run open")?;
                let name = run.captures.get(capture).ok_or("the run has no such capture")?.clone();
                let mut d = Document::from_bytes(&name, Arc::new(bytes), 0)?;
                d.origin = origin;
                if let Some(k) = part
                    .and_then(|n| d.parts.iter().position(|p| p.number == n))
                    .filter(|&k| k != 0)
                {
                    d = d.reopen(k)?;
                }
                self.open(d);
            }
            C::CloseRun => self.drop_run(),
            C::RunNgOnly(on) => self.run_ng_only = on,
            C::RunSort { column, desc } => self.run_sort = column.map(|c| (c, desc)),
            C::OpenReference { path } => {
                #[cfg(feature = "native")]
                {
                    let d = self.recording_at(std::path::Path::new(&path), 0)?;
                    self.open_reference(d)?;
                }
                #[cfg(not(feature = "native"))]
                {
                    let _ = path;
                    return Err(crate::text::tr("msg.native_only", self.lang).into());
                }
            }
            C::OpenReferenceBytes { name, bytes } => {
                let d = self.recording(&name, bytes, 0)?;
                self.open_reference(d)?;
            }
            C::OpenBeside { path } => {
                #[cfg(feature = "native")]
                {
                    let d = self.recording_at(std::path::Path::new(&path), 0)?;
                    self.open_beside(d)?;
                }
                #[cfg(not(feature = "native"))]
                {
                    let _ = path;
                    return Err(crate::text::tr("msg.native_only", self.lang).into());
                }
            }
            C::OpenBesideBytes { name, bytes, origin } => {
                let mut d = self.recording(&name, bytes, 0)?;
                d.origin = origin;
                self.open_beside(d)?;
            }
            C::CloseReference => {
                if self.reference.is_none() {
                    return Err(crate::text::tr("ref.none", self.lang).into());
                }
                self.drop_reference();
            }
            C::SetReferenceMath { own } => {
                let r = self
                    .reference
                    .as_mut()
                    .ok_or_else(|| crate::text::tr("ref.none", self.lang).to_string())?;
                r.math_own = own;
                self.derive_reference();
            }
            C::SetReferenceDerived { own } => {
                let r = self
                    .reference
                    .as_mut()
                    .ok_or_else(|| crate::text::tr("ref.none", self.lang).to_string())?;
                r.derived_own = own;
                self.derive_reference();
            }
            C::AlignReference(by) => {
                let main = self.doc.as_ref().ok_or("no recording open")?;
                let r = self
                    .reference
                    .as_mut()
                    .ok_or_else(|| crate::text::tr("ref.none", self.lang).to_string())?;
                // (moved by hand: how fast its clock runs against the main's stays as it was found)
                let scale = r.scale;
                r.align(main, &by)?;
                if matches!(by, crate::compare::AlignBy::Offset { .. }) {
                    r.scale = scale;
                }
                self.tiles.clear();
                self.compare_again();
            }
            C::ShiftReference { seconds } => {
                let hz = self.doc.as_ref().ok_or("no recording open")?.tick_hz;
                let r = self.reference.as_ref();
                let r = r.ok_or_else(|| crate::text::tr("ref.none", self.lang).to_string())?;
                let seconds = r.offset_s(hz) + seconds;
                return self.apply(C::AlignReference(crate::compare::AlignBy::Offset { seconds }));
            }
            C::ShiftBeside { of, seconds } => self.shift_beside(of, seconds)?,
            C::HideBesideClaim { of, claim, hidden } => self.hide_beside_claim(of, claim, hidden)?,
            C::CloseBeside { of } => self.close_beside(of)?,
            C::SaveReferenceAlignment => {
                let main = self.doc.as_ref().ok_or("no recording open")?;
                let r = self.reference.as_mut();
                let r = r.ok_or_else(|| crate::text::tr("ref.none", self.lang).to_string())?;
                let Some(id) = main.capture_id.clone() else {
                    return Err(crate::text::tr("ref.save_no_id", self.lang).into());
                };
                if r.by == crate::compare::AlignBy::File {
                    return Ok(Outcome::None); // as its file has it already
                }
                let given = r.doc.save_alignment(&main.title, &id, &r.entry(main.tick_hz))?;
                r.by = crate::compare::AlignBy::File;
                if let Some((name, bytes)) = given {
                    return Ok(Outcome::File {
                        name,
                        mime: "application/zip",
                        bytes,
                        origin: r.doc.origin.clone(),
                        overwrite: false,
                    });
                }
            }
            C::SetDiffTolerance { seconds } => {
                if seconds.is_some_and(|t| !t.is_finite() || t < 0.0) {
                    return Err("a tolerance of 0 s or more".into());
                }
                self.diff_tolerance_s = seconds;
                if self.reference.is_some() {
                    self.compare_again();
                }
            }
            C::NextDifference => self.jump_difference(true)?,
            C::PrevDifference => self.jump_difference(false)?,
            C::ShowDifference(i) => self.show_difference(i)?,
            C::SetDiffPair { main, reference } => {
                let d = self.doc()?;
                let r = self
                    .reference
                    .as_ref()
                    .ok_or_else(|| crate::text::tr("ref.none", self.lang).to_string())?;
                if d.line_index(&main).is_none() {
                    return Err(format!("{main}: no such line in the main recording"));
                }
                if let Some(x) = &reference
                    && r.doc.line_index(x).is_none()
                {
                    return Err(format!("{x}: no such line in the reference"));
                }
                self.diff_pairs.retain(|(m, _)| *m != main);
                // the pair it would have by name is no pair the user set
                if reference.as_deref() != Some(main.as_str()) {
                    self.diff_pairs.push((main, reference));
                }
                self.compare_again();
            }
            C::ResetDiffPairs => {
                self.diff_pairs.clear();
                if self.reference.is_some() {
                    self.compare_again();
                }
            }
            C::HideReferenceClaim { claim, hidden } => {
                let r = self
                    .reference
                    .as_mut()
                    .ok_or_else(|| crate::text::tr("ref.none", self.lang).to_string())?;
                let a = r.doc.analysis.as_ref().ok_or("no such bus")?;
                r.layout.hide_bus(&a.claims, claim, hidden).ok_or("no such bus")?;
            }
            C::NextNg => self.jump_ng(true)?,
            C::PrevNg => self.jump_ng(false)?,
            C::ShowSection(i) => self.show_section(i)?,
            C::ShowCompared { path } => match self.compared_target(&path) {
                Some(Compared::Run(i)) => self.show_run_section(i)?,
                Some(Compared::Verdict(i)) => self.show_verdict(i)?,
                None => return Err(format!("no section {path}")),
            },
            C::Analyze { mut hints } => {
                // the definitions directories read again (a table changed in an editor), and their tables and dialects
                // and those written here run after the engine unless the hints carry their own
                self.reread_definitions();
                let ours = self.job_hints();
                for key in [crate::drafts::HINTS_KEY, crate::drafts::DIALECTS_KEY] {
                    if hints.get(key).is_none()
                        && let (Some(t), Some(m)) = (ours.get(key), hints.as_object_mut())
                    {
                        m.insert(key.into(), t.clone());
                    }
                }
                let j = self.doc()?.analysis_job(hints);
                self.manual.clear();
                self.queue(j);
            }
            C::AnalyzeRange { range } => {
                let d = self.doc_mut()?;
                // (within the range shown: None is all of that)
                let (lo, hi) = d.bounds();
                let r = range.map(|(a, b)| (a.min(b).clamp(lo, hi), a.max(b).clamp(lo, hi)));
                if r.is_some_and(|(a, b)| b <= a) {
                    return Err("an empty range".into());
                }
                d.set_analysis_range(r);
                self.decode_manual()?;
            }
            C::AddManualBus(bus) => {
                let names: Vec<String> = self.doc()?.lines.iter().map(|l| l.name.clone()).collect();
                if let Some(e) = crate::protocols::check(&bus, &names) {
                    return Err(e);
                }
                self.manual.push(bus);
                self.bus_added = true;
                self.decode_manual()?;
            }
            C::RemoveManualBus(i) => {
                if i >= self.manual.len() {
                    return Err(format!("no bus {i} asked for"));
                }
                self.manual.remove(i);
                self.decode_manual()?;
            }
            C::AddHint(h) => {
                let names: Vec<String> = self.doc()?.lines.iter().map(|l| l.name.clone()).collect();
                if let Some(e) = h.check(&names) {
                    return Err(e);
                }
                // a hint of the same lines' reading in place of the one before ("it is" / "not" of one reading)
                self.hints.retain(|x| *x != h);
                self.hints.push(h);
                self.hints_changed()?;
            }
            C::RemoveHint(i) => {
                if i >= self.hints.len() {
                    return Err(format!("no hint {i}"));
                }
                self.hints.remove(i);
                self.hints_changed()?;
            }
            C::ClearHints => {
                self.hints.clear();
                if self.doc.is_some() {
                    self.hints_changed()?;
                }
            }
            C::SetDefinitions(dirs) => {
                // those read from files stay, after these
                let mut defs: Vec<crate::hints::Definitions> =
                    dirs.iter().map(|d| crate::hints::definitions(d)).collect();
                defs.extend(self.definitions.iter().filter(|d| d.from_files).cloned());
                self.definitions_changed(defs)?;
            }
            C::PutDraft { path, text } => {
                let d = crate::drafts::put(&self.drafts, &path, &text)?;
                self.drafts_changed(d)?;
            }
            C::RemoveDraft(path) => {
                if !self.drafts.iter().any(|d| d.path == path) {
                    return Err(format!("no draft {path}"));
                }
                let d = self.drafts.iter().filter(|d| d.path != path).cloned().collect();
                self.drafts_changed(d)?;
            }
            C::SetDrafts(all) => {
                // as given back (the app's settings, another tab's): each one checked, none of them kept when one
                // is refused
                let mut d = vec![];
                for x in &all {
                    d = crate::drafts::put(&d, &x.path, &x.text)?;
                }
                self.drafts_changed(d)?;
            }
            C::WriteDrafts(dir) => {
                #[cfg(feature = "native")]
                {
                    crate::drafts::write_dir(&self.drafts, std::path::Path::new(&dir))?;
                    self.push_delivery(Delivery::Notice("msg.drafts_written"));
                }
                #[cfg(not(feature = "native"))]
                {
                    let _ = dir;
                    return Err("definitions are written to a directory on a disk (the desktop app)".into());
                }
            }
            C::SetDefinitionFiles(sets) => {
                let mut defs: Vec<crate::hints::Definitions> =
                    self.definitions.iter().filter(|d| !d.from_files).cloned().collect();
                defs.extend(
                    sets.iter()
                        .map(|x| crate::hints::definitions_from_files(&x.name, &x.files)),
                );
                self.definitions_changed(defs)?;
            }
            C::SetMarkerStream(s) => {
                let before = self.job_hints();
                self.marker_stream = s.filter(|s| *s != Default::default());
                self.job_hints_changed(before)?;
            }
            C::AnalyzeSegment(path) => {
                if path.is_some() && !self.manual.is_empty() {
                    return Err("a segment is analysed by the automatic analysis (buses are asked for by hand)".into());
                }
                let before = self.job_hints();
                self.segment = path.filter(|p| !p.is_empty());
                self.job_hints_changed(before)?;
            }
            C::ExportSegments => {
                let j = self
                    .doc()?
                    .export_job(crate::analysis_export::ExportWhat::Segments, self.job_hints(), None)?;
                self.queue(j);
            }
            C::ExportAnalysis => {
                let spec = (!self.manual.is_empty()).then(|| crate::protocols::spec(&self.manual));
                // the protocol tables written in the app run on it too (as on the analysis shown)
                let j = self
                    .doc()?
                    .export_job(crate::analysis_export::ExportWhat::Analysis, self.job_hints(), spec)?;
                self.queue(j);
            }
            C::SaveAnnotations => {
                let d = self.doc()?;
                if d.kind.is_some() && !d.in_wireskein() {
                    return Err(crate::text::tr("save.as_wireskein_first", self.lang).into());
                }
                let j = d.export_job(crate::analysis_export::ExportWhat::Annotations, self.job_hints(), None)?;
                self.queue(j);
            }
            C::AddTerminal { source } => {
                let id = crate::terminal::TermId(self.fresh());
                self.terminals.push(crate::terminal::TerminalModel::new(id, source));
            }
            C::CloseTerminal(id) => {
                self.terminal_mut(id)?;
                self.terminals.retain(|t| t.id != id);
            }
            C::TerminalShow { term, source } => {
                let t = self.terminal_mut(term)?;
                t.source = source;
                t.invalidate();
            }
            C::TerminalFilter { term, query } => {
                let t = self.terminal_mut(term)?;
                t.filter = query;
                t.rows = None;
            }
            C::TerminalFollow { term, on } => {
                let t = self.terminal_mut(term)?;
                t.follow = on;
                t.followed = None;
            }
            C::TerminalHex { term, hex } => {
                let t = self.terminal_mut(term)?;
                t.hex = hex;
                t.invalidate();
            }
            C::ShowTerminalLine { term, row } => self.show_terminal_line(term, row)?,
            C::Decode { spec } => {
                let j = self.doc()?.decode_job(spec, None);
                self.queue(j);
            }
            C::CancelJob(id) => {
                let e = self.entry(id).ok_or(format!("no job {}", id.0))?;
                e.ctl.cancel();
                if let Some(i) = self.jobs.iter().position(|j| j.id == id) {
                    let j = self.jobs.remove(i).expect("queued");
                    self.finish_job(j);
                }
            }
            C::CancelAllJobs => self.cancel_all(),
            C::Measure(m) => self.apply_measure(m)?,
            C::Periods(p) => self.apply_periods(p)?,
            C::Spectrum(p) => self.apply_spectrum(p)?,
            C::Xy(p) => self.apply_xy(p)?,
            C::Persist(p) => self.apply_persist(p)?,
            C::Auto(a) => return self.apply_auto(a),
            C::Pattern(p) => self.apply_pattern(p)?,
            C::Delays(p) => self.apply_delays(p)?,
            C::ViewTime { start, end, width } => self.view_time(start, end, width)?,
            C::ViewTimeText(text) => {
                let (start, end, width) = crate::time::parse_span(&text, self.axis().wall_day.is_some())?;
                self.view_time(start, end, width)?
            }

            C::ZoomIn | C::ZoomOut => {
                let v = self.view().vp;
                // about the view's left edge: what was at the left stays there, whatever the pointer was over
                // last (the pointer's place is `ZoomAt`'s: the wheel, a pinch, the key over the waveform)
                let f = if matches!(cmd, C::ZoomIn) { 2.0 } else { 0.5 };
                self.set_view(v.zoomed(f, 0.0), false);
            }
            C::ZoomAt { x, factor } => {
                let v = self.view().vp;
                self.set_view(v.zoomed(factor, x), false);
            }
            C::ScrollLanes { view, dy, room } => {
                let max = self.lanes_scroll_max(room);
                let v = self
                    .views
                    .iter_mut()
                    .find(|v| v.id == view)
                    .ok_or(format!("no view {}", view.0))?;
                if dy.is_finite() {
                    v.scroll_y = (v.scroll_y.min(max) + dy).clamp(0.0, max);
                }
            }
            C::Pan { px } => {
                let v = self.view().vp;
                self.set_view(
                    Viewport {
                        t0: v.t0 + px as f64 * v.tpp,
                        ..v
                    },
                    false,
                );
            }
            C::PageLeft | C::PageRight => {
                let v = self.view().vp;
                let d = if matches!(cmd, C::PageLeft) { -0.9 } else { 0.9 } * v.span();
                self.set_view(Viewport { t0: v.t0 + d, ..v }, true);
            }
            C::Fit => {
                let (lo, hi) = self.doc()?.bounds();
                let w = self.view().vp.width;
                self.set_view(Viewport::fit_in(lo, hi, w), true);
            }
            C::ShowRange { t0, t1 } => {
                let w = self.view().vp.width;
                self.set_view(Viewport::showing(t0, t1, w), true);
            }
            C::CenterOn { t } => {
                let v = self.view().vp;
                self.set_view(
                    Viewport {
                        t0: t - v.span() / 2.0,
                        ..v
                    },
                    true,
                );
            }
            C::ViewBack => {
                let (lo, hi) = self.bounds();
                let v = self.view_mut();
                let prev = v.back.pop().ok_or("no view to go back to")?;
                // (a view from before the range shown changed: as far as it is inside)
                v.vp = prev.clamped_in(lo, hi);
            }
            C::SetViewport(vp) => self.set_view(vp, false),
            C::Resize { width } => {
                let (lo, hi) = self.bounds();
                let v = self.view_mut();
                v.vp = v.vp.resized_in(width, lo, hi);
            }
            C::ResizeView { view, width } => {
                let (lo, hi) = self.bounds();
                let v = self
                    .views
                    .iter_mut()
                    .find(|v| v.id == view)
                    .ok_or(format!("no view {}", view.0))?;
                v.vp = v.vp.resized_in(width, lo, hi);
            }
            C::AddView => {
                let id = ViewId(self.fresh());
                let mut v = self.view().clone();
                v.id = id;
                v.back.clear();
                v.linked = false;
                v.scroll_y = 0.0;
                self.views.push(v);
                self.focus = id;
            }
            C::CloseView(id) => {
                if self.views.len() <= 1 {
                    return Err("the last view stays".into());
                }
                self.views.retain(|v| v.id != id);
                if self.focus == id {
                    self.focus = self.views[0].id;
                }
            }
            C::FocusView(id) => {
                self.view_by(id).ok_or(format!("no view {}", id.0))?;
                self.focus = id;
            }
            C::LinkView { view, linked } => {
                let v = self
                    .views
                    .iter_mut()
                    .find(|v| v.id == view)
                    .ok_or(format!("no view {}", view.0))?;
                v.linked = linked;
            }
            C::SetTimeBase(tb) => {
                if let TimeBase::Marker(id) = tb {
                    self.doc()?.markers.get(id).ok_or("no such marker")?;
                }
                if tb == TimeBase::Wall && self.doc()?.wall_ns().is_none() {
                    return Err(crate::text::tr("msg.no_wall", self.lang).into());
                }
                self.time_base = tb;
            }

            C::Hover { t, line } => {
                self.hover = Some((t, line));
                self.hover_ref = None;
            }
            C::HoverReference { t, line } => {
                self.hover = Some((t, None));
                self.hover_ref = line.filter(|&i| self.reference.as_ref().is_some_and(|r| i < r.doc.lines.len()));
                self.hover_of = 0;
            }
            C::HoverBeside { of, t, line } => {
                self.hover = Some((t, None));
                self.hover_ref = line.filter(|&i| self.other(of).is_some_and(|r| i < r.doc.lines.len()));
                self.hover_of = of;
            }
            C::HoverEnd => {
                self.hover = None;
                self.hover_ref = None;
            }
            C::SetCursor { which, t } => self.cursors[which as usize] = Some(self.snapped(t)),
            C::CursorHere(which) => {
                let t = self.snapped(self.here().round() as Tick);
                self.cursors[which as usize] = Some(t);
            }
            C::ClearCursors => self.cursors = [None, None],

            C::SelectRange { t0, t1 } => {
                let (lo, hi) = self.doc()?.bounds();
                let (a, b) = (t0.min(t1).clamp(lo, hi), t0.max(t1).clamp(lo, hi));
                self.selection = Some((a, b));
            }
            C::DragRange { .. }
            | C::SelectFrom(_)
            | C::Narrow(_)
            | C::ShowWhole
            | C::OpenRangeTab(_)
            | C::HideMarker { .. }
            | C::HideMarkers(_)
            | C::ShowMarkers
            | C::ExportMarkerRanges { .. } => return self.apply_range(cmd),
            C::ClearRange => self.selection = None,
            C::ZoomToRange => {
                let (a, b) = self.selection.ok_or("no range selected")?;
                let w = self.view().vp.width;
                self.set_view(Viewport::showing(a as f64, b as f64, w), true);
            }
            C::SelectItem { item, from } => {
                if from.is_none() {
                    self.list_to(item, true);
                }
                self.select_item(item, from, from.is_none())?
            }
            C::ClearItem => self.item = None,
            // (what it chooses: `detail::chosen_by`)
            C::Choose(_) => {}
            C::NextError => self.jump_error(true)?,
            C::PrevError => self.jump_error(false)?,

            C::AddMarker { t, name } => {
                let t = self.snapped(t.unwrap_or_else(|| self.here().round() as Tick));
                self.doc_mut()?.markers.add(name.as_deref(), t, None);
            }
            C::AddSpanMarker { t0, t1, name } => {
                let (a, b) = (self.snapped(t0.min(t1)), self.snapped(t0.max(t1)));
                self.doc_mut()?.markers.add(name.as_deref(), a, Some(b));
            }
            C::MarkItem(it) => {
                let a = self.analysis().ok_or("no analysis")?;
                let l = a.layer(it.claim, it.layer).ok_or("no such layer")?;
                if it.row >= l.len() {
                    return Err(format!("row {} of {}", it.row, l.len()));
                }
                let i = *l.track.item(it.row);
                let name = l.track.text(it.row).to_string();
                let line = (l.name == crate::findings::LAYER)
                    .then(|| {
                        a.findings
                            .iter()
                            .filter(|f| f.claim == Some(it.claim))
                            .nth(i.id as usize)
                    })
                    .flatten()
                    .and_then(|f| f.channel(&self.layout));
                let d = self.doc_mut()?;
                let id = d.markers.add(Some(&name), i.s, (i.e > i.s + 1).then_some(i.e));
                d.markers.edit(id, |m| m.line = line);
            }
            C::RemoveMarker(id) => {
                if !self.doc_mut()?.markers.remove(id) {
                    return Err("no such marker".into());
                }
                if self.time_base == TimeBase::Marker(id) {
                    self.time_base = TimeBase::Start;
                }
            }
            C::AddCallout { t, line, text, range } => {
                if range.is_some_and(|(a, b)| b <= a) {
                    return Err("an empty range".into());
                }
                let t = range.map(|r| r.0).or(t);
                let line = match (t, line) {
                    (_, Some(l)) => Some(l),
                    // the line under the pointer
                    (None, None) => self
                        .hover
                        .and_then(|h| h.1)
                        .and_then(|i| Some(self.doc.as_ref()?.lines.get(i)?.name.clone())),
                    (Some(_), None) => None,
                };
                self.check_callout_line(line.as_deref())?;
                let t = self.snapped(t.unwrap_or_else(|| self.here().round() as Tick));
                let text = if text.trim().is_empty() {
                    crate::text::tr("ui.callout_new", self.lang).to_string()
                } else {
                    text
                };
                let d = self.doc_mut()?;
                let n = d.n_ticks;
                let id = d.callouts.add(t.clamp(0, n), line, &text);
                if let Some((a, b)) = range {
                    d.callouts
                        .edit(id, |c| (c.t, c.end) = (a.clamp(0, n), Some(b.clamp(0, n))));
                }
                d.markers.dirty = true;
            }
            C::SetCalloutText { id, text } => self.edit_callout(id, |c| c.text = text)?,
            C::SetCalloutColor { id, color } => self.edit_callout(id, |c| c.color = color)?,
            C::SetCalloutRange { id, range } => {
                let n = self.doc()?.n_ticks;
                match range {
                    Some((a, b)) if b > a => {
                        self.edit_callout(id, |c| (c.t, c.end) = (a.clamp(0, n), Some(b.clamp(0, n))))?
                    }
                    Some(_) => return Err("an empty range".into()),
                    None => self.edit_callout(id, |c| (c.t, c.end) = (c.tip_t().round() as Tick, None))?,
                }
            }
            C::MoveCallout { id, dx, dy } => {
                if !(dx.is_finite() && dy.is_finite()) {
                    return Err("not a place".into());
                }
                self.edit_callout(id, |c| {
                    (c.dx, c.dy) = (dx.clamp(-4000.0, 4000.0), dy.clamp(-4000.0, 4000.0))
                })?
            }
            C::PointCallout { id, t, line } => {
                self.check_callout_line(line.as_deref())?;
                let n = self.doc()?.n_ticks;
                self.edit_callout(id, |c| match c.end {
                    // a range: its middle put at t, its length kept
                    Some(e) => {
                        let len = e - c.t;
                        let a = (t - len / 2).clamp(0, (n - len).max(0));
                        (c.t, c.end, c.line) = (a, Some(a + len), line);
                    }
                    None => (c.t, c.line) = (t.clamp(0, n), line),
                })?
            }
            C::ResizeCallout { id, size } => {
                if size.is_some_and(|(w, h)| !(w.is_finite() && h.is_finite())) {
                    return Err("not a size".into());
                }
                let size = size.map(|(w, h)| {
                    (
                        w.clamp(crate::callouts::MIN_W, 4000.0),
                        h.clamp(crate::callouts::MIN_H, 4000.0),
                    )
                });
                self.edit_callout(id, |c| c.size = size)?
            }
            C::AddCalloutArrows(id) => {
                let picked: Vec<String> = self.picked.to_vec();
                if picked.is_empty() {
                    return Err(crate::text::tr("msg.callout_pick", self.lang).into());
                }
                let c = self.doc()?.callouts.get(id).ok_or("no such callout")?.clone();
                let mut more = c.more.clone();
                for l in picked {
                    let taken = c.line.as_deref() == Some(&l) || more.iter().any(|m| m.line.as_deref() == Some(&l));
                    if !taken && more.len() < crate::callouts::MORE_MAX {
                        more.push(crate::callouts::Tip {
                            t: c.t,
                            end: c.end,
                            line: Some(l),
                            color: None,
                        });
                    }
                }
                if more.len() == c.more.len() {
                    return Err(crate::text::tr("msg.callout_pick", self.lang).into());
                }
                self.edit_callout(id, |c| c.more = more)?
            }
            C::PointCalloutArrow { id, k, t, line } => {
                self.check_callout_line(line.as_deref())?;
                let n = self.doc()?.n_ticks;
                let c = self.doc()?.callouts.get(id).ok_or("no such callout")?;
                if k >= c.more.len() {
                    return Err("no such arrow".into());
                }
                self.edit_callout(id, |c| {
                    let m = &mut c.more[k];
                    match m.end {
                        Some(e) => {
                            let len = e - m.t;
                            let a = (t - len / 2).clamp(0, (n - len).max(0));
                            (m.t, m.end, m.line) = (a, Some(a + len), line);
                        }
                        None => (m.t, m.line) = (t.clamp(0, n), line),
                    }
                })?
            }
            C::RemoveCalloutArrow { id, k } => {
                let c = self.doc()?.callouts.get(id).ok_or("no such callout")?;
                if k >= c.more.len() {
                    return Err("no such arrow".into());
                }
                self.edit_callout(id, |c| {
                    c.more.remove(k);
                })?
            }
            C::SetCalloutArrowColor { id, k, color } => {
                let c = self.doc()?.callouts.get(id).ok_or("no such callout")?;
                if k >= c.more.len() {
                    return Err("no such arrow".into());
                }
                self.edit_callout(id, |c| c.more[k].color = color)?
            }
            C::RemoveCallout(id) => {
                let d = self.doc_mut()?;
                if !d.callouts.remove(id) {
                    return Err("no such callout".into());
                }
                d.markers.dirty = true;
            }
            C::RenameMarker { id, name } => self.edit_marker(id, |m| m.name = name)?,
            C::SetMarkerNote { id, note } => self.edit_marker(id, |m| m.note = note)?,
            C::SetMarkerColor { id, color } => self.edit_marker(id, |m| m.color = color)?,
            C::SetMarkerLine { id, line } => {
                if let Some(l) = &line
                    && !self.marker_lines().iter().any(|x| x.0 == *l)
                {
                    return Err(format!("no channel {l}"));
                }
                self.edit_marker(id, |m| m.line = line)?
            }
            C::MoveMarker { id, t } => {
                let t = self.snapped(t);
                self.edit_marker(id, |m| {
                    let d = t - m.t;
                    m.t = t;
                    m.end = m.end.map(|e| e + d);
                })?
            }
            C::SnapMarker { id, line } => {
                let d = self.doc()?;
                let m = d.markers.get(id).ok_or("no such marker")?;
                let near = |t: Tick| measure::nearest_edge(d, line, t, d.n_ticks).ok_or("no edge to snap to");
                let t = near(m.t)?;
                // (a span: its end to its own edge; both on one edge, as long as it was)
                let end = (m.end).map(|e| near(e).ok().filter(|x| *x > t).unwrap_or(t + e - m.t));
                self.edit_marker(id, |m| (m.t, m.end) = (t, end))?
            }
            C::SetSnap(on) => self.snap = on,
            C::SetAutoReload(on) => self.auto_reload = on,
            C::JumpMarker(id) => {
                let d = self.doc()?;
                let t = d.markers.get(id).ok_or("no such marker")?.t;
                let (lo, hi) = d.bounds();
                if t < lo || t > hi {
                    return Err(crate::text::tr("msg.outside_shown", self.lang).into());
                }
                self.go_to(t);
            }
            C::NextMarker | C::PrevMarker => {
                let here = self.view().vp.t_of(self.view().vp.width / 2.0).round() as Tick;
                let fwd = matches!(cmd, C::NextMarker);
                self.doc()?;
                let t = self.next_marker(here, fwd).ok_or("no more markers")?;
                self.go_to(t);
            }
            C::SaveMarkers if self.asks_path() => return Ok(Outcome::Ui(UiAction::SaveRecording)),
            C::SaveMarkers => {
                return match self.save_markers(false)? {
                    Some(o) => {
                        self.save_beside()?;
                        Ok(o)
                    }
                    None => {
                        self.ask_changed(Then::Stay);
                        Ok(Outcome::None)
                    }
                };
            }
            C::SaveRefused { origin } => {
                // the frontend could not write the file back: it changed where it is since it was fetched
                let lang = self.lang;
                if self.confirm.is_some() {
                    return Err(crate::text::tr("unsaved.answer_first", lang).into());
                }
                let from = |d: &Document| d.origin.as_deref() == Some(origin.as_str());
                // (of one captured with it, which is given as a download then)
                let mut beside = self.doc.iter().flat_map(|d| &d.beside);
                if let Some(r) = beside.find(|r| from(&r.doc)) {
                    let why = crate::text::tr("beside.changed", lang);
                    return Err(why.replace("{name}", &r.doc.title));
                }
                let d = self
                    .doc
                    .as_mut()
                    .filter(|d| from(d))
                    .ok_or_else(|| crate::text::tr("unsaved.changed_gone", lang).to_string())?;
                d.unkeep();
                self.discard_ok = None;
                self.ask_changed(Then::Stay);
            }
            C::SavedTo { origin, name } => {
                let d = self.doc_mut()?;
                match origin {
                    Some(o) => d.placed(o, name),
                    None => d.unkeep(),
                }
            }
            C::AddNote { text } => {
                // (a wasm core has no clock: the web gives the time, `AddNoteAt`)
                #[cfg(feature = "native")]
                {
                    let d = self.keeps_notes()?;
                    if matches!(d.source, crate::document::Source::Path(_)) && d.in_wireskein() {
                        d.add_note(&text)?;
                    } else {
                        d.add_note_held(&text, &wireskein_io::attach::now_local())?;
                    }
                }
                #[cfg(not(feature = "native"))]
                {
                    let _ = text;
                    return Err("AddNoteAt: the time is the frontend's here".into());
                }
            }
            C::AddNoteAt { text, time } => {
                if text.trim().is_empty() {
                    return Err("an empty note".into());
                }
                let d = self.keeps_notes()?;
                match &d.source {
                    #[cfg(feature = "native")]
                    crate::document::Source::Path(path) if d.in_wireskein() => {
                        let path = path.clone();
                        let by = [("by".to_string(), wireskein_io::j::J::from("viewer"))];
                        wireskein_io::attach::note_at(&path, &wireskein_io::j::J::from(text.as_str()), &by, &time)
                            .map_err(|e| e.to_string())?;
                        d.notes = wireskein_io::attach::notes(&path)?
                            .iter()
                            .map(crate::markers::Note::from_j)
                            .collect();
                    }
                    _ => d.add_note_held(&text, &time)?,
                }
            }

            C::Search(q) => self.search = Search::run(&q, self.analysis()),
            C::SearchNext | C::SearchPrev => {
                let h = self.search.step(matches!(cmd, C::SearchNext)).ok_or("no hits")?;
                self.list_to(h, false);
                self.select_item(h, None, false)?;
            }
            C::NextEdge { line, kind } | C::PrevEdge { line, kind } => {
                let fwd = matches!(cmd, C::NextEdge { .. });
                let line = line.unwrap_or_else(|| self.hover_line());
                let from = self.cursors[0].unwrap_or_else(|| {
                    let v = self.view().vp;
                    v.t_of(v.width / 2.0).round() as Tick
                });
                let t = measure::next_edge(self.doc()?, line, from, fwd, kind).ok_or("no more edges")?;
                self.cursors[0] = Some(t);
                self.reveal(t, t);
            }
            C::NextGlitch { line, max_ticks } | C::PrevGlitch { line, max_ticks } => {
                let fwd = matches!(cmd, C::NextGlitch { .. });
                let line = line.unwrap_or_else(|| self.hover_line());
                let from = self.selection.map(|s| if fwd { s.0 } else { s.1 }).unwrap_or_else(|| {
                    let v = self.view().vp;
                    v.t_of(v.width / 2.0).round() as Tick
                });
                let (a, b) = measure::next_glitch(self.doc()?, line, from, fwd, max_ticks).ok_or("no more glitches")?;
                self.selection = Some((a, b));
                self.reveal(a, b);
            }

            C::RenameChannel { key, name } => {
                self.layout.style_mut(&key).ok_or(format!("no channel {key}"))?.label = name.filter(|n| !n.is_empty())
            }
            C::NameByRoles(i) => self.name_by_roles(i)?,
            C::SetChannelColor { key, color } => {
                self.layout.style_mut(&key).ok_or(format!("no channel {key}"))?.color = color
            }
            C::SetChannelHeight { key, height } => {
                self.layout.style_mut(&key).ok_or(format!("no channel {key}"))?.height = height.clamp(8.0, 600.0)
            }
            C::SetLaneScale { scale } => {
                use crate::layout::{LANE_MAX, LANE_MIN};
                self.layout.lane_scale = scale.filter(|k| k.is_finite()).map(|k| k.clamp(LANE_MIN, LANE_MAX))
            }
            C::HideChannel { key, hidden } => {
                self.layout.style_mut(&key).ok_or(format!("no channel {key}"))?.hidden = hidden
            }
            C::OmitHidden(on) => self.layout.omit_hidden = on,
            C::ReadMarks(on) => self.layout.read_marks_off = !on,
            C::Findings(on) => self.layout.findings_off = !on,
            C::SetGlitchFilter { key, width } => {
                let w = width.trim();
                let s = if w.is_empty() || w == "0" {
                    None
                } else {
                    let s = crate::time::parse_secs(w, false)
                        .filter(|s| *s > 0.0 && s.is_finite())
                        .ok_or_else(|| format!("{}: {w}", crate::text::tr("msg.glitch_width", self.lang)))?;
                    Some(s)
                };
                self.layout.style_mut(&key).ok_or(format!("no channel {key}"))?.glitch_s = s;
                self.glitch_lines.clear();
                self.tiles.clear();
            }
            C::SetAnalogRange { key, range } => {
                let r = crate::layout::parse_range(&range)
                    .ok_or_else(|| format!("{}: {}", crate::text::tr("msg.analog_range", self.lang), range.trim()))?;
                self.layout.style_mut(&key).ok_or(format!("no channel {key}"))?.range = r;
            }
            C::SetAnalogProbe { key, probe } => {
                let v = crate::layout::parse_probe(&probe)
                    .ok_or_else(|| format!("{}: {}", crate::text::tr("msg.analog_probe", self.lang), probe.trim()))?;
                self.set_analog_map(&key, |c| c.probe = v)?;
            }
            C::SetAnalogOffset { key, offset } => {
                let v = crate::layout::parse_offset(&offset)
                    .ok_or_else(|| format!("{}: {}", crate::text::tr("msg.analog_offset", self.lang), offset.trim()))?;
                self.set_analog_map(&key, |c| c.offset = v)?;
            }
            C::SetAnalogUnit { key, unit } => {
                let v = crate::layout::parse_unit(&unit)
                    .ok_or_else(|| format!("{}: {}", crate::text::tr("msg.analog_unit", self.lang), unit.trim()))?;
                // its own unit typed: none set
                let own = self
                    .doc()?
                    .analog
                    .iter()
                    .find(|a| a.name == key)
                    .map(|a| a.own_unit.clone());
                let v = v.filter(|u| Some(u) != own.as_ref());
                self.set_analog_map(&key, |c| c.unit = v)?;
            }
            C::SetDerived { name, from, threshold } => {
                // ("auto": the one its samples ask for)
                let auto = threshold.trim().eq_ignore_ascii_case("auto") || threshold.trim() == "自動";
                let th = if auto {
                    let a = self.doc()?.analog.iter().find(|a| a.name == from);
                    let a = a.ok_or_else(|| format!("{from} is not an analog line"))?;
                    let d = crate::derived::auto(a)
                        .ok_or_else(|| format!("{from}: {}", crate::text::tr("msg.no_auto_threshold", self.lang)))?;
                    Some((d.low, d.high))
                } else {
                    crate::derived::parse_threshold(&threshold).ok_or_else(|| {
                        format!("{}: {}", crate::text::tr("msg.threshold", self.lang), threshold.trim())
                    })?
                };
                let name = name
                    .map(|n| n.trim().to_string())
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| crate::derived::Derived::default_name(&from));
                let d = self.doc()?;
                if !d.analog.iter().any(|a| a.name == from) {
                    return Err(format!("{from} is not an analog line"));
                }
                if d.lines[..d.n_own_lines()].iter().any(|l| l.name == name) || d.analog.iter().any(|a| a.name == name)
                {
                    return Err(format!("{name} is a line of the recording"));
                }
                match th {
                    None => {
                        let n = self.layout.derived.len();
                        self.layout.derived.retain(|x| x.name != name);
                        if n == self.layout.derived.len() {
                            return Err(format!("no derived line {name}"));
                        }
                        // (none is made for it unasked from now on)
                        let left = self.layout.derived.iter().any(|x| x.from == from);
                        if !left && !self.layout.digital_off.contains(&from) {
                            self.layout.digital_off.push(from);
                        }
                    }
                    Some((low, high)) => {
                        self.layout.digital_off.retain(|x| *x != from);
                        let x = crate::derived::Derived {
                            auto,
                            name: name.clone(),
                            from,
                            low,
                            high,
                        };
                        match self.layout.derived.iter_mut().find(|x| x.name == name) {
                            Some(old) => *old = x,
                            None => self.layout.derived.push(x),
                        }
                    }
                }
                self.rederive();
            }
            C::SetMath { name, expr } => {
                let d = self.doc()?;
                let made = |n: &str| self.layout.math.iter().any(|m| m.name == n);
                let line = |n: &str| d.lines.iter().any(|l| l.name == n) || d.analog.iter().any(|a| a.name == n);
                let name = name
                    .map(|n| n.trim().to_string())
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| crate::math::fresh_name(&|n| made(n) || line(n)));
                if line(&name) && !made(&name) {
                    return Err(format!("{name} is a line of the recording"));
                }
                let expr = expr.trim();
                if expr.is_empty() {
                    if !made(&name) {
                        return Err(format!("no math line {name}"));
                    }
                    self.layout.math.retain(|m| m.name != name);
                } else {
                    let e = crate::math::parse(expr)
                        .map_err(|e| format!("{}: {e}", crate::text::tr("msg.math", self.lang)))?;
                    // the lines it names: the recording's analog lines, and the math lines before it
                    let at = self.layout.math.iter().position(|m| m.name == name);
                    let before = &self.layout.math[..at.unwrap_or(self.layout.math.len())];
                    let own = &d.analog[..d.n_own_analog()];
                    for n in &e.lines {
                        if !own.iter().any(|a| a.name == *n) && !before.iter().any(|m| m.name == *n) {
                            return Err(format!("{n} is not an analog line made before {name}"));
                        }
                    }
                    let m = crate::math::Math {
                        name,
                        expr: expr.to_string(),
                    };
                    match at {
                        Some(i) => self.layout.math[i] = m,
                        None => self.layout.math.push(m),
                    }
                }
                self.rederive();
            }
            C::ScaleAnalog { key, zoom, at, pan } => {
                let [lo, hi] = self.analog_scale(&key)?;
                let r = crate::analog::scaled(lo, hi, zoom, at, pan);
                self.layout.style_mut(&key).ok_or(format!("no channel {key}"))?.range = Some(r);
            }
            C::FitAnalog { key } => {
                let d = self.doc()?;
                let a = d
                    .analog
                    .iter()
                    .find(|a| a.name == key)
                    .ok_or(format!("no analog line {key}"))?;
                let vp = self.view().vp;
                let (lo, hi) = a.extent_in(vp.t0, vp.t1()).ok_or("no sample of it in view")?;
                let (lo, hi) = (lo as f64, hi as f64);
                let spare = if hi > lo {
                    (hi - lo) / 20.0
                } else {
                    lo.abs().max(1e-3) / 10.0
                };
                self.layout.style_mut(&key).ok_or(format!("no channel {key}"))?.range =
                    Some(crate::analog::tidy([lo - spare, hi + spare]));
            }
            C::Autoset => {
                let d = self.doc()?;
                // the lines shown, in the layout's order; the analog ones
                let shown: Vec<String> = self
                    .layout
                    .order
                    .iter()
                    .filter_map(|r| match r {
                        crate::layout::RowKey::Channel(k) => Some(k.clone()),
                        _ => None,
                    })
                    .filter(|k| !self.layout.style(k).is_some_and(|c| c.hidden))
                    .collect();
                let analog: Vec<String> = shown
                    .iter()
                    .filter(|k| d.analog.iter().any(|a| &a.name == *k))
                    .cloned()
                    .collect();
                let v = self.view().vp;
                let mid = v.t0 + v.span() / 2.0;
                // the first analog line's period; with none shown, the first digital line's (its rising edges)
                let period = match analog.first() {
                    Some(first) => {
                        let a = d.analog.iter().find(|a| &a.name == first).ok_or("no analog line")?;
                        a.period_near(mid)
                    }
                    None => {
                        let (i, name) = shown
                            .iter()
                            .find_map(|k| d.line_index(k).map(|i| (i, k)))
                            .ok_or_else(|| crate::text::tr("msg.autoset_none", self.lang).to_string())?;
                        let p = crate::measure::period_near(d, i, mid.round() as Tick)
                            .map(|(x, p)| (x as f64, p))
                            .ok_or_else(|| {
                                format!("{}: {name}", crate::text::tr("msg.autoset_no_period", self.lang))
                            })?;
                        Some(p)
                    }
                };
                if let Some((x, p)) = period {
                    let n = d.n_ticks as f64;
                    let half = (2.5 * p).min(n / 2.0).max(1.0);
                    self.set_view(Viewport::showing(x - half, x + half, v.width), true);
                }
                for k in analog {
                    // (one with no sample in this view left as it is)
                    let _ = self.apply(C::FitAnalog { key: k });
                }
            }
            C::MoveRow { row, to } => {
                if !self.layout.move_row(&row, to) {
                    return Err("no such row".into());
                }
            }
            C::MoveChannels { keys, up } => {
                self.check_channels(&keys)?;
                self.layout.move_rows(&keys, up);
            }
            C::MoveRowsBefore { rows, before } => {
                if rows.is_empty()
                    || rows
                        .iter()
                        .chain(before.as_ref())
                        .any(|r| !self.layout.order.contains(r))
                {
                    return Err("no such row".into());
                }
                self.layout.move_rows_before(&rows, before.as_ref());
            }
            C::SortChannels { col, desc } => {
                if col.is_some_and(|c| !c.sortable()) {
                    return Err("this column has no order".into());
                }
                self.chan_view.sort = col.map(|c| (c, desc));
            }
            C::FilterChannels(words) => self.chan_view.filter = words,
            C::PickChannels { mut keys } => {
                let mut seen = std::collections::HashSet::new();
                keys.retain(|k| seen.insert(k.clone()));
                if self.doc.is_some() {
                    self.check_channels(&keys)?;
                } else {
                    // before a recording: the device's lines (the channels' table lists them)
                    let set = &self.capture.settings;
                    if let Some(k) = keys
                        .iter()
                        .find(|k| !set.lines.iter().chain(&set.analog).any(|l| l.id == **k))
                    {
                        return Err(format!("no such channels: {k}"));
                    }
                }
                self.picked = keys;
            }
            C::EditChannels { keys, edit } => self.edit_channels(keys, edit)?,
            C::Screen(crate::ribbon::ScreenCmd::ListsOpen(o)) if self.doc.is_none() => self.screen.start_open = o,
            C::Screen(c) => self.screen.apply(c),
            C::AddGroup { name, members } => {
                self.check_channels(&members)?;
                self.layout.add_group(&name, members);
            }
            C::RemoveGroup(id) => {
                if !self.layout.remove_group(id) {
                    return Err("no such group".into());
                }
            }
            C::CollapseGroup { id, collapsed } => {
                self.layout.group_mut(id).ok_or("no such group")?.collapsed = collapsed
            }
            C::AddBus { name, lines, radix } => {
                self.check_channels(&lines)?;
                if lines.is_empty() || lines.len() > 64 {
                    return Err("a bus has 1 to 64 lines".into());
                }
                self.layout.add_bus(&name, lines, radix);
            }
            C::RemoveBus(id) => {
                if !self.layout.remove_bus(id) {
                    return Err("no such bus".into());
                }
            }
            C::SetBusRadix { id, radix } => self.layout.bus_mut(id).ok_or("no such bus")?.radix = radix,
            C::GroupClaim(ci) => {
                let c = self.analysis().and_then(|a| a.claims.get(ci)).ok_or("no such claim")?;
                let name = c.title();
                let members: Vec<String> = c.roles.iter().map(|(_, n)| n.clone()).collect();
                self.check_channels(&members)?;
                self.layout.add_group(&name, members);
            }
            C::HideClaim { claim, hidden } => {
                let a = self
                    .doc
                    .as_ref()
                    .and_then(|d| d.analysis.as_ref())
                    .ok_or("no such bus")?;
                self.layout.hide_bus(&a.claims, claim, hidden).ok_or("no such bus")?;
            }
            C::HideRow { claim, row, hidden } => {
                let c = self.analysis().and_then(|a| a.claims.get(claim)).ok_or("no such bus")?;
                let (shown, _) = crate::rows::shown_of(c, &self.layout);
                // (the bus itself is hidden by `HideClaim`: a bus with no row would have nowhere to say so)
                if hidden && shown.len() == 1 && shown[0].key == row {
                    return Err(crate::text::tr("rows.last", self.lang).into());
                }
                if !crate::rows::rows_of(c).iter().any(|r| r.key == row) {
                    return Err("no such row".into());
                }
                let (protocol, lines) = (c.protocol.clone(), crate::rows::lines_of(c));
                self.layout.hide_row(&protocol, lines, &row, hidden);
                self.kept_rows = self.layout.hidden_rows.clone();
            }
            C::ShowRows { claim } => {
                match claim {
                    Some(i) => {
                        let c = self.analysis().and_then(|a| a.claims.get(i)).ok_or("no such bus")?;
                        let lines = crate::rows::lines_of(c);
                        let protocol = c.protocol.clone();
                        self.layout
                            .hidden_rows
                            .retain(|h| !(h.protocol == protocol && h.lines == lines));
                    }
                    None => self.layout.hidden_rows.clear(),
                }
                self.kept_rows = self.layout.hidden_rows.clone();
            }
            C::SetAnnLayers(n) => self.layout.ann_layers = n.min(8),
            C::SetRadix(r) => {
                self.layout.radix = r;
                for l in &mut self.lists {
                    l.radix = None;
                }
            }

            C::AddList => {
                let id = ListId(self.fresh());
                self.lists.push(ListModel::new(id));
            }
            C::CloseList(id) => {
                let n = self.lists.len();
                self.lists.retain(|l| l.id != id);
                if n == self.lists.len() {
                    return Err(format!("no list {}", id.0));
                }
                self.terminals.retain(|t| t.of_list != Some(id));
            }
            C::ListShow { list, claim, layer } => {
                let ok = self.analysis().and_then(|a| a.layer(claim, layer)).is_some();
                if !ok {
                    return Err("no such layer".into());
                }
                self.show_in_list(list, claim, layer)?;
            }
            C::ListText { list, on } => {
                self.list_mut(list)?.text = on;
                self.sync_list_terminals();
            }
            C::ListColumn { list, column, shown } => {
                let l = self.list_mut(list)?;
                l.hidden.retain(|c| *c != column);
                if !shown {
                    l.hidden.push(column);
                }
            }
            C::ListFilter { list, query } => {
                let l = self.list_mut(list)?;
                l.filter = query;
                l.invalidate();
            }
            C::ListSort { list, column, desc } => {
                let l = self.list_mut(list)?;
                l.sort = column.map(|c| (c, desc));
                l.invalidate();
            }
            C::ListFollow { list, on } => self.list_mut(list)?.follow = on,
            C::ListRadix { list, radix } => self.list_mut(list)?.radix = radix,

            C::ExportTable { list, format } => return self.export_table(list, format),
            C::CopyTable { list } => return self.copy_table(list),
            C::ExportTool { table, format } => return self.export_tool(table, format),
            C::ExportCsv => return self.export_csv(),
            C::ExportPicture { theme } => return self.export_picture(theme),
            C::SetCsvEvery { every } => {
                let w = every.trim();
                self.csv_every = if w.is_empty() || w == "0" {
                    None
                } else {
                    Some(
                        crate::time::parse_secs(w, false)
                            .filter(|s| *s > 0.0 && s.is_finite())
                            .ok_or_else(|| format!("{}: {w}", crate::text::tr("msg.csv_every", self.lang)))?,
                    )
                };
            }
            C::SetBands { kind, on } => self.bands.set(kind, on),
            C::ExportRange { path } => {
                #[cfg(feature = "native")]
                {
                    let (a, b) = self.selection.ok_or("no range selected")?;
                    crate::export::write_range(self.doc()?, a, b, std::path::Path::new(&path))?;
                }
                #[cfg(not(feature = "native"))]
                {
                    let _ = path;
                    return Err(crate::text::tr("msg.native_only", self.lang).into());
                }
            }

            C::SetLang(l) => self.set_lang(l),
            C::SetLocale(wanted) => self.set_lang(Lang::of_locales(&wanted)),
            C::ShowSummaryTarget(t) => self.show_summary_target(t)?,
            C::CaptureAtRate { rate_hz } => {
                if rate_hz == 0 {
                    return Err("a rate of 0 Hz".into());
                }
                self.capture.apply(CaptureCmd::SetRate(rate_hz), self.lang)?;
                self.capture.shown = true;
                return Ok(Outcome::Ui(UiAction::Capture));
            }
            C::NewCapture { source, preset } => {
                let lang = self.lang;
                self.capture.apply(CaptureCmd::Shown, lang)?;
                if let Some(p) = preset {
                    self.capture.apply(CaptureCmd::LoadPreset(p), lang)?;
                }
                if let Some(src) = source.filter(|s| !s.trim().is_empty()) {
                    self.capture.apply(CaptureCmd::OpenDevice(src), lang)?;
                }
                return Ok(Outcome::Ui(UiAction::Capture));
            }
            C::UseForCapture => {
                self.use_for_capture()?;
                return Ok(Outcome::Ui(UiAction::Capture));
            }
            C::SetLayout(l) => {
                self.layout = l;
                if let Some(a) = self.doc.as_ref().and_then(|d| d.analysis.as_ref()) {
                    self.layout.find_hidden(&a.claims);
                }
                // its math and derived lines made (before it is fitted: their channels kept)
                self.rederive();
            }
            C::SetKeymap(mut k) => {
                k.bindings.retain(|(_, id)| command::info(&id.0).is_some());
                self.keymap = k;
            }
            C::BindKey { chord, id } => {
                command::info(&id.0).ok_or(format!("no command {}", id.0))?;
                self.keymap.bind(chord, id);
            }
            C::UnbindKey(k) => {
                if !self.keymap.unbind(&k) {
                    return Err(format!("{k} is not bound"));
                }
            }
            C::Ui(a) => {
                if a == UiAction::Capture {
                    self.capture.shown = true;
                }
                return Ok(Outcome::Ui(a));
            }
        }
        Ok(Outcome::None)
    }

    /// Whether the layout in use came from the recording's file (`view/layout.json`): a frontend then leaves it,
    /// rather than putting the one it kept in the user's settings over it.
    pub fn layout_from_file(&self) -> bool {
        let Some(d) = &self.doc else { return false };
        d.view_layout
            .as_ref()
            .and_then(|v| serde_json::from_value::<Layout>(v.clone()).ok())
            .is_some()
    }

    fn edit_callout(&mut self, id: CalloutId, f: impl FnOnce(&mut crate::callouts::Callout)) -> Result<(), String> {
        let d = self.doc_mut()?;
        if !d.callouts.edit(id, f) {
            return Err("no such callout".into());
        }
        d.markers.dirty = true;
        Ok(())
    }

    /// A callout's line: a line of the layout, or none (the time axis).
    fn check_callout_line(&self, line: Option<&str>) -> Result<(), String> {
        match line {
            Some(l) if self.layout.style(l).is_none() => Err(format!("no channel {l}")),
            _ => Ok(()),
        }
    }

    fn edit_marker(&mut self, id: MarkerId, f: impl FnOnce(&mut crate::markers::Marker)) -> Result<(), String> {
        if self.doc_mut()?.markers.edit(id, f) {
            Ok(())
        } else {
            Err("no such marker".into())
        }
    }

    /// An analog line's vertical scale as drawn: the one set, else its data's least and most.
    /// An analog line's probe or offset changed: its vertical scale moved with it (the same part of the waveform
    /// in view), its values as shown and the measurements made again.
    fn set_analog_map(&mut self, key: &str, set: impl FnOnce(&mut crate::layout::ChannelStyle)) -> Result<(), String> {
        let c = self.layout.style_mut(key).ok_or(format!("no channel {key}"))?;
        if !c.analog {
            return Err(format!("{key} is not an analog line"));
        }
        let (g0, o0) = (c.probe.unwrap_or(1.0), c.offset.unwrap_or(0.0));
        set(c);
        let (g1, o1) = (c.probe.unwrap_or(1.0), c.offset.unwrap_or(0.0));
        if let Some(r) = c.range.as_mut() {
            // value v shown before is (v - o0) / g0 as a sample: shown now as that × g1 + o1
            let f = |v: f64| (v - o0) / g0 * g1 + o1;
            *r = crate::analog::tidy([f(r[0]), f(r[1])]);
        }
        if let Some(d) = self.doc.as_mut() {
            analog_maps(&self.layout, d);
        }
        self.derive_reference();
        self.tiles.clear();
        self.measures.key = None;
        // (a threshold found, not set: found again on the values as they are shown now)
        if let Some(a) = self.doc.as_ref().and_then(|d| d.analog.iter().find(|a| a.name == key)) {
            for x in self.layout.derived.iter_mut().filter(|x| x.auto && x.from == key) {
                if let Some(d) = crate::derived::auto(a) {
                    (x.low, x.high) = (d.low, d.high);
                }
            }
        }
        // a line made from it by a threshold or an expression in its unit as shown: made again
        if self.layout.derived.iter().any(|x| x.from == key) || self.layout.math.iter().any(|m| names_line(m, key)) {
            self.rederive();
        }
        Ok(())
    }

    /// The math and derived lines made again as the layout has them (`derive`): their channels added or let go,
    /// their summaries built, what was read of the lines before let go, the reading done again.
    pub(crate) fn rederive(&mut self) {
        let Some(d) = self.doc.as_mut() else { return };
        let (math, digital) = derive(&self.layout, d);
        self.layout = fit_layout(std::mem::take(&mut self.layout), d);
        // the math lines' probe, offset and unit (theirs from their lines')
        analog_maps(&self.layout, d);
        let jobs = d.summary_jobs_from(d.n_own_lines());
        let names: Vec<String> = d.lines.iter().map(|l| l.name.clone()).collect();
        // the reference's made again from the main one's expressions and thresholds
        if math || digital {
            self.derive_reference();
        }
        if math {
            self.tiles.clear();
            self.measures.key = None;
        }
        if !digital {
            return;
        }
        for j in jobs {
            self.queue(j);
        }
        self.tiles.clear();
        self.glitch_lines.clear();
        // (the measurements, periods and delays: worked out again, `Document::lines_id`)
        if let Some(id) = self.pattern.job.take() {
            self.cancel_quietly(id);
        }
        self.pattern.found = None;
        self.pattern.cur = None;
        for l in &mut self.lists {
            l.invalidate();
        }
        // a bus asked for or a hint on a line gone: let go
        self.manual.retain(|b| crate::protocols::check(b, &names).is_none());
        self.hints.retain(|h| h.check(&names).is_none());
        let _ = self.decode_manual();
    }

    /// A recording's bytes, or why they are none, said to the user.
    fn recording(&self, name: &str, bytes: Vec<u8>, part: usize) -> Result<Document, String> {
        let bytes = Arc::new(bytes);
        Document::from_bytes(name, bytes.clone(), part)
            .map_err(|e| crate::document::unread(name, wireskein_io::not_read(&bytes), &e, self.lang))
    }
    /// The recording open to be written on a thread of the frontend's before it is saved to `path`
    /// (`CaptureCmd::Save`, the question's `Answer::Save`): given back with `written`, and the save asked for then.
    /// None: saved at once (a short one, one saved into the file it is in).
    #[cfg(feature = "native")]
    pub fn save_ahead(&self, path: &str) -> Option<crate::ahead::Writing> {
        crate::ahead::Writing::of(self.doc.as_ref()?, std::path::Path::new(path))
    }

    /// The recording written, for the save asked for next (let go where that is of another place or recording).
    #[cfg(feature = "native")]
    pub fn written(&mut self, w: Option<crate::ahead::Writing>) {
        self.written = w;
    }

    /// Recordings read on a thread of the frontend's (`ahead::Reader`), for the commands that open those files next;
    /// the ones given before and not opened are let go.
    #[cfg(feature = "native")]
    pub fn read_ahead(&mut self, read: Vec<crate::ahead::Ahead>) {
        self.ahead = read;
    }

    /// The one of them that is this file's, unless it changed since it was read.
    #[cfg(feature = "native")]
    fn taken_ahead(&mut self, path: &std::path::Path, part: usize) -> Option<Result<Document, String>> {
        let i = self.ahead.iter().position(|a| a.path == path && a.part == part)?;
        let read = self.ahead.swap_remove(i).read;
        Some(read).filter(|r| r.as_ref().map_or(true, |d| !d.disk_changed()))
    }

    /// The file, and its part, that a command would read here and now into the recording open, where it is a long one: a
    /// frontend that is not to stand still meanwhile reads it on a thread (`ahead::Fetch`), and applies the command once
    /// it is there. (None for a reload that asks first about what is unsaved: the question is not to wait.)
    #[cfg(feature = "native")]
    pub fn reads_long(&self, c: &Command) -> Option<(std::path::PathBuf, usize)> {
        let (path, part) = match c {
            Command::OpenReference { path } | Command::OpenBeside { path } => (path.into(), 0),
            Command::Reload => {
                let d = self.doc.as_ref()?;
                let crate::document::Source::Path(p) = &d.source else {
                    return None;
                };
                if self.ask_unsaved && self.unsaved().is_some_and(|u| !u.settings_alone()) {
                    return None;
                }
                (p.clone(), d.part)
            }
            _ => return None,
        };
        let m = std::fs::metadata(&path).ok()?;
        (m.is_file() && m.len() >= crate::ahead::LONG).then_some((path, part))
    }

    /// The same for a file on disk.
    #[cfg(feature = "native")]
    fn recording_at(&mut self, path: &std::path::Path, part: usize) -> Result<Document, String> {
        let read = self.taken_ahead(path, part);
        read.unwrap_or_else(|| Document::open_path(path, part)).map_err(|e| {
            let name = path.file_name().map_or(path.to_string_lossy(), |n| n.to_string_lossy());
            let e = e.strip_prefix(&format!("{}: ", path.display())).unwrap_or(&e);
            crate::document::unread(&name, wireskein_io::not_read_at(path), e, self.lang)
        })
    }

    pub(crate) fn analog_scale(&self, key: &str) -> Result<[f64; 2], String> {
        if let Some(r) = self.layout.style(key).and_then(|c| c.range) {
            return Ok(r);
        }
        let a = self
            .doc()?
            .analog
            .iter()
            .find(|a| a.name == key)
            .ok_or(format!("no analog line {key}"))?;
        let (lo, hi) = a.scale();
        Ok([lo as f64, hi as f64])
    }

    pub(crate) fn check_channels(&self, keys: &[String]) -> Result<(), String> {
        let miss: Vec<&str> = keys
            .iter()
            .filter(|k| self.layout.style(k).is_none())
            .map(|k| k.as_str())
            .collect();
        if miss.is_empty() {
            Ok(())
        } else {
            Err(format!("no such channels: {}", miss.join(", ")))
        }
    }

    /// The lines shown (the digital ones, then the analog ones, in their order, by the names shown) as CSV over the
    /// selection, else the view.
    fn export_csv(&mut self) -> Result<Outcome, String> {
        let axis = self.axis();
        let range = self.selection.or_else(|| self.view_range());
        let doc = self.doc.as_ref().ok_or("no recording open")?;
        let (a, b) = range.unwrap_or(doc.bounds());
        let mut lanes = self.layout.lanes(doc);
        lanes.retain(|l| !l.thin);
        let names: Vec<(usize, String)> = lanes
            .iter()
            .filter_map(|l| match l.kind {
                crate::layout::LaneKind::Digital(i) => Some((i, l.label.clone())),
                _ => None,
            })
            .collect();
        let analog: Vec<(usize, String)> = lanes
            .iter()
            .filter_map(|l| match l.kind {
                crate::layout::LaneKind::Analog(i) => Some((i, l.label.clone())),
                _ => None,
            })
            .collect();
        let every = match self.csv_every {
            Some(s) => Some(wireskein_io::csv::every_ticks(s, doc.tick_hz_exact).map_err(|_| {
                format!(
                    "{}: {}",
                    crate::text::tr("msg.csv_every", self.lang),
                    crate::time::fmt_time(s)
                )
            })?),
            None => None,
        };
        let text = crate::export::changes_csv(
            doc,
            &names,
            &analog,
            &self.layout.math,
            &self.layout.derived,
            a,
            b,
            every,
            &axis,
        )?;
        let name = format!("{}-{a}-{b}.csv", doc.title).replace(['/', '\\', ' '], "_");
        Ok(Outcome::Text {
            name,
            mime: "text/csv",
            text,
        })
    }

    fn export_table(&mut self, list: ListId, format: TableFormat) -> Result<Outcome, String> {
        let axis = self.axis();
        let radix = self.layout.radix;
        let doc = self.doc.as_ref().ok_or("no recording open")?;
        let a = doc
            .analysis
            .as_ref()
            .ok_or(crate::text::tr("msg.no_analysis", self.lang))?;
        let i = self
            .lists
            .iter()
            .position(|l| l.id == list)
            .ok_or(format!("no list {}", list.0))?;
        let l = &mut self.lists[i];
        let rows = l.rows(a).to_vec();
        let model = l.clone();
        let c = a.claims.get(model.claim);
        let (c, y) = c
            .and_then(|c| Some((c, c.layers.get(model.layer)?)))
            .ok_or(crate::text::tr("msg.no_claims", self.lang))?;
        let (text, ext, mime) = match format {
            TableFormat::Csv => (
                crate::export::table_csv(a, &model, &rows, &axis, radix),
                "csv",
                "text/csv",
            ),
            TableFormat::Json => (
                crate::export::table_json(a, &model, &rows, &axis),
                "json",
                "application/json",
            ),
        };
        let name = format!("{}-{}-{}.{ext}", doc.title, c.protocol, y.name).replace(['/', '\\', ' '], "_");
        Ok(Outcome::Text { name, mime, text })
    }

    /// The selected range as the bytes of a WireSkein file, with a file name to offer (where there is no disk to
    /// write to: the web's download). `id`: the new capture's id (`export::range_bytes`).
    pub fn range_bytes(&self, id: Option<String>) -> Result<(String, Vec<u8>), String> {
        let (a, b) = self
            .selection
            .ok_or_else(|| crate::text::tr("msg.no_range", self.lang).to_string())?;
        let d = self.doc()?;
        let bytes = crate::export::range_bytes(d, a, b, id)?;
        let stem = d.title.rsplit_once('.').map(|x| x.0).unwrap_or(&d.title);
        Ok((format!("{stem}-{a}-{b}.wireskein"), bytes))
    }

    /// Rows of a list for display: rows `first..first + count` of those it shows. Their cells' texts are kept by
    /// the list until the rows, its columns, its radix or the time axis change (a list drawn every frame writes
    /// them once); whether a row is a hit or chosen is looked at each time.
    pub fn list_rows(&mut self, list: ListId, first: usize, count: usize) -> Vec<RowView> {
        let axis = self.axis();
        let radix_default = self.layout.radix;
        let (item, search) = (self.item, &self.search);
        let Some(doc) = self.doc.as_ref() else { return vec![] };
        let Some(a) = doc.analysis.as_ref() else { return vec![] };
        let Some(l) = self.lists.iter_mut().find(|l| l.id == list) else {
            return vec![];
        };
        let (claim, layer) = (l.claim, l.layer);
        let radix = l.radix.unwrap_or(radix_default);
        let cols = l.columns(a);
        let (rows, rows_gen) = l.shared_rows(a);
        let Some(lay) = a.layer(claim, layer) else {
            return vec![];
        };
        let key = crate::list::CellsKey {
            rows_gen,
            columns: cols.clone(),
            radix,
            axis,
        };
        let cache = l.cells.keyed(key, lay);
        let bytes = cache.bytes();
        let end = first.saturating_add(count).min(rows.len());
        (first.min(end)..end)
            .map(|pos| {
                let r = rows[pos];
                let it = lay.track.item(r);
                let cells = cache.get_or_make(pos, || {
                    let v = lay.value(r);
                    let mut cells = Vec::with_capacity(cols.len());
                    cells.push(r.to_string());
                    cells.push(axis.label(it.s as f64));
                    cells.push(axis.duration((it.e - it.s) as f64));
                    cells.extend((3..cols.len()).map(|k| {
                        crate::list::cell_shown(&v, &cols[k], &axis, radix, bytes[k], crate::list::CELL_BYTES)
                    }));
                    cells
                });
                RowView {
                    row: r,
                    cells,
                    status: it.status,
                    hit: search.is_hit(claim, layer, r),
                    selected: item == Some(ItemRef { claim, layer, row: r }),
                }
            })
            .collect()
    }
    /// How many rows a list shows.
    pub fn list_len(&mut self, list: ListId) -> usize {
        let Some(a) = self.doc.as_ref().and_then(|d| d.analysis.as_ref()) else {
            return 0;
        };
        self.lists
            .iter_mut()
            .find(|l| l.id == list)
            .map(|l| l.rows(a).len())
            .unwrap_or(0)
    }
    /// Whether the choice of the radix changes anything a list shows (a table of texts, of events has no values).
    pub fn list_in_radix(&self, list: ListId) -> bool {
        let (Some(a), Some(l)) = (self.analysis(), self.list(list)) else {
            return false;
        };
        let cols = l.columns(a);
        l.layer(a)
            .is_some_and(|y| cols.iter().skip(3).any(|c| crate::list::in_radix(y, c)))
    }
    /// A list's rows as they are shown (filtered, sorted, its columns, its radix) as text to copy: a line a row, a tab
    /// between the cells, the headings first; long bytes whole.
    fn copy_table(&mut self, list: ListId) -> Result<Outcome, String> {
        let (axis, lang, layout_radix) = (self.axis(), self.lang, self.layout.radix);
        let a = self
            .doc
            .as_ref()
            .and_then(|d| d.analysis.as_ref())
            .ok_or(crate::text::tr("msg.no_analysis", self.lang))?;
        let l = self
            .lists
            .iter_mut()
            .find(|l| l.id == list)
            .ok_or(format!("no list {}", list.0))?;
        let rows = l.rows(a).to_vec();
        let (cols, radix) = (l.columns(a), l.radix.unwrap_or(layout_radix));
        let y = l.layer(a).ok_or(crate::text::tr("msg.no_claims", lang))?;
        let bytes: Vec<bool> = cols.iter().map(|c| crate::list::holds_bytes(y, c)).collect();
        let heads: Vec<String> = (cols.iter())
            .map(|c| crate::list::column_title(self.layout.made_of(c).unwrap_or(c), lang))
            .collect();
        let mut text = heads.join("\t") + "\n";
        for &r in &rows {
            let (it, v) = (y.track.item(r), y.value(r));
            text += &format!(
                "{r}\t{}\t{}",
                axis.label(it.s as f64),
                axis.duration((it.e - it.s) as f64)
            );
            for (c, b) in cols.iter().zip(&bytes).skip(3) {
                text.push('\t');
                // (a tab or a line's end in a text would break the row)
                let cell = crate::list::cell_shown(&v, c, &axis, radix, *b, usize::MAX);
                text += &cell.replace(['\t', '\n', '\r'], " ");
            }
            text.push('\n');
        }
        let said = crate::plan::fill(crate::text::tr("list.copied", lang), &[("n", rows.len().to_string())]);
        Ok(Outcome::Copy { text, said })
    }
    /// The columns a list shows.
    pub fn list_columns(&self, list: ListId) -> Vec<String> {
        match (self.analysis(), self.list(list)) {
            (Some(a), Some(l)) => l.columns(a),
            _ => vec![],
        }
    }
    /// The row a list should bring into view, taken (a frontend scrolls to it once).
    pub fn take_scroll(&mut self, list: ListId) -> Option<usize> {
        self.lists.iter_mut().find(|l| l.id == list)?.scroll_to.take()
    }

    /// The command ids with their labels and keys, for a list of keys.
    pub fn keys(&self) -> Vec<(CommandId, &'static str, Vec<String>)> {
        command::CATALOGUE
            .iter()
            .map(|c| {
                (
                    CommandId(c.id.into()),
                    c.label(self.lang),
                    self.keymap.keys_of(c.id).iter().map(|k| k.to_string()).collect(),
                )
            })
            .collect()
    }
}

/// A row of a results list as shown.
#[derive(Clone, Debug, PartialEq)]
pub struct RowView {
    /// its row in the layer
    pub row: usize,
    /// "#", time, duration, then the layer's columns shown (shared with the list's cells kept)
    pub cells: std::sync::Arc<[String]>,
    pub status: crate::ann::Status,
    pub hit: bool,
    pub selected: bool,
}

/// A layout (kept from elsewhere: the file's, the user's settings) fitted to a recording: what names channels it
/// does not have left out, its channels it does not name added.
pub(crate) fn fit_layout(mut l: Layout, d: &Document) -> Layout {
    let names: Vec<&str> = d
        .lines
        .iter()
        .map(|l| l.name.as_str())
        .chain(d.analog.iter().map(|a| a.name.as_str()))
        .collect();
    let analog: Vec<&str> = d.analog.iter().map(|a| a.name.as_str()).collect();
    l.math.retain(|m| analog.contains(&m.name.as_str()));
    l.derived.retain(|x| analog.contains(&x.from.as_str()));
    l.channels.retain(|c| names.contains(&c.key.as_str()));
    l.order.retain(|r| match r {
        crate::layout::RowKey::Channel(k) => names.contains(&k.as_str()),
        crate::layout::RowKey::Bus(_) => true,
    });
    l.buses.retain(|b| b.lines.iter().all(|x| names.contains(&x.as_str())));
    let buses: Vec<_> = l.buses.iter().map(|b| b.id).collect();
    l.order
        .retain(|r| !matches!(r, crate::layout::RowKey::Bus(id) if !buses.contains(id)));
    for g in &mut l.groups {
        g.members.retain(|m| names.contains(&m.as_str()));
    }
    l.sync(d);
    l
}

/// Where a row of the run beside the recording's verdicts goes: a section of the run, or a verdict of the recording.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Compared {
    Run(usize),
    Verdict(usize),
}

/// Whether math line `m`'s expression names line `key`.
fn names_line(m: &crate::math::Math, key: &str) -> bool {
    crate::math::parse(&m.expr).is_ok_and(|e| e.lines.iter().any(|n| n == key))
}

/// An analog line's probe and offset as the layout has them.
fn map_of(layout: &Layout, key: &str) -> (f64, f64) {
    let c = layout.style(key);
    (
        c.and_then(|c| c.probe).unwrap_or(1.0),
        c.and_then(|c| c.offset).unwrap_or(0.0),
    )
}

/// The analog lines the layout makes by an expression (`Layout::math`), then the digital lines it makes from
/// analog ones (`Layout::derived`) made in `doc`, on the samples as they are (the analog lines' probe and offset as
/// the layout has them); whether each changed.
fn derive(layout: &Layout, doc: &mut Document) -> (bool, bool) {
    let math = layout
        .math
        .iter()
        .filter_map(|m| m.raw(|n| map_of(layout, n)))
        .collect();
    let unit_of = |a: &crate::analog::AnalogLine| {
        layout
            .style(&a.name)
            .and_then(|c| c.unit.clone())
            .unwrap_or_else(|| a.own_unit.clone())
    };
    let math = doc.set_math(math, &unit_of);
    let raw = layout
        .derived
        .iter()
        .map(|d| {
            let c = layout.style(&d.from);
            let g = c.and_then(|c| c.probe).unwrap_or(1.0);
            let o = c.and_then(|c| c.offset).unwrap_or(0.0);
            d.raw(g, o)
        })
        .collect();
    (math, doc.set_derived(raw))
}

/// The reference's math lines made again (`Reference::math_own`: its own file's expressions, else the main one's in
/// `layout`) on its samples as they are, its lines read as the main recording shows the lines of their names (the
/// probe and offset of `layout`, as they are drawn), rows for them in its layout; then all its analog lines shown so;
/// then its threshold lines (`Reference::derived_own`: its own file's, else the main one's) on the values as shown
/// so. Whether its threshold lines changed (their summaries are to be built).
fn derive_reference(layout: &Layout, r: &mut crate::compare::Reference) -> bool {
    let defs = if r.math_own { &r.own_math } else { &layout.math };
    let math = defs.iter().filter_map(|m| m.raw(|n| map_of(layout, n))).collect();
    let unit_of = |a: &crate::analog::AnalogLine| {
        layout
            .style(&a.name)
            .and_then(|c| c.unit.clone())
            .unwrap_or_else(|| a.own_unit.clone())
    };
    let math = r.doc.set_math(math, &unit_of);
    analog_maps(layout, &mut r.doc);
    let raw = r
        .derived(layout)
        .iter()
        .map(|d| {
            let (g, o) = map_of(layout, &d.from);
            d.raw(g, o)
        })
        .collect();
    let digital = r.doc.set_derived(raw);
    if math || digital {
        // (each threshold line's row under its voltage's, as the main recording's are)
        let mut l = std::mem::take(&mut r.layout);
        l.sync_made(&r.doc, r.derived(layout));
        r.layout = fit_layout(l, &r.doc);
    }
    digital
}

/// The same of a recording captured with the main one (`Reference::captured_with`), by its own layout: a voltage that is
/// a digital signal's is read as one, as the main one's are when it is opened.
pub(crate) fn derive_own(r: &mut crate::compare::Reference) {
    let l = r.layout.clone();
    analog_maps(&l, &mut r.doc);
    let taken = |k: &str| r.own_derived.iter().any(|x| x.from == k) || l.digital_off.iter().any(|x| x == k);
    let auto = r.doc.auto_derived(taken);
    r.own_derived.extend(auto);
    derive_reference(&l, r);
}

/// Each analog line of `doc` shown as its style says (`ChannelStyle::probe`, `offset`).
fn analog_maps(layout: &Layout, doc: &mut Document) {
    for a in &mut doc.analog {
        let c = layout.style(&a.name);
        let (g, o) = c
            .map(|c| (c.probe.unwrap_or(1.0), c.offset.unwrap_or(0.0)))
            .unwrap_or((1.0, 0.0));
        a.set_map(g, o);
        a.set_unit(c.and_then(|c| c.unit.as_deref()));
    }
}
