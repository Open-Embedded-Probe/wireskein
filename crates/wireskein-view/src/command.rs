//! Commands: every change of a session's state is a [`Command`] given to [`crate::Session::apply`], so a session
//! is tested without a screen and replayed (commands are serde values: a log of them is JSON).
//!
//! The commands a user calls by name or key are in [`CATALOGUE`]: each with an id ("view.zoom_in"), an English and
//! a Japanese label, and a default key. [`crate::Session::command_for`] makes the command of an id in the session's
//! context (the pointer's tick, the focused view, the hovered line). [`Keymap`] maps keys to ids (the defaults,
//! changed by `BindKey` / `UnbindKey`); [`palette`] finds ids by a fuzzy match over their labels in either language.

use crate::Tick;
use crate::Viewport;
use crate::callouts::CalloutId;
use crate::job::JobId;
use crate::layout::{BusId, GroupId, Radix, Rgba, RowKey};
use crate::list::ListId;
use crate::markers::MarkerId;
use crate::measure::EdgeKind;
use crate::search::ItemRef;
use crate::text::Lang;
use crate::time::TimeBase;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A wave view's id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ViewId(pub u32);

/// One of the pair of cursors.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Cursor {
    A,
    B,
}

/// A table written as.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TableFormat {
    Csv,
    Json,
}

/// What only the frontend does (its own windows and looks); `apply` hands it back as `Outcome::Ui`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum UiAction {
    OpenPalette,
    ShowKeys,
    OpenFile,
    ToggleTheme,
    FocusSearch,
    DetachList,
    /// the form that adds a decode by hand (lines, protocol, settings: `protocols`)
    AddAnalysis,
    /// the view saved as an image
    ExportPng,
    /// the selected range saved as a recording (asks where: `ExportRange`)
    ExportRange,
    /// a range opened as a recording of its own in a new tab (`Command::OpenRangeTab`): the frontend takes it
    /// (`Session::take_tab`; where a tab is another core, `take_tab_bytes`) and opens it beside the tab in front
    OpenRangeTab,
    /// a file per marker written (asks which folder: `ExportMarkerRanges`)
    ExportByMarkers,
    /// a test run to open (asks which: `OpenRun`)
    OpenRun,
    /// the capture panel (stage 3)
    Capture,
    /// a capture started while a recording is open (`Session::capture_in_tab`): the frontend takes it
    /// (`Session::take_capture_handoff`) and starts it in a new tab (`CaptureCmd::StartFrom`); the recording open
    /// stays as it is
    CaptureInTab,
    /// a recording to open beside the main one, aligned in time (asks which: `OpenReference`)
    OpenReference,
    /// the field of the time span shown, focused (`Command::ViewTimeText`)
    FocusViewTime,
    /// the measurements table's panel brought forward
    ShowStats,
    /// every period's panel brought forward
    ShowPeriods,
    /// the spectrum's panel brought forward
    ShowSpectrum,
    /// the XY panel brought forward
    ShowXy,
    /// the persistence panel brought forward
    ShowPersist,
    /// the automation panel (its rules: `automation`) brought forward
    ShowAuto,
    /// the pattern search's panel brought forward
    ShowPattern,
    /// the delay between two lines' panel brought forward
    ShowDelays,
    /// the tab in front renamed (the frontend asks for its name)
    RenameTab,
    /// the tabs (several recordings open, a session each: the frontend holds them)
    NewTab,
    CloseTab,
    /// the tab in front in a window of its own (the desktop app), or opened in a new browser window (the web)
    DetachTab,
    NextTab,
    PrevTab,
    /// a terminal panel (the frontend adds one: `Command::AddTerminal`, and shows it)
    AddTerminal,
    /// the settings of the analysis (the definitions directories: `Command::SetDefinitions`)
    AnalysisSettings,
    /// the app's settings (its language, theme, devices, keys)
    Settings,
    /// the summary of the results brought forward (`summary`)
    ShowSummary,
    /// the recording held in memory (a capture's) saved: the frontend asks where (`CaptureCmd::Save`), at its first
    /// save (`app.save`)
    SaveRecording,
}

/// A change of a session's state.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Command {
    // the recording
    /// a recording on a disk (feature `native`)
    OpenPath {
        path: String,
        part: usize,
    },
    /// a recording's bytes (the web: a file chosen or dropped)
    OpenBytes {
        name: String,
        bytes: Vec<u8>,
        part: usize,
    },
    /// a recording's bytes fetched from `origin` (the web: its URL; served by `wireskein gui`, a save goes back
    /// there: `Outcome::File`'s `origin`)
    OpenBytesFrom {
        name: String,
        bytes: Vec<u8>,
        part: usize,
        origin: String,
    },
    /// a made-up recording
    OpenSynth {
        changes: u64,
        lines: usize,
    },
    /// another part of the recording open
    OpenPart(usize),
    Close,
    /// the recording open read again from its file (feature `native`): another tool changed it on its disk
    /// (`Session::file_changed_on_disk`). Its part and views kept; what is unsaved is asked about first
    Reload,
    /// the recording open kept as it is although its file changed on its disk: not told again until the file
    /// changes again (a save still asks before writing over it)
    KeepOpenVersion,
    /// the app is to close: at once, or once the question about an unsaved recording is answered
    /// (`Session::take_quit`, `Session::confirm`)
    Quit,
    /// the last edit undone, whichever tool made it (`undo::Edits`: the mask, the markers and the callouts, the
    /// lines' layout, the measurements table, the hints, the pattern, the rules)
    Undo,
    /// the edit undone last done again
    Redo,
    /// a drag ended (a frontend sends it when a marker, a callout or an analog lane's scale is let go): its moves
    /// one edit, the next drag of the same another
    EndDrag,
    /// the answer to the question about an unsaved recording (`Session::confirm`)
    Unsaved(crate::session::Answer),
    /// the file given back to keep (`Outcome::File`) could not be written where it came from, `origin`: it changed
    /// there since it was fetched (the web: `wireskein gui` answered 412). What the save took as kept is unsaved
    /// again and the question is asked (`Reason::Changed`); an error when the recording from there is not open.
    SaveRefused {
        origin: String,
    },
    /// where the file given back to keep without a place (`Outcome::File`, no `origin`: a recording's first save) was
    /// put, when the frontend asked the user: `origin`, the place (a save goes back there from now on), and the name
    /// it has there; no `origin`: the user let it go, and what it held is unsaved again
    SavedTo {
        origin: Option<String>,
        #[serde(default)]
        name: Option<String>,
    },
    /// a test run (its directory or its run.json, feature `native`): verified, its sections placed on its captures,
    /// capture `capture` of it opened (the first when None)
    OpenRun {
        path: String,
        capture: Option<usize>,
    },
    /// another capture of the run open
    OpenRunCapture(usize),
    /// a test run given by the frontend (the web served by `wireskein gui`, which reads the run directory for it):
    /// its directory as named there and its captures' files (run.json's, in order), not verified until
    /// `RunVerified`; no capture opened (the frontend fetches one: `OpenRunCaptureBytes`)
    OpenRunGiven {
        dir: String,
        captures: Vec<String>,
    },
    /// a test run whose files the frontend has (the web: a folder dropped or chosen): its run.json's text; its
    /// captures then come as they are asked for (`OpenRunCaptureBytes`) and its verification as `OpenRunGiven`'s
    OpenRunText {
        dir: String,
        run_json: String,
    },
    /// the verification of the run given (`OpenRunGiven`, `OpenRunText`, the same `dir`): verify's JSON report and the run's
    /// sections (`run::RunView::given_report`), or why it could not be made (`error`)
    RunVerified {
        dir: String,
        #[serde(default)]
        report: Value,
        #[serde(default)]
        sections: Value,
        #[serde(default)]
        error: Option<String>,
    },
    /// capture `capture` of the run open from its bytes (the web fetches them): its part `part` (the part's number
    /// in the file; None: the first), `origin` where they came from (a save goes back there)
    OpenRunCaptureBytes {
        capture: usize,
        bytes: Vec<u8>,
        part: Option<usize>,
        origin: Option<String>,
    },
    CloseRun,
    /// the next / previous section of the run on this recording whose result is NG
    NextNg,
    PrevNg,
    /// a section of the run shown (an index of `RunView::sections`); with no run open, a verdict the recording
    /// keeps (an index of `Document::verdicts`: its part opened first when another is in view)
    ShowSection(usize),
    /// a row of the run beside the recording's verdicts (`Session::run_vs_recorded`) shown by its section's path:
    /// the run's section on this recording (in the part in view if it is there), else the recording's verdict (its
    /// part opened first when another is in view)
    ShowCompared {
        path: String,
    },
    /// the run's results and the recording's verdicts listed only where NG (`Session::verdict_rows`)
    RunNgOnly(bool),
    /// the run's results and the recording's verdicts sorted by a column, descending or not (None: in their order)
    RunSort {
        column: Option<crate::run::RunColumn>,
        desc: bool,
    },
    /// a second recording opened beside the main one (feature `native`: its path), aligned in time (`compare`:
    /// automatically, `AlignBy::Auto`); its lines under the main one's
    OpenReference {
        path: String,
    },
    /// the same from a recording's bytes (the web)
    OpenReferenceBytes {
        name: String,
        bytes: Vec<u8>,
    },
    /// a recording captured at the same time as the main one (its file holds its alignment to it) shown under it, as
    /// those found beside its file are (`beside`; feature `native`). One there already stays as it is
    OpenBeside {
        path: String,
    },
    /// the same from its bytes (the web), `origin` where they came from (`Document::origin`: a save goes back there)
    OpenBesideBytes {
        name: String,
        bytes: Vec<u8>,
        #[serde(default)]
        origin: Option<String>,
    },
    CloseReference,
    /// the reference's math lines: its own file's (`view/layout.json`'s `math`), else the main recording's (the
    /// default: the same expressions on its lines); on the values as shown (the main one's probe and offset)
    SetReferenceMath {
        own: bool,
    },
    /// the reference's threshold lines: its own file's (`view/layout.json`'s `derived`), else the main recording's
    /// (the default: the same thresholds on its lines); on the values as shown (the main one's probe and offset)
    SetReferenceDerived {
        own: bool,
    },
    /// the reference aligned again, another way (a pair of markers, an offset by hand)
    AlignReference(crate::compare::AlignBy),
    /// the reference moved by hand, so much later than it is now (seconds; below 0: earlier)
    ShiftReference {
        seconds: f64,
    },
    /// a recording captured with the open one (`beside`; `of`: from 1, as `Session::other` calls it) moved by hand, so
    /// much later than it is now (seconds; below 0: earlier); where it is goes into its file with `SaveMarkers`
    ShiftBeside {
        of: usize,
        seconds: f64,
    },
    /// a bus found in it shown on the waveform or not
    HideBesideClaim {
        of: usize,
        claim: usize,
        hidden: bool,
    },
    /// it is shown no more (its file stays)
    CloseBeside {
        of: usize,
    },
    /// how the reference is aligned kept in its file (`attach/alignment.json`), for when both are opened again
    SaveReferenceAlignment,
    /// how long the main recording and the reference may disagree on a line before it is a difference, in seconds
    /// (None: `compare::DIFF_TOLERANCE_SAMPLES` of the coarser rate); the differences found again
    SetDiffTolerance {
        seconds: Option<f64>,
    },
    /// the next / previous difference of the two (from the one shown, else from the view's centre) shown
    NextDifference,
    PrevDifference,
    /// a difference shown (an index of `Session::differences`' items)
    ShowDifference(usize),
    /// the main recording's line `main` compared with the reference's line `reference` (None: not compared) in place
    /// of the one of the same name; the differences found again
    SetDiffPair {
        main: String,
        reference: Option<String>,
    },
    /// every line paired by name again (the pairs set by `SetDiffPair` let go); the differences found again
    ResetDiffPairs,
    /// a claim of the reference's analysis shown on the waveform or not
    HideReferenceClaim {
        claim: usize,
        hidden: bool,
    },

    // background work
    /// analyze the part (hints as analyze takes them; `{}` for none), the definitions directories on a disk read
    /// again and the protocol tables and marker dialects in use (theirs and those written here) run after it unless
    /// the hints carry their own (`drafts::HINTS_KEY`, `DIALECTS_KEY`)
    Analyze {
        hints: Value,
    },
    /// analyze and decode ticks [a, b] of the part only (the lines' changes outside left out, their levels held;
    /// `document::cut_lines`), read again; None: all of the part (`Document::analysis_range`)
    AnalyzeRange {
        range: Option<(crate::Tick, crate::Tick)>,
    },
    /// decode the part with a spec's buses (the manual way: lines, protocol and settings chosen)
    Decode {
        spec: Value,
    },
    CancelJob(JobId),
    /// the capture panel: devices, the form, start / stop, presets (`crate::capture`)
    Capture(crate::capture::CaptureCmd),
    CancelAllJobs,
    /// a bus decoded by hand (lines, protocol and settings chosen; `protocols::check` says what is wrong): the
    /// buses asked for so far decoded together in place of the automatic analysis
    AddManualBus(crate::protocols::ManualBus),
    /// a bus asked for by hand dropped (the automatic analysis again when none is left)
    RemoveManualBus(usize),

    // waveform tools
    /// the measurements table: its scope, lines and levels (`stats`)
    Measure(crate::stats::MeasureCmd),
    /// every period of a line: its line, scope, histogram; a row shown (`stats`)
    Periods(crate::stats::PeriodCmd),
    /// the spectrum panel: its line, window, scope, dB or not (`spectrum`)
    Spectrum(crate::spectrum::SpectrumCmd),
    /// the XY panel: its X and Y lines, its scope (`xy`)
    Xy(crate::xy::XyCmd),
    /// the persistence panel: its line, scope, periods a sweep (`persist`)
    Persist(crate::persist::PersistCmd),
    /// the rules of automated actions: added, changed, turned on or off, as a file (`automation`)
    Auto(crate::automation::AutoCmd),
    /// the pattern search on the waveform: its form, a search, its hits gone through (`pattern`)
    Pattern(crate::pattern::PatternCmd),
    /// the delay of each edge of a line to the next edge of another: its lines, scope, limit; a row shown (`delay`)
    Delays(crate::delay::DelayCmd),

    // the focused wave view
    ZoomIn,
    ZoomOut,
    /// zoomed by a factor (>1: in) about pixel x
    ZoomAt {
        x: f32,
        factor: f64,
    },
    /// moved by pixels (positive: later times come in from the right)
    Pan {
        px: f32,
    },
    /// a view's lanes scrolled by pixels (positive: the lanes below come up; the wheel over the names, two fingers
    /// moved up or down), kept within them: `room` the height the frontend shows them in (`Session::lanes_scroll`)
    ScrollLanes {
        view: ViewId,
        dy: f32,
        room: f32,
    },
    PageLeft,
    PageRight,
    Fit,
    /// ticks [t0, t1) shown
    ShowRange {
        t0: f64,
        t1: f64,
    },
    CenterOn {
        t: f64,
    },
    /// the view before the last zoom or jump
    ViewBack,
    /// the view set by times in seconds on the time base's axis: a start and an end, or either with a width, or a
    /// width alone (about the view's centre), or a start or an end alone (the zoom kept)
    ViewTime {
        start: Option<f64>,
        end: Option<f64>,
        width: Option<f64>,
    },
    /// the same typed: "1ms..2.5ms", "1ms+500us", "10us" (a width), "1ms.." / "..2ms"; times as the ruler writes
    /// them, with a unit (s, ms, us / µs, ns, ps; none: seconds), or a time of day on the wall clock ("09:30:01.25")
    ViewTimeText(String),
    SetViewport(Viewport),
    /// the view's width in pixels (the frontend's panel)
    Resize {
        width: f32,
    },
    /// a view's width in pixels, focused or not
    ResizeView {
        view: ViewId,
        width: f32,
    },
    AddView,
    CloseView(ViewId),
    FocusView(ViewId),
    /// follow the other views' time or not
    LinkView {
        view: ViewId,
        linked: bool,
    },
    SetTimeBase(TimeBase),

    // the pointer and the cursors
    /// the pointer over the waveform at tick t (over a line, or not)
    Hover {
        t: f64,
        line: Option<usize>,
    },
    /// the pointer over the reference recording's lanes at tick t of the main one (over its line `line`, or not)
    HoverReference {
        t: f64,
        line: Option<usize>,
    },
    /// the same over a recording captured with it (`of`: from 1)
    HoverBeside {
        of: usize,
        t: f64,
        line: Option<usize>,
    },
    HoverEnd,
    SetCursor {
        which: Cursor,
        t: Tick,
    },
    /// a cursor at the pointer (or the view's centre)
    CursorHere(Cursor),
    ClearCursors,

    // selection
    SelectRange {
        t0: Tick,
        t1: Tick,
    },
    ClearRange,
    ZoomToRange,
    /// a range selected as it is dragged: `SelectRange` with each end on a marker's start or end when one is
    /// drawn within a few pixels of it (`Session::snap_to_marker`)
    DragRange {
        t0: Tick,
        t1: Tick,
    },
    /// a range selected from where it is named (`range::RangeFrom`: a marker's stretch, two markers, the active
    /// part) and brought into view
    SelectFrom(crate::range::RangeFrom),
    /// the view narrowed to a range (`Session::narrow`): the recording as it is, the views, the overview, the
    /// tools' "whole" and the analysis of that range only; kept with the recording at its next save
    /// (wireskein-format §5.9). Said on the line of results with the way back (`Session::line_notes`)
    Narrow(crate::range::RangeFrom),
    /// all of the part shown again
    ShowWhole,
    /// a range as a recording of its own in a new tab, the one open as it is (`Outcome::Ui(OpenRangeTab)`: the
    /// frontend takes it, `Session::take_tab`)
    OpenRangeTab(crate::range::RangeFrom),
    /// the recording cut down to the selected range: a recording of its own in memory, to be saved as a capture's
    /// is (never over the file it came from), its markers in the range kept. The recording before stays in the
    /// edits' journal: `Undo` brings it back, `Redo` cuts again. A file's markers not yet written back are asked
    /// about first
    CropToRange,
    /// the recording cut down to what follows the selection's start (else cursor A, else B), as `CropToRange`
    DeleteBefore,
    /// the recording cut down to what comes before the selection's end (else cursor A, else B), as `CropToRange`
    DeleteAfter,
    /// the recording cut down to what the focused view shows, as `CropToRange`
    CropToView,
    /// an item chosen (in a list or on the waveform)
    SelectItem {
        item: ItemRef,
        from: Option<ListId>,
    },
    ClearItem,
    /// what is chosen, for the place that shows the details of one thing (`detail::Subject`): a channel by a click on
    /// its name, a bus in the results; the other commands choose what they act on (`Session::subject`)
    Choose(crate::detail::Subject),
    NextError,
    PrevError,

    // markers and notes
    /// a marker at tick t (None: the pointer, or the view's centre)
    AddMarker {
        t: Option<Tick>,
        name: Option<String>,
    },
    AddSpanMarker {
        t0: Tick,
        t1: Tick,
        name: Option<String>,
    },
    RemoveMarker(MarkerId),
    /// a marker hidden or shown again: not drawn and passed by "next marker", still in the table; kept in the
    /// file (its `hidden`)
    HideMarker {
        id: MarkerId,
        hidden: bool,
    },
    /// every marker hidden or shown (the markers' own `hidden` are as they were); kept in the file with the layout
    /// (`view/layout.json`'s `markers_hidden`)
    HideMarkers(bool),
    /// every marker shown: all are not hidden any more, nor is any by itself
    ShowMarkers,
    /// a callout over the waves: a box of text with an arrow to tick t (None: the pointer, or the view's centre) on
    /// the channel `line` (None with t None: the line under the pointer; else the time axis); its text (empty: a
    /// word to change); with `range` (ticks [a, b)) the arrow at the range's middle, the range a band (t not read)
    AddCallout {
        t: Option<Tick>,
        line: Option<String>,
        text: String,
        #[serde(default)]
        range: Option<(Tick, Tick)>,
    },
    SetCalloutText {
        id: CalloutId,
        text: String,
    },
    /// a callout's box and arrow drawn in this colour (None: the theme's)
    SetCalloutColor {
        id: CalloutId,
        color: Option<Rgba>,
    },
    /// a callout pointing at a range of ticks [a, b) (its middle; a band), or, None, at one tick again (the range's
    /// middle)
    SetCalloutRange {
        id: CalloutId,
        range: Option<(Tick, Tick)>,
    },
    /// a callout's box put (dx, dy) pixels from its arrow's tip
    MoveCallout {
        id: CalloutId,
        dx: f32,
        dy: f32,
    },
    /// a callout's arrow pointed at tick t of the channel `line` (None: the time axis); a range's middle put there
    /// (its length kept)
    PointCallout {
        id: CalloutId,
        t: Tick,
        line: Option<String>,
    },
    RemoveCallout(CalloutId),
    /// a callout's box made this size in pixels (at least `callouts::MIN_W` × `MIN_H`): its text wrapped to the
    /// width, the box never shorter than the wrapped text; None: as large as its text
    ResizeCallout {
        id: CalloutId,
        size: Option<(f32, f32)>,
    },
    /// another arrow of a callout to each line picked (`Session::picked`) that none of its arrows points at, at its
    /// time (or range)
    AddCalloutArrows(CalloutId),
    /// a callout's other arrow `k` pointed at tick t of the channel `line` (None: the time axis); a range's middle
    /// put there (its length kept)
    PointCalloutArrow {
        id: CalloutId,
        k: usize,
        t: Tick,
        line: Option<String>,
    },
    /// a callout's other arrow `k` taken away
    RemoveCalloutArrow {
        id: CalloutId,
        k: usize,
    },
    /// a callout's other arrow `k` drawn in this colour (None: the callout's)
    SetCalloutArrowColor {
        id: CalloutId,
        k: usize,
        color: Option<Rgba>,
    },
    RenameMarker {
        id: MarkerId,
        name: String,
    },
    SetMarkerNote {
        id: MarkerId,
        note: String,
    },
    SetMarkerColor {
        id: MarkerId,
        color: Option<Rgba>,
    },
    /// a marker over an item read or a thing found, by its words; one found on a channel: on that channel
    MarkItem(ItemRef),
    /// the channel a marker is on, framed there alone (its name in the recording; None: over every lane)
    SetMarkerLine {
        id: MarkerId,
        line: Option<String>,
    },
    MoveMarker {
        id: MarkerId,
        t: Tick,
    },
    /// a marker moved onto the nearest edge (of a line, or of any)
    SnapMarker {
        id: MarkerId,
        line: Option<usize>,
    },
    /// markers placed or moved snap to the nearest edge
    SetSnap(bool),
    /// the recording open read again by itself when its file changes (`Session::watch_disk`; the web: on the server
    /// it came from)
    SetAutoReload(bool),
    JumpMarker(MarkerId),
    NextMarker,
    PrevMarker,
    /// the markers written to the file (feature `native`)
    SaveMarkers,
    /// a note appended to the file's log (feature `native`; a recording held in memory: written into its bytes,
    /// given back with the markers)
    AddNote {
        text: String,
    },
    /// the same at a time the frontend gives (the web: the core has no clock there), as the log writes it
    /// ("2026-12-02T10:00:00+09:00")
    AddNoteAt {
        text: String,
        time: String,
    },

    // search
    Search(String),
    SearchNext,
    SearchPrev,
    /// the next edge after the view's centre (on a line, or the hovered one)
    NextEdge {
        line: Option<usize>,
        kind: EdgeKind,
    },
    PrevEdge {
        line: Option<usize>,
        kind: EdgeKind,
    },
    /// the next pulse shorter than max_ticks
    NextGlitch {
        line: Option<usize>,
        max_ticks: Tick,
    },
    PrevGlitch {
        line: Option<usize>,
        max_ticks: Tick,
    },

    // the channels
    RenameChannel {
        key: String,
        name: Option<String>,
    },
    /// a claim's lines named by their roles in it ("SCL", "SDA"; one taken already with a number after it), as
    /// `RenameChannel` names them: asked for, never done by itself (the names recorded are the default)
    NameByRoles(usize),
    SetChannelColor {
        key: String,
        color: Rgba,
    },
    SetChannelHeight {
        key: String,
        height: f32,
    },
    /// every lane's height times `scale` (None: fitted to the view's height again, `Session::fit_lanes`)
    SetLaneScale {
        scale: Option<f32>,
    },
    /// a channel hidden: its lane a thin one of its name (`Lane::thin`: no waveform, the layers read on it folded
    /// with it), or shown again at its height; kept in the file's layout (`hidden`)
    HideChannel {
        key: String,
        hidden: bool,
    },
    /// the hidden channels' lanes left out altogether (false: thin lanes; `Layout::omit_hidden`)
    OmitHidden(bool),
    /// the marks where the readings took their bits drawn on the clocks' lanes (`reads`; false: not drawn,
    /// `Layout::read_marks_off`)
    ReadMarks(bool),
    /// the frames around what the analysis found worth a look (`findings`; false: not drawn, `Layout::findings_off`)
    Findings(bool),
    /// a line's pulses shorter than `width` (a time: "50ns", "2us"; empty: none) left out of the waveform drawn,
    /// the data as it is (`ChannelStyle::glitch_s`)
    SetGlitchFilter {
        key: String,
        width: String,
    },
    /// an analog line's vertical scale: the values at its lane's foot and top, as typed ("0..3.3", "-1.5..1.5"; one
    /// value: from 0 to it; empty: its data's least and most) (`ChannelStyle::range`)
    SetAnalogRange {
        key: String,
        range: String,
    },
    /// an analog line's probe attenuation ("10", "x10"; empty: none) and its offset in its unit ("-1.5"; empty:
    /// none): its values shown, measured and written as the samples × probe + offset (`ChannelStyle::probe`,
    /// `offset`, kept in view/layout.json)
    SetAnalogProbe {
        key: String,
        probe: String,
    },
    SetAnalogOffset {
        key: String,
        offset: String,
    },
    /// an analog line's unit shown instead of its own ("A" for a current probe; empty: its own) (`ChannelStyle::unit`,
    /// kept in view/layout.json)
    SetAnalogUnit {
        key: String,
        unit: String,
    },
    /// a digital line made from analog line `from` by a threshold in its unit as shown: "1.65" (one), "1.4..1.9"
    /// (with hysteresis: high above the higher, low below the lower), "auto" (found from its samples, as on opening:
    /// `derived::auto`); empty: the line let go. Named `name` (None:
    /// `from` and "_d"); one of that name made again. Read as any line by analyze, the pattern search, the
    /// measurements and CSV; kept in view/layout.json (`Layout::derived`, `derived`)
    SetDerived {
        name: Option<String>,
        from: String,
        threshold: String,
    },
    /// an analog line made by an expression of the analog lines (`math`): "A0 - A1", "A0 * A1", "A0 * 2 + 0.1"
    /// (+ - * / and brackets, the lines by name, on their values as shown); empty: the line let go. Named `name`
    /// (None: M1, M2, ...); one of that name made again. It may name the recording's analog lines and the math
    /// lines before it. Read as any analog line by the measurements, CSV and a threshold (`SetDerived`); kept in
    /// view/layout.json (`Layout::math`, `math`)
    SetMath {
        name: Option<String>,
        expr: String,
    },
    /// an analog line's vertical scale zoomed by `zoom` (above 1: in) about the value at `at` (0 its lane's foot, 1
    /// its top), then moved by `pan` lane heights (positive: the waveform up), from the scale it has (set, else its
    /// data's) (`analog::scaled`; a drag or the wheel on the lane)
    ScaleAnalog {
        key: String,
        zoom: f64,
        at: f64,
        pan: f64,
    },
    /// an analog line's vertical scale fitted to its data in the view (a twentieth of it spare above and below)
    FitAnalog {
        key: String,
    },
    /// as an oscilloscope's autoset: the view on five periods of the first analog line shown (`AnalogLine::period_near`
    /// the view's middle), a rising crossing of its middle at the view's middle; then every analog line shown fitted
    /// to its data in that view (`FitAnalog`). A line with no period found: the time as it is, the lines fitted
    Autoset,
    MoveRow {
        row: RowKey,
        to: usize,
    },
    /// the channels `keys` (those picked in the channels panel) moved together one place up or down the order, each
    /// past the row before (after) it that is not one of them; their order among themselves kept
    MoveChannels {
        keys: Vec<String>,
        up: bool,
    },
    /// rows dropped in a list (the channels panel, the names beside the waves): `rows` taken out, their order kept,
    /// and put together just before the row `before` (if that is one of them, the first after it that is not), at the
    /// end with `None`
    MoveRowsBefore {
        rows: Vec<RowKey>,
        before: Option<RowKey>,
    },
    /// the channels picked (the channels panel's ticks, Ctrl+click on a name beside the waves): what is moved,
    /// grouped or dragged together (`Session::picked`)
    PickChannels {
        keys: Vec<String>,
    },
    /// the channels' table in the order of a column (None: the lanes' order), from the largest when `desc`; the
    /// table alone: the lanes stay as they are (`Session::chan_view`)
    SortChannels {
        col: Option<crate::chantable::Col>,
        #[serde(default)]
        desc: bool,
    },
    /// the channels' table's rows that have these words (in a name, a role, a group; empty: all)
    FilterChannels(String),
    /// one change of a column of the channels' table to each of `keys` (empty: the channels chosen,
    /// `Session::chan_targets`): the rows ticked changed together (`chantable`)
    EditChannels {
        keys: Vec<String>,
        edit: crate::chantable::ChanEdit,
    },
    /// what the screen shows: the ribbon's tab, the band folded, which of the lists below is in front (`ribbon`)
    Screen(crate::ribbon::ScreenCmd),
    AddGroup {
        name: String,
        members: Vec<String>,
    },
    RemoveGroup(GroupId),
    CollapseGroup {
        id: GroupId,
        collapsed: bool,
    },
    AddBus {
        name: String,
        lines: Vec<String>,
        radix: Radix,
    },
    RemoveBus(BusId),
    SetBusRadix {
        id: BusId,
        radix: Radix,
    },
    /// a claim's lines made a group (a bus the engine found)
    GroupClaim(usize),
    HideClaim {
        claim: usize,
        hidden: bool,
    },
    /// a row of a bus (`rows::Row::key`) hidden on the waveform, or shown again; kept for the kind of bus
    /// (`Layout::hidden_rows`). The last row shown of a bus is not hidden (refused in words)
    HideRow {
        claim: usize,
        row: String,
        hidden: bool,
    },
    /// the rows hidden of a bus shown again (None: of every bus)
    ShowRows {
        claim: Option<usize>,
    },
    /// how many layers of each claim are shown
    SetAnnLayers(usize),
    SetRadix(Radix),

    // results lists
    AddList,
    CloseList(ListId),
    ListShow {
        list: ListId,
        claim: usize,
        layer: usize,
    },
    ListColumn {
        list: ListId,
        column: String,
        shown: bool,
    },
    ListFilter {
        list: ListId,
        query: String,
    },
    ListSort {
        list: ListId,
        column: Option<String>,
        desc: bool,
    },
    ListFollow {
        list: ListId,
        on: bool,
    },
    /// a results list reads its bus as text (the bytes run together, as a terminal shows them: `ListModel::text`)
    /// or as a table of rows
    ListText {
        list: ListId,
        on: bool,
    },
    ListRadix {
        list: ListId,
        radix: Option<Radix>,
    },

    // the automatic reading steered (`hints`): each change reads the part again (unless buses asked for by hand
    // are decoded in its place: the hints wait for them to go)
    /// a hint kept and the part read again with it (`Hint::check` first)
    AddHint(crate::hints::Hint),
    /// a hint (an index of `Session::hints`) let go and the part read again
    RemoveHint(usize),
    /// every hint let go and the part read again
    ClearHints,
    /// the definitions directories whose device packs the analysis reads (in this order; feature `native`), the
    /// part read again with them
    SetDefinitions(Vec<String>),
    /// the definitions read from files without a disk (the web app: directories or device packs chosen in the
    /// browser; `hints::definitions_from_files`), all of them, after the directories on a disk; the part read again
    /// with them
    SetDefinitionFiles(Vec<crate::hints::DefinitionFiles>),
    /// a definition written in the app (`drafts`: its place in a definitions directory, `devices/<bus>/...toml`,
    /// `protocols/x.toml` or `markers/x.toml`, and its text) kept, in place of one at that place; checked first
    /// (`drafts::check`, refused with why); the part read again with it
    PutDraft {
        path: String,
        text: String,
    },
    /// the definition written in the app at that place let go; the part read again without it
    RemoveDraft(String),
    /// every definition written in the app, as given (the app's settings given back, another tab's), each checked
    SetDrafts(Vec<crate::hints::DefinitionFile>),
    /// the definitions written in the app written into a directory as a definitions directory (feature `native`:
    /// for `wireskein --definitions DIR`)
    WriteDrafts(String),
    /// the marker stream the segments are read from (`drafts::MarkerStream`: its UART line, its dialect, each None to
    /// be found; as `wireskein segments --markers`), None: found as the lines match most; with one chosen WireSkein's
    /// `heading` is read even with no dialect of the user's. Not kept in the recording; the part read again with it
    SetMarkerStream(Option<crate::drafts::MarkerStream>),
    /// one segment of the marker stream analysed (its path, as `wireskein analyze --segment PATH`: the buses found
    /// over the whole part, their items only those within the segment), None: the whole part again; the part read
    /// again with it (an error when no segment matches). Not kept in the recording
    AnalyzeSegment(Option<String>),
    /// the segment tree of the marker stream (as `wireskein segments --results --events` writes it) made as a job and
    /// handed to the frontend to save (`Outcome::Text`, `{stem}.segments.json`)
    ExportSegments,
    /// the analysis of the part (as `wireskein analyze --mode all` writes it; a decode's when buses were asked for
    /// by hand) made as a job and handed to the frontend to save (`Session::take_delivery`: `Outcome::Text`)
    ExportAnalysis,
    /// the analysis as annotation rows (`wireskein annotate`'s) made as a job and kept in the recording's
    /// `decode/annotations.json` (a file on a disk: written into it; one held in memory: given back as
    /// `Outcome::File` through `Session::take_delivery`)
    SaveAnnotations,

    // terminals (`terminal`)
    /// another terminal, showing `source` (None: the first the analysis has)
    AddTerminal {
        source: Option<crate::terminal::TermSource>,
    },
    CloseTerminal(crate::terminal::TermId),
    TerminalShow {
        term: crate::terminal::TermId,
        source: Option<crate::terminal::TermSource>,
    },
    /// only its lines with these words (any case)
    TerminalFilter {
        term: crate::terminal::TermId,
        query: String,
    },
    /// it follows the waveform (scrolls to the time in view, and to the item chosen) or not
    TerminalFollow {
        term: crate::terminal::TermId,
        on: bool,
    },
    /// its bytes in hex cut at silences, as text cut at newlines, or as they are (None)
    TerminalHex {
        term: crate::terminal::TermId,
        hex: Option<bool>,
    },
    /// a line of it (a row as shown) chosen and shown in the wave views
    ShowTerminalLine {
        term: crate::terminal::TermId,
        row: usize,
    },

    // export
    /// a list's rows as they are shown, as text for the clipboard (a tab between the cells), given back as
    /// `Outcome::Copy`
    CopyTable {
        list: ListId,
    },
    /// a list's rows (as filtered and sorted) as text, given back as `Outcome::Text`
    ExportTable {
        list: ListId,
        format: TableFormat,
    },
    /// the selected range written as a recording (feature `native`; the format by the path's extension)
    ExportRange {
        path: String,
    },
    /// a recording a marker written into the folder `dir` (feature `native`): each marker's stretch within what
    /// is shown (`Session::marker_files`: named after the recording and the marker), nothing written over
    ExportMarkerRanges {
        dir: String,
    },
    /// the lines shown (digital and analog), as CSV a row a change or a sample, over the selected range (else what the
    /// view shows), given back as `Outcome::Text` (`export::changes_csv`)
    ExportCsv,
    /// the focused view's waveform alone as an SVG picture (the ruler, the lanes, the buses; no panel), given back
    /// as `Outcome::Text` (`picture`)
    ExportPicture {
        theme: crate::picture::Theme,
    },
    /// `ExportCsv` at a row every such interval (a time as typed, "1ms"; empty: a row where any line changes;
    /// `Session::csv_every`)
    SetCsvEvery {
        every: String,
    },
    /// a waveform tool's table (the measurements, the limits' failures, every period, the delays, the pattern's
    /// hits, a terminal's lines) as text, given back as `Outcome::Text` (`tables`)
    ExportTool {
        table: crate::tables::ToolTable,
        format: TableFormat,
    },
    /// a kind of the tools' findings drawn as bands along the time axis or not (`bands`)
    SetBands {
        kind: crate::bands::BandKind,
        on: bool,
    },

    // the app
    SetLang(Lang),
    /// the language of what the environment asks for, most wanted first (a browser's `navigator.languages`): the
    /// first one there is, else English (`Lang::of_locales`)
    SetLocale(Vec<String>),
    /// where a row of the summary leads shown (a bus, a loss, a tick: `summary::Target`)
    ShowSummaryTarget(crate::summary::Target),
    /// the capture's rate set to this (a rate the summary found a bus needs: "Capture again at this rate"), and the
    /// capture panel brought forward (`Outcome::Ui(UiAction::Capture)`)
    CaptureAtRate {
        rate_hz: u64,
    },
    /// "New capture" (the start screen, F5 before the settings were shown): the capture's settings shown
    /// (`Outcome::Ui(UiAction::Capture)`), the devices listed; with a device (`source`) opened for the form, or a
    /// preset loaded
    NewCapture {
        source: Option<String>,
        preset: Option<String>,
    },
    /// "Use for the next capture": the recording's hints ("It is…": a protocol on its lines), or else the buses it
    /// found, put in the capture's "What to measure" (on the device's lines of the same names), its pass conditions
    /// with them; the capture's settings shown
    UseForCapture,
    /// a channel layout put in place (one kept for this recording): kept to the recording's channels, the ones it
    /// does not name added
    SetLayout(crate::layout::Layout),
    /// the keys bound as given (a keymap kept), ids no command has dropped
    SetKeymap(Keymap),
    BindKey {
        chord: KeyChord,
        id: CommandId,
    },
    UnbindKey(KeyChord),
    Ui(UiAction),
}

/// A command's id in the catalogue ("view.zoom_in").
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct CommandId(pub String);

impl From<&str> for CommandId {
    fn from(s: &str) -> Self {
        CommandId(s.into())
    }
}

/// A command a user calls by name or key.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CommandInfo {
    pub id: &'static str,
    pub en: &'static str,
    pub ja: &'static str,
    /// its default key ("Ctrl+Shift+N"), if any
    pub key: Option<&'static str>,
}

impl CommandInfo {
    pub fn label(&self, lang: Lang) -> &'static str {
        lang.pick(self.id, self.en, self.ja)
    }
}

const fn c(id: &'static str, en: &'static str, ja: &'static str, key: Option<&'static str>) -> CommandInfo {
    CommandInfo { id, en, ja, key }
}

/// Every command a user calls by name or key.
pub const CATALOGUE: &[CommandInfo] = &[
    c(
        "app.palette",
        "Command palette",
        "コマンドパレット",
        Some("Ctrl+Shift+P"),
    ),
    c("app.keys", "Show keys", "キー割り当てを表示", Some("?")),
    c("app.settings", "Settings…", "設定…", Some("Ctrl+,")),
    c("app.open", "Open a recording…", "記録を開く…", Some("Ctrl+O")),
    c("app.save", "Save", "保存", Some("Ctrl+S")),
    c("app.summary", "Summary of the results", "結果の要約", None),
    c("app.theme", "Dark / light theme", "ダーク / ライトテーマ", None),
    c("app.lang_next", "Next language", "次の言語で表示", None),
    c("file.close", "Close the recording", "記録を閉じる", Some("Ctrl+W")),
    c(
        "file.reload",
        "Read the recording again from its file",
        "記録をファイルから再読み込み",
        None,
    ),
    c(
        "file.auto_reload",
        "Read the recording again when its file changes (on / off)",
        "ファイルの変更時に自動で再読み込み（オン / オフ）",
        None,
    ),
    c("file.next_part", "Next part", "次の区画", Some("Ctrl+PageDown")),
    c("file.prev_part", "Previous part", "前の区画", Some("Ctrl+PageUp")),
    c("app.open_run", "Open a test run…", "テスト実行を開く…", None),
    c("app.capture", "Capture…", "取り込み…", None),
    c("capture.new", "New capture", "新しく取り込む", None),
    c("capture.demo", "Try the demo", "デモで試す", None),
    c(
        "reference.open",
        "Open a recording to compare…",
        "比較対象の記録を開く…",
        None,
    ),
    c(
        "reference.close",
        "Close the compared recording",
        "比較対象を閉じる",
        None,
    ),
    c(
        "reference.align",
        "Align the compared recording again",
        "比較対象の位置を合わせ直す",
        None,
    ),
    c(
        "reference.save",
        "Keep how the compared recording is aligned in its file",
        "比較対象の位置合わせをファイルに保存",
        None,
    ),
    c(
        "reference.next_diff",
        "Next difference from the compared recording",
        "比較対象との次の差分",
        Some("Alt+D"),
    ),
    c(
        "reference.prev_diff",
        "Previous difference from the compared recording",
        "比較対象との前の差分",
        Some("Alt+Shift+D"),
    ),
    c("capture.start", "Start the capture", "取り込みを開始", Some("F5")),
    c("capture.stop", "Stop the capture", "取り込みを停止", Some("Shift+F5")),
    c(
        "capture.force",
        "Trigger now (capture without waiting)",
        "強制トリガー（待たずに取り込む）",
        None,
    ),
    c(
        "capture.repeat",
        "Capture with the last capture's settings (changes since dropped)",
        "前回取り込んだ設定に戻して取り込む（その後の変更は捨てる）",
        Some("Ctrl+F5"),
    ),
    c(
        "capture.refresh",
        "List the capture devices again",
        "取り込みデバイスを再検索",
        None,
    ),
    c("analysis.run", "Analyze again", "再解析", Some("Ctrl+R")),
    c(
        "analysis.range",
        "Analyze the selection only",
        "選択範囲だけを解析",
        None,
    ),
    c("analysis.whole", "Analyze all of the part", "区画全体を解析", None),
    c("analysis.manual", "Add a bus…", "バスを足す…", Some("Ctrl+D")),
    c(
        "analysis.export",
        "Export the analysis (JSON)…",
        "解析結果をエクスポート（JSON）…",
        None,
    ),
    c(
        "analysis.save_annotations",
        "Keep the analysis in the file as annotations",
        "解析結果を注釈としてファイルに保存",
        None,
    ),
    c(
        "analysis.use_for_capture",
        "Use for the next capture",
        "次の取り込みに使う",
        None,
    ),
    c(
        "analysis.clear_hints",
        "Clear the hints and analyze again",
        "ヒントをクリアして再解析",
        None,
    ),
    c(
        "analysis.settings",
        "Analysis settings (definitions)…",
        "解析の設定（定義）…",
        None,
    ),
    c("terminal.add", "Another terminal", "ターミナルを追加", None),
    c(
        "run.next_ng",
        "Next NG of the run",
        "テスト実行の次の NG",
        Some("Alt+N"),
    ),
    c(
        "run.prev_ng",
        "Previous NG of the run",
        "テスト実行の前の NG",
        Some("Alt+Shift+N"),
    ),
    c("export.png", "Save the view as PNG…", "表示を PNG で保存…", None),
    c(
        "export.svg_light",
        "Save the waveform as SVG, in color on white…",
        "波形を SVG で保存（カラー・白背景）…",
        None,
    ),
    c(
        "export.svg_dark",
        "Save the waveform as SVG, in color on black…",
        "波形を SVG で保存（カラー・黒背景）…",
        None,
    ),
    c(
        "export.svg_mono",
        "Save the waveform as SVG, black and white for print…",
        "波形を SVG で保存（モノクロ・印刷用）…",
        None,
    ),
    c(
        "export.range",
        "Save the selection as a recording…",
        "選択範囲を記録として保存…",
        None,
    ),
    c(
        "export.csv",
        "Save the lines as CSV (the selection, or the view)…",
        "チャンネルを CSV で保存（選択範囲または表示範囲）…",
        None,
    ),
    c("range.narrow", "Narrow to the range", "範囲に絞る", Some("Alt+R")),
    c(
        "range.whole",
        "Show the whole recording",
        "全体に戻す",
        Some("Alt+Shift+R"),
    ),
    c(
        "range.narrow_active",
        "Narrow to the active part",
        "動きのある範囲に絞る",
        None,
    ),
    c(
        "range.open_tab",
        "Open the range in a new tab",
        "範囲を新しいタブで開く",
        None,
    ),
    c(
        "export.by_markers",
        "Save a file per marker…",
        "マーカーで分けて保存…",
        None,
    ),
    c(
        "range.crop",
        "Keep only the selection (cut the rest)",
        "選択範囲だけを残す（他を削除）",
        None,
    ),
    c(
        "range.delete_before",
        "Delete before the selection or cursor",
        "選択範囲またはカーソルより前を削除",
        None,
    ),
    c(
        "range.delete_after",
        "Delete after the selection or cursor",
        "選択範囲またはカーソルより後を削除",
        None,
    ),
    c(
        "range.crop_view",
        "Keep only what the view shows",
        "表示範囲だけを残す",
        None,
    ),
    c(
        "job.cancel_all",
        "Cancel background work",
        "バックグラウンド処理をキャンセル",
        None,
    ),
    c("view.zoom_in", "Zoom in", "拡大", Some("=")),
    c("view.zoom_out", "Zoom out", "縮小", Some("-")),
    c("view.fit", "Show all", "全体を表示", Some("F")),
    c("view.lanes_taller", "Taller lanes", "行を高く", Some("Alt+ArrowUp")),
    c("view.lanes_shorter", "Lower lanes", "行を低く", Some("Alt+ArrowDown")),
    c(
        "view.lanes_fit",
        "Lanes fitted to the view's height",
        "行の高さを表示に合わせる",
        Some("Alt+0"),
    ),
    c(
        "view.hidden_out",
        "Leave hidden lanes out, or show them thin",
        "隠した行を出さない／細く出す",
        None,
    ),
    c(
        "view.read_marks",
        "The bits read on the waveform, on or off",
        "波形の上の読んだビットを出す／出さない",
        None,
    ),
    c(
        "view.findings",
        "Frames around what the analysis found, on or off",
        "分析が気づいた点の枠を出す／出さない",
        None,
    ),
    c(
        "view.show_hidden",
        "Show every hidden lane",
        "隠した行をすべて表示",
        None,
    ),
    c(
        "view.autoset",
        "Autoset (five periods, analog lines fitted)",
        "オートセット（5 周期、アナログチャンネルをフィット）",
        None,
    ),
    c(
        "view.back",
        "Back to the previous view",
        "前の表示に戻る",
        Some("Backspace"),
    ),
    c("view.pan_left", "Move left", "左へスクロール", Some("ArrowLeft")),
    c("view.pan_right", "Move right", "右へスクロール", Some("ArrowRight")),
    c("view.page_left", "A page left", "1 画面左へ", Some("PageUp")),
    c("view.page_right", "A page right", "1 画面右へ", Some("PageDown")),
    c(
        "view.zoom_range",
        "Zoom to the selection",
        "選択範囲にズーム",
        Some("Z"),
    ),
    c("view.add", "Another waveform view", "波形ビューを追加", None),
    c(
        "view.time",
        "Show a time span typed…",
        "時間を指定して表示…",
        Some("Ctrl+G"),
    ),
    c("stats.show", "Measurements table", "測定テーブル", None),
    c("periods.show", "Every period of a line", "チャンネルの全周期", None),
    c(
        "spectrum.show",
        "Spectrum of an analog line (FFT)",
        "アナログチャンネルのスペクトル（FFT）",
        None,
    ),
    c(
        "xy.show",
        "XY: one analog line against another",
        "XY: アナログチャンネル同士",
        None,
    ),
    c("edit.undo", "Undo the last edit", "元に戻す", Some("Ctrl+Z")),
    c("edit.redo", "Redo the edit undone", "やり直す", Some("Ctrl+Shift+Z")),
    c("mask.undo", "Undo the mask's last edit", "マスクの編集を元に戻す", None),
    c(
        "mask.redo",
        "Redo the mask's edit undone",
        "マスクの編集をやり直す",
        None,
    ),
    c(
        "auto.show",
        "Automation: rules of actions done by themselves",
        "自動化: ルールによる自動実行",
        None,
    ),
    c(
        "persist.show",
        "Persistence: an analog line's periods over each other",
        "残光表示: アナログチャンネルの周期を重ねて表示",
        None,
    ),
    c("periods.next_outlier", "Next outlier period", "次の外れ値の周期", None),
    c(
        "stats.next_fail",
        "Next failure of a measurement's limit",
        "測定リミットの次の不合格",
        Some("Alt+L"),
    ),
    c(
        "stats.prev_fail",
        "Previous failure of a measurement's limit",
        "測定リミットの前の不合格",
        Some("Alt+Shift+L"),
    ),
    c(
        "delays.show",
        "Delay between two lines (setup / hold)",
        "チャンネル間の遅延（セットアップ / ホールド）",
        None,
    ),
    c(
        "pattern.show",
        "Search a pattern on the waveform…",
        "波形のパターン検索…",
        Some("Ctrl+Shift+F"),
    ),
    c("pattern.next", "Next pattern hit", "パターンの次の一致", Some("F4")),
    c(
        "pattern.prev",
        "Previous pattern hit",
        "パターンの前の一致",
        Some("Shift+F4"),
    ),
    c(
        "pattern.mark_hits",
        "Markers at the pattern's hits",
        "パターンの一致箇所にマーカー",
        None,
    ),
    c(
        "stats.export_csv",
        "Export the measurements as CSV",
        "測定テーブルを CSV でエクスポート",
        None,
    ),
    c(
        "stats.export_fails_csv",
        "Export the limits' failures as CSV",
        "リミットの不合格を CSV でエクスポート",
        None,
    ),
    c(
        "periods.export_csv",
        "Export every period as CSV",
        "全周期を CSV でエクスポート",
        None,
    ),
    c(
        "delays.export_csv",
        "Export the delays as CSV",
        "チャンネル間の遅延を CSV でエクスポート",
        None,
    ),
    c(
        "pattern.export_csv",
        "Export the pattern's hits as CSV",
        "パターンの一致を CSV でエクスポート",
        None,
    ),
    c(
        "bands.limits",
        "Bands: the limits' failures on the waveform",
        "帯: リミットの不合格を波形に表示",
        None,
    ),
    c(
        "bands.pattern",
        "Bands: the pattern's hits on the waveform",
        "帯: パターンの一致を波形に表示",
        None,
    ),
    c(
        "bands.delays",
        "Bands: the delays out of line on the waveform",
        "帯: リミット外の遅延を波形に表示",
        None,
    ),
    c("tab.new", "New tab", "新しいタブ", Some("Alt+T")),
    c("tab.close", "Close the tab", "タブを閉じる", Some("Alt+W")),
    c("tab.next", "Next tab", "次のタブ", Some("Alt+PageDown")),
    c("tab.prev", "Previous tab", "前のタブ", Some("Alt+PageUp")),
    c("tab.rename", "Rename the tab…", "タブの名前を変更…", None),
    c(
        "tab.detach",
        "Open the tab in a new window",
        "タブを新しいウィンドウで開く",
        None,
    ),
    c("time.start", "Time from the start", "時刻の基準: 先頭", None),
    c(
        "time.trigger",
        "Time from the trigger",
        "時刻の基準: トリガー",
        Some("Ctrl+J"),
    ),
    c(
        "time.marker",
        "Time from the nearest marker",
        "時刻の基準: 最寄りのマーカー",
        None,
    ),
    c(
        "time.clock",
        "Time on the probe's clock",
        "時刻の基準: プローブ時刻",
        None,
    ),
    c(
        "time.wall",
        "Time on the wall clock (UTC)",
        "時刻の基準: 実時刻（UTC）",
        None,
    ),
    c(
        "time.shown",
        "Time from the start of the range shown",
        "時刻の基準: 表示範囲の先頭",
        None,
    ),
    c("cursor.a", "Cursor A here", "ここにカーソル A", Some("1")),
    c("cursor.b", "Cursor B here", "ここにカーソル B", Some("2")),
    c("cursor.clear", "Clear the cursors", "カーソルをクリア", Some("Escape")),
    c("marker.add", "Add a marker", "マーカーを追加", Some("M")),
    c(
        "callout.add",
        "Add a callout (a box with an arrow) here",
        "ここに吹き出し（矢印付きのボックス）を追加",
        Some("Shift+M"),
    ),
    c(
        "callout.add_range",
        "Add a callout over the selection (a band with a box)",
        "選択範囲に吹き出し（帯とボックス）を追加",
        None,
    ),
    c(
        "marker.from_range",
        "Marker over the selection",
        "選択範囲を区間マーカーにする",
        Some("Alt+M"),
    ),
    c(
        "marker.select",
        "Select the marker's range",
        "マーカーの範囲を選択",
        None,
    ),
    c(
        "marker.hide_all",
        "Hide or show the markers",
        "マーカーを隠す／表示する",
        Some("Alt+H"),
    ),
    c("marker.show_all", "Show every marker", "マーカーをすべて表示", None),
    c("lanes.row_hide", "Hide this row of the bus", "バスのこの行を隠す", None),
    c(
        "lanes.rows_show",
        "Show the hidden rows of the buses",
        "隠したバスの行を表示",
        None,
    ),
    c("marker.next", "Next marker", "次のマーカー", Some("]")),
    c("marker.prev", "Previous marker", "前のマーカー", Some("[")),
    c(
        "marker.snap",
        "Snap markers to edges",
        "マーカーをエッジにスナップ",
        None,
    ),
    c(
        "marker.save",
        "Keep the markers in the file",
        "マーカーをファイルに保存",
        None,
    ),
    c("error.next", "Next error", "次のエラー", Some("N")),
    c("error.prev", "Previous error", "前のエラー", Some("Shift+N")),
    c("search.focus", "Search the results", "結果を検索", Some("Ctrl+F")),
    c("search.next", "Next hit", "次の一致", Some("F3")),
    c("search.prev", "Previous hit", "前の一致", Some("Shift+F3")),
    c("edge.next", "Next edge", "次のエッジ", Some("Ctrl+ArrowRight")),
    c("edge.prev", "Previous edge", "前のエッジ", Some("Ctrl+ArrowLeft")),
    c("edge.next_rising", "Next rising edge", "次の立ち上がりエッジ", None),
    c("edge.next_falling", "Next falling edge", "次の立ち下がりエッジ", None),
    c("glitch.next", "Next glitch", "次のグリッチ", Some("G")),
    c("glitch.prev", "Previous glitch", "前のグリッチ", Some("Shift+G")),
    c("range.clear", "Clear the selection", "選択を解除", None),
    c("list.add", "Another results list", "結果一覧を追加", None),
    c(
        "list.layer_next",
        "Results list: the bus's next layer",
        "結果一覧: バスの次の層",
        None,
    ),
    c(
        "list.layer_prev",
        "Results list: the bus's previous layer",
        "結果一覧: バスの前の層",
        None,
    ),
    c(
        "list.detach",
        "Results list in a window of its own",
        "結果一覧を別ウィンドウで開く",
        None,
    ),
    c(
        "list.copy",
        "Copy the results list as text",
        "結果一覧をテキストでコピー",
        None,
    ),
    c(
        "list.export_csv",
        "Export the list as CSV",
        "一覧を CSV でエクスポート",
        None,
    ),
    c(
        "list.export_json",
        "Export the list as JSON",
        "一覧を JSON でエクスポート",
        None,
    ),
    c("radix.hex", "Values in hex", "16 進で表示", None),
    c("radix.dec", "Values in decimal", "10 進で表示", None),
    c("radix.bin", "Values in binary", "2 進で表示", None),
    c("radix.ascii", "Values as ASCII", "ASCII で表示", None),
];

/// A command's catalogue entry.
pub fn info(id: &str) -> Option<&'static CommandInfo> {
    CATALOGUE.iter().find(|c| c.id == id)
}

/// A key with its modifiers ("Ctrl+Shift+N"); keys are named as the web names them ("ArrowLeft", "PageUp", "F3",
/// a character for a printable key).
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct KeyChord {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub key: String,
}

impl KeyChord {
    pub fn new(key: &str) -> Self {
        KeyChord {
            ctrl: false,
            shift: false,
            alt: false,
            key: Self::norm(key),
        }
    }
    fn norm(key: &str) -> String {
        if key.chars().count() == 1 {
            key.to_uppercase()
        } else {
            key.to_string()
        }
    }
    /// From "Ctrl+Shift+N" ("Cmd" is taken as Ctrl).
    pub fn parse(s: &str) -> Option<Self> {
        let mut k = KeyChord::new("");
        let parts: Vec<&str> = if s == "+" { vec!["+"] } else { s.split('+').collect() };
        let (key, mods) = parts.split_last()?;
        for m in mods {
            match m.to_ascii_lowercase().as_str() {
                "ctrl" | "cmd" | "control" => k.ctrl = true,
                "shift" => k.shift = true,
                "alt" | "option" => k.alt = true,
                _ => return None,
            }
        }
        if key.is_empty() {
            return None;
        }
        k.key = Self::norm(key);
        Some(k)
    }
}

impl std::fmt::Display for KeyChord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.ctrl {
            f.write_str("Ctrl+")?;
        }
        if self.alt {
            f.write_str("Alt+")?;
        }
        if self.shift {
            f.write_str("Shift+")?;
        }
        f.write_str(&self.key)
    }
}

/// Keys to command ids. Written as what differs from the keys as they start, so that a key a later version gives a
/// new command reaches the one who changed another.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "KeymapKept", into = "KeymapKept")]
pub struct Keymap {
    pub bindings: Vec<(KeyChord, CommandId)>,
}

/// A `Keymap` as it is written: the keys bound otherwise than at the start, and those bound no more. `bindings`: every
/// key (as versions before wrote it, and "the keys as they were" is given), taken as it is.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct KeymapKept {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bindings: Option<Vec<(KeyChord, CommandId)>>,
    #[serde(default)]
    bound: Vec<(KeyChord, CommandId)>,
    #[serde(default)]
    freed: Vec<KeyChord>,
}

impl From<KeymapKept> for Keymap {
    fn from(k: KeymapKept) -> Keymap {
        if let Some(bindings) = k.bindings {
            return Keymap { bindings };
        }
        let mut m = Keymap::default();
        for c in &k.freed {
            m.unbind(c);
        }
        for (c, id) in k.bound {
            m.bind(c, id);
        }
        m
    }
}

impl From<Keymap> for KeymapKept {
    fn from(m: Keymap) -> KeymapKept {
        let start = Keymap::default();
        let freed = (start.bindings.iter())
            .filter(|(c, _)| m.lookup(c).is_none())
            .map(|(c, _)| c.clone())
            .collect();
        let bound = (m.bindings.into_iter())
            .filter(|(c, id)| start.lookup(c) != Some(id))
            .collect();
        KeymapKept {
            bindings: None,
            bound,
            freed,
        }
    }
}

impl Default for Keymap {
    fn default() -> Self {
        let bindings = CATALOGUE
            .iter()
            .filter_map(|c| Some((KeyChord::parse(c.key?)?, CommandId(c.id.into()))))
            .collect();
        Keymap { bindings }
    }
}

impl Keymap {
    /// The id a key calls.
    pub fn lookup(&self, k: &KeyChord) -> Option<&CommandId> {
        self.bindings.iter().find(|(c, _)| c == k).map(|(_, id)| id)
    }
    /// The keys that call an id.
    pub fn keys_of(&self, id: &str) -> Vec<&KeyChord> {
        self.bindings
            .iter()
            .filter(|(_, x)| x.0 == id)
            .map(|(k, _)| k)
            .collect()
    }
    /// A key bound to an id (in place of what it called).
    pub fn bind(&mut self, k: KeyChord, id: CommandId) {
        self.unbind(&k);
        self.bindings.push((k, id));
    }
    pub fn unbind(&mut self, k: &KeyChord) -> bool {
        let n = self.bindings.len();
        self.bindings.retain(|(c, _)| c != k);
        n != self.bindings.len()
    }
}

/// A command the palette found.
#[derive(Clone, Debug, PartialEq)]
pub struct PaletteEntry {
    pub id: &'static str,
    /// in the language asked
    pub label: &'static str,
    pub keys: Vec<String>,
    pub score: i32,
}

/// How well `q` matches `text` as a subsequence (None: not at all): letters in a row and at a word's start score
/// more, a later start less.
pub fn fuzzy(q: &str, text: &str) -> Option<i32> {
    let q: Vec<char> = q.to_lowercase().chars().filter(|c| !c.is_whitespace()).collect();
    if q.is_empty() {
        return Some(0);
    }
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let mut score = 0;
    let mut qi = 0;
    let mut last: Option<usize> = None;
    let mut first = None;
    for (i, &ch) in t.iter().enumerate() {
        if qi < q.len() && ch == q[qi] {
            first.get_or_insert(i);
            score += 1;
            if last == Some(i.wrapping_sub(1)) {
                score += 4;
            }
            if i == 0 || matches!(t[i - 1], ' ' | '.' | '_' | '-' | '/') {
                score += 3;
            }
            last = Some(i);
            qi += 1;
        }
    }
    if qi < q.len() {
        return None;
    }
    Some(score * 10 - first.unwrap_or(0) as i32)
}

/// The commands matching a query, best first: over their labels in both languages and their ids.
pub fn palette(query: &str, lang: Lang, keymap: &Keymap) -> Vec<PaletteEntry> {
    let mut out: Vec<PaletteEntry> = CATALOGUE
        .iter()
        .filter_map(|c| {
            let score = [fuzzy(query, c.en), fuzzy(query, c.ja), fuzzy(query, c.id)]
                .into_iter()
                .flatten()
                .max()?;
            Some(PaletteEntry {
                id: c.id,
                label: c.label(lang),
                keys: keymap.keys_of(c.id).iter().map(|k| k.to_string()).collect(),
                score,
            })
        })
        .collect();
    out.sort_by(|a, b| b.score.cmp(&a.score).then(a.id.cmp(b.id)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_are_written_as_what_differs_from_the_start() {
        let written = |m: &Keymap| serde_json::to_value(m).unwrap();
        let read = |v: serde_json::Value| serde_json::from_value::<Keymap>(v).unwrap();
        let start = Keymap::default();
        assert_eq!(written(&start), serde_json::json!({"bound": [], "freed": []}));
        assert_eq!(read(written(&start)), start);
        // one bound anew, one bound to another command, one bound no more
        let mut m = Keymap::default();
        let (new, id) = (
            KeyChord::parse("Ctrl+Alt+Shift+F9").unwrap(),
            CommandId("view.fit".into()),
        );
        assert!(m.lookup(&new).is_none());
        let (other, gone) = (m.bindings[0].0.clone(), m.bindings[1].0.clone());
        m.bind(new.clone(), id.clone());
        m.bind(other.clone(), id.clone());
        m.unbind(&gone);
        let v = written(&m);
        assert_eq!(v["bound"].as_array().unwrap().len(), 2);
        assert_eq!(v["freed"].as_array().unwrap().len(), 1);
        let back = read(v);
        assert_eq!(back.lookup(&new), Some(&id));
        assert_eq!(back.lookup(&other), m.lookup(&other));
        assert!(back.lookup(&gone).is_none());
        assert_eq!(back.bindings.len(), m.bindings.len());
        // every key, as a version before wrote it: taken as it is
        let whole = serde_json::json!({"bindings": [[new, "view.fit"]]});
        assert_eq!(read(whole).bindings.len(), 1);
    }

    #[test]
    fn catalogue_ids_and_keys_unique() {
        let mut ids = std::collections::BTreeSet::new();
        let mut keys = std::collections::BTreeSet::new();
        for c in CATALOGUE {
            assert!(ids.insert(c.id), "{} twice", c.id);
            if let Some(k) = c.key {
                let k = KeyChord::parse(k).unwrap_or_else(|| panic!("{k}"));
                assert!(keys.insert(k.clone()), "{k} twice");
            }
        }
    }

    #[test]
    fn chords_parse_and_show() {
        let k = KeyChord::parse("ctrl+shift+n").unwrap();
        assert_eq!(k.to_string(), "Ctrl+Shift+N");
        assert_eq!(KeyChord::parse("=").unwrap().key, "=");
        assert!(KeyChord::parse("Hyper+X").is_none());
        let mut m = Keymap::default();
        assert_eq!(m.lookup(&KeyChord::new("f")).unwrap().0, "view.fit");
        m.bind(KeyChord::new("f"), "view.zoom_in".into());
        assert_eq!(m.lookup(&KeyChord::new("F")).unwrap().0, "view.zoom_in");
    }

    #[test]
    fn palette_matches_either_language() {
        let m = Keymap::default();
        let p = palette("zoom in", Lang::En, &m);
        assert_eq!(p[0].id, "view.zoom_in");
        let p = palette("拡大", Lang::Ja, &m);
        assert!(p.iter().take(3).any(|e| e.id == "view.zoom_in"));
        let p = palette("nxt err", Lang::Ja, &m);
        assert_eq!(p[0].id, "error.next");
        assert_eq!(p[0].label, "次のエラー");
        assert_eq!(p[0].keys, ["N"]);
    }
}
