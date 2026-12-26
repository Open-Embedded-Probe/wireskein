//! The ribbon above the waveform, as every frontend shows it (docs/design.md §6): its tabs (Capture, Analysis,
//! Measure, View), each a band of groups with a caption, left to right in the order of the work, each group
//! a few items. An item is a command (by its id), a panel that opens (below from its group, or among the lists
//! under the waveform), or a field a frontend draws by what it is ([`Field`]): the values of the fields are the
//! session's own (`quick`, `chantable`, the layout), so the band, a lane's label and the tables below edit one
//! thing. A group that does not fit folds to a button of its caption and its value now ([`Group::value`]).
//!
//! The screen's state that is not a frontend's private matter is here too ([`Screen`], `Session::screen`): the tab
//! shown, the band folded, which of the lists below is in front and whether they are folded, and whether the card
//! of the channels chosen is open at their lane's label (`chancard`: a channel's settings are there, not on a tab).

use crate::Session;
use crate::command::info;
use crate::detail::Subject;
use crate::text::tr;
use serde::{Deserialize, Serialize};

/// A tab of the ribbon.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RibbonTab {
    /// (a screen kept by a version that had a "Channels" tab is read as this one: a channel's settings are the
    /// card at its lane's label now, `chancard`)
    #[default]
    #[serde(alias = "channels")]
    Capture,
    Analysis,
    Tools,
    View,
}

impl RibbonTab {
    pub const ALL: [RibbonTab; 4] = [
        RibbonTab::Capture,
        RibbonTab::Analysis,
        RibbonTab::Tools,
        RibbonTab::View,
    ];
    pub fn text_key(self) -> &'static str {
        match self {
            RibbonTab::Capture => "rb.capture",
            RibbonTab::Analysis => "rb.analysis",
            RibbonTab::Tools => "rb.tools",
            RibbonTab::View => "rb.view",
        }
    }
    /// Its name in ids and the automation API ("capture").
    pub fn id(self) -> &'static str {
        match self {
            RibbonTab::Capture => "capture",
            RibbonTab::Analysis => "analysis",
            RibbonTab::Tools => "tools",
            RibbonTab::View => "view",
        }
    }
}

/// Which of the lists below the waveform is in front.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Bottom {
    /// the results lists
    #[default]
    Results,
    /// the channels' table (`chantable`)
    Channels,
    /// the buses' table (`bustable`)
    Buses,
    /// the text read on a bus (the terminals)
    Text,
    /// a tool opened, by its panel's name ("stats", "periods")
    Tool(String),
}

impl Bottom {
    /// Its tab's name: what the analysis read, then the two tables of settings, said as such (docs/design.md §6).
    pub fn text_key(&self) -> &'static str {
        match self {
            Bottom::Results => "bottom.list",
            Bottom::Channels => "bottom.channels",
            Bottom::Buses => "bottom.buses",
            Bottom::Text => "bottom.text",
            Bottom::Tool(_) => "rb.tools",
        }
    }
    /// What it is, in a sentence, said under the pointer on its tab ("": a tool, named by its own panel).
    pub fn tip_key(&self) -> &'static str {
        match self {
            Bottom::Results => "bottom.tip.results",
            Bottom::Channels => "bottom.tip.channels",
            Bottom::Buses => "bottom.tip.buses",
            Bottom::Text => "bottom.tip.text",
            Bottom::Tool(_) => "",
        }
    }
    /// A table of settings (the channels', the buses'): its tab stands after a divider, quieter than what is
    /// looked at.
    pub fn settings(&self) -> bool {
        matches!(self, Bottom::Channels | Bottom::Buses)
    }
}

impl Session {
    /// One quiet line for a list below that has nothing to show: what it is for and how it gets its rows. Empty:
    /// it has something, which says it better.
    pub fn bottom_help(&self, b: &Bottom) -> String {
        let key = match b {
            Bottom::Results if self.doc.is_none() => "bottom.help.results_none",
            // (while it is being read, the status line says so)
            Bottom::Results | Bottom::Buses if self.analysing() => return String::new(),
            Bottom::Results if self.lists.first().is_none_or(|l| self.list_pick(l.id).is_none()) => {
                "bottom.help.results_empty"
            }
            Bottom::Channels if self.chan_table().rows.is_empty() => "bottom.help.channels",
            Bottom::Buses if self.analysis().is_none_or(|a| a.claims.is_empty()) => "bottom.help.buses",
            _ => return String::new(),
        };
        tr(key, self.lang).to_string()
    }
}

/// What the screen shows, beyond the recording and how it is looked at.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Screen {
    pub tab: RibbonTab,
    /// the band folded away: only the tabs' row is left; a tab pressed unfolds it (`ScreenCmd::Press`). So at first:
    /// the start screen and the line at the top capture and open, and the waveform wants the height
    pub folded: bool,
    pub bottom: Bottom,
    /// the lists below shown (false: folded to their head)
    pub bottom_open: bool,
    /// the same while no recording is open (`Session::lists_open`): folded until asked for, as the start screen's
    /// steps want the height and there is nothing read to list yet; not kept
    #[serde(skip)]
    pub start_open: bool,
    /// the tools opened among the lists below, by their panels' names ("stats", "periods"), in the order they were
    /// opened: one is there from the press of its button (`ScreenCmd::Bottom` of a tool) until it is closed
    /// (`ScreenCmd::CloseTool`), and nothing else brings it back. Every frontend draws these tabs and no others, so
    /// one closed stays closed whatever the frontend does next (a tab of the app changed, its panels made again)
    pub tools: Vec<String>,
    /// the card of the channels chosen open at their lane's label (`Session::chan_card`); not kept from one run
    /// to the next
    #[serde(skip_deserializing)]
    pub card: bool,
}

impl Default for Screen {
    fn default() -> Self {
        Screen {
            tab: RibbonTab::Capture,
            folded: true,
            bottom: Bottom::Results,
            bottom_open: true,
            start_open: false,
            tools: vec![],
            card: false,
        }
    }
}

/// A change of the screen (`Command::Screen`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScreenCmd {
    Tab(RibbonTab),
    Fold(bool),
    /// a tab's name pressed: the band folded is unfolded at that tab (what is under it moves down: the band is
    /// never laid over the waveform); open, the tab now shown pressed again folds it, another one is switched to
    Press(RibbonTab),
    /// a tab shown with its band open (a panel dropped from one of its groups asked for)
    Show(RibbonTab),
    /// one of the lists below brought to the front (and unfolded); a tool is opened by it (`Screen::tools`)
    Bottom(Bottom),
    BottomOpen(bool),
    /// the lists below unfolded or folded by a press: the recording's (`Screen::bottom_open`), or with none open the
    /// start screen's (`Screen::start_open`)
    ListsOpen(bool),
    /// a tool's tab closed (its panel's name): gone from `Screen::tools`; where it was in front, the results are
    CloseTool(String),
    /// the card of the channels chosen opened at their lane's label, or closed
    Card(bool),
}

impl Screen {
    pub fn apply(&mut self, c: ScreenCmd) {
        match c {
            ScreenCmd::Tab(t) => self.tab = t,
            ScreenCmd::Fold(f) => self.folded = f,
            ScreenCmd::Press(t) => {
                if self.folded {
                    (self.tab, self.folded) = (t, false);
                } else if self.tab == t {
                    self.folded = true;
                } else {
                    self.tab = t;
                }
            }
            ScreenCmd::Show(t) => (self.tab, self.folded) = (t, false),
            ScreenCmd::Bottom(b) => {
                // (a name that is no tool's - what is chosen as a phone shows it among the lists, a panel that
                // drops from the band - opens no tab)
                if let Bottom::Tool(name) = &b
                    && place_of(name) == Place::Under
                    && bottom_of(name) == b
                    && !self.tools.contains(name)
                {
                    self.tools.push(name.clone());
                }
                self.bottom = b;
                self.bottom_open = true;
                self.start_open = true;
            }
            ScreenCmd::BottomOpen(o) => self.bottom_open = o,
            ScreenCmd::ListsOpen(o) => self.bottom_open = o,
            ScreenCmd::CloseTool(name) => {
                self.tools.retain(|t| *t != name);
                if self.bottom == Bottom::Tool(name) {
                    self.bottom = Bottom::Results;
                }
            }
            ScreenCmd::Card(o) => self.card = o,
        }
    }
}

/// A field of a band: a frontend draws it by what it is, from the session's own models.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Field {
    // capture (`Session::quick`, `capture`)
    Device,
    Lines,
    How,
    Trigger,
    /// what is optional: the buses given, the lines' names, the pass conditions
    Optional,
    /// "Capture" / "Stop"
    Go,
    // the channels chosen (`Session::chan_table`'s bulk row), on their card (`chancard`)
    Target,
    Name,
    Color,
    Shown,
    Height,
    Group,
    Order,
    Role,
    Use,
    Threshold,
    TrigMark,
    Glitch,
    Analog,
    // analysis
    Headline,
    // tools
    GoTo,
    // view
    /// what else is done with the range selected: saved as a recording, opened beside, the rest cut
    RangeMore,
    TimeBase,
    Radix,
    AnnLayers,
    LaneScale,
    Bands,
    CsvEvery,
    Arrangement,
}

/// Where a panel an item opens goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PanelPlace {
    /// below from its group, over the waveform, until closed
    Drop,
    /// among the lists under the waveform
    Below,
    /// a page of the settings screen
    Settings,
}

/// What an item is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemKind {
    /// a command by its id (`command::info`, `Session::command_for`)
    Command(&'static str),
    /// a panel by its name (as the automation API names them: "decode", "stats")
    Panel {
        name: &'static str,
        place: PanelPlace,
    },
    Field(Field),
}

/// An item of a group.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Item {
    pub kind: ItemKind,
    /// what it does, as a band says it ("Read again": a verb and its object); a field's caption (empty: it has
    /// none of its own)
    pub label: String,
    /// what a press does, in one sentence, with the command's key after it: said under the pointer and read out
    /// with the label (the texts `tip.<command id>`, `tip.panel.<name>`, `tip.field.<field>`)
    pub tip: String,
    pub enabled: bool,
    /// why it is not enabled, in words: said at the item, which is not pressed for an error. Empty only while it
    /// is enabled
    pub why: String,
}

/// A group of a band: its caption under it, its items.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Group {
    /// its name in ids ("device")
    pub id: &'static str,
    pub caption: String,
    /// what it is set to now, in a few words: with the caption, what it folds to when the band has no room for it
    /// (empty: the caption alone)
    pub value: String,
    /// how long it stays as it is when the band has no room (`keep_of`): the groups of a lower number fold
    /// before it, those of the same number from the right
    pub keep: u8,
    pub items: Vec<Item>,
}

/// A tab and its band.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Band {
    pub tab: RibbonTab,
    pub name: String,
    pub groups: Vec<Group>,
    /// what is under "More" at the band's right end: the rest of the tab, in groups with captions, the items as
    /// a band's (the same labels and sentences). A group of the band that finds no room even folded is shown there
    /// too, by the frontend that measured it
    pub more: Vec<Group>,
    /// "More"
    pub more_label: String,
    /// what "More" is, in a sentence
    pub more_tip: String,
}

/// How long a group stays as it is when its band has no room (docs/design.md §6): the higher, the later it
/// folds. What is used all the time stays to the end ("Capture" itself, what is chosen, the zoom, how the values
/// read); what is set once in a while (the bands over the wave, what the screen has, its arrangement) folds first.
/// A group not named here: 1.
pub fn keep_of(tab: RibbonTab, id: &str) -> u8 {
    use RibbonTab::*;
    match (tab, id) {
        (Capture, "go") => 3,
        (Capture, "device" | "how" | "trigger") => 2,
        (Analysis, "results") => 3,
        (Analysis, "buses") => 2,
        (Analysis, "judged") => 0,
        (Tools, "measure") => 3,
        (Tools, "find" | "marks") => 2,
        (Tools, "analog") => 0,
        (View, "zoom") => 3,
        (View, "range" | "values") => 2,
        _ => 1,
    }
}

/// How a group is shown in the band's room.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Fit {
    /// as it is
    Open,
    /// a button of its caption and its value, that opens it
    Folded,
    /// under the button at the band's end ("»"), with the others that found no room even folded
    Over,
}

/// The room a group takes, as the frontend that draws it measured it.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub struct GroupRoom {
    /// as it is
    pub open: f32,
    /// as a button of its caption and its value
    pub folded: f32,
    /// how long it stays as it is (`Group::keep`)
    #[serde(default)]
    pub keep: u8,
}

/// How each group is shown so that the band fits `room`: folded in the order of what is kept (`GroupRoom::keep`,
/// the lowest first), from the right among those kept alike; when all folded are still too many, they go under
/// the button at the end in the same order (`more`: the room it takes). `gap`: what is between two groups. No
/// width is the core's: a frontend measures its own.
pub fn folds(groups: &[GroupRoom], room: f32, gap: f32, more: f32) -> Vec<Fit> {
    let n = groups.len();
    let mut out = vec![Fit::Open; n];
    let mut total: f32 = groups.iter().map(|g| g.open + gap).sum();
    // the order they give way in: the least kept first, from the right among those kept alike
    let mut order: Vec<usize> = (0..n).rev().collect();
    order.sort_by_key(|i| groups[*i].keep);
    for &i in &order {
        if total <= room {
            break;
        }
        if groups[i].folded < groups[i].open {
            total -= groups[i].open - groups[i].folded;
            out[i] = Fit::Folded;
        }
    }
    if total > room {
        total += more + gap;
        for &i in &order {
            if total <= room {
                break;
            }
            total -= gap
                + if out[i] == Fit::Folded {
                    groups[i].folded
                } else {
                    groups[i].open
                };
            out[i] = Fit::Over;
        }
    }
    // what was folded on the way and fits in the room left after all: unfolded again, the most kept first
    for &i in order.iter().rev() {
        if out[i] == Fit::Folded && total + groups[i].open - groups[i].folded <= room {
            total += groups[i].open - groups[i].folded;
            out[i] = Fit::Open;
        }
    }
    out
}

/// A screen as narrow as a phone's: every group a button of its caption and its value, that opens a sheet from
/// below (docs/design.md §6).
pub fn folds_narrow(n: usize) -> Vec<Fit> {
    vec![Fit::Folded; n]
}

/// Where a panel is in the fixed arrangement.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case", tag = "at", content = "of")]
pub enum Place {
    /// the waveform's
    Middle,
    /// dropped below the band of a tab of the ribbon, from its group, until closed
    Drop(RibbonTab),
    /// among the lists under the waveform
    Under,
    /// what is chosen, at the right of the lists
    Detail,
    /// a page of the settings, by its name ("keys", "dev")
    Settings(&'static str),
    /// a window over the rest, opened from the status line
    Jobs,
}

/// Where the panel of this name (as the automation API names them: "capture", "stats", "terminal-1", "list",
/// "wave") is in the fixed arrangement. A name not known: among the lists below, where a tool goes.
pub fn place_of(name: &str) -> Place {
    match name {
        "wave" => Place::Middle,
        "capture" | "auto" => Place::Drop(RibbonTab::Capture),
        "summary" | "decode" | "analysis" | "info" => Place::Drop(RibbonTab::Analysis),
        "search" | "compare" | "tools" => Place::Drop(RibbonTab::Tools),
        "measure" | "detail" => Place::Detail,
        "keys" => Place::Settings("keys"),
        "perf" => Place::Settings("dev"),
        "jobs" => Place::Jobs,
        _ => Place::Under,
    }
}

/// The list below a panel there is, as the screen names it (`Screen::bottom`).
pub fn bottom_of(name: &str) -> Bottom {
    match name {
        "list" => Bottom::Results,
        "channels" => Bottom::Channels,
        "claims" | "buses" => Bottom::Buses,
        n if n == "terminal" || n.starts_with("terminal-") => Bottom::Text,
        n if n.starts_with("list-") => Bottom::Results,
        n => Bottom::Tool(n.to_string()),
    }
}

/// The static shape of a group: id, caption's key, items.
pub(crate) type Shape = (&'static str, &'static str, &'static [Entry]);

/// An item's shape: a command, a panel (name, its text key, place), or a field (its caption's key, or "").
#[derive(Clone, Copy)]
pub(crate) enum Entry {
    C(&'static str),
    P(&'static str, &'static str, PanelPlace),
    F(Field, &'static str),
}

use Entry::{C, F, P};
use PanelPlace::{Below, Drop, Settings};

// What is on a band is what is used often, in the order of the work, three to five controls a group and four or
// five groups a tab; the rest of the tab is under its "More" (`*_MORE`). Nothing is twice in a tab (docs/design.md
// §6: the ribbon says what to do).

const CAPTURE: &[Shape] = &[
    ("device", "quick.device", &[F(Field::Device, "")]),
    ("lines", "rb.g.lines", &[F(Field::Lines, "")]),
    ("how", "rb.g.how", &[F(Field::How, "")]),
    ("trigger", "quick.trigger", &[F(Field::Trigger, "")]),
    // (every setting of the capture beside "Capture": under "More" it was not found)
    ("go", "rb.go", &[F(Field::Go, ""), P("capture", "quick.more", Drop)]),
];

const CAPTURE_MORE: &[Shape] = &[
    ("optional", "rb.g.optional", &[F(Field::Optional, "")]),
    ("settings", "rb.g.settings", &[P("auto", "rb.rules", Drop)]),
    // (not beside "Capture": the two could not be told apart there)
    ("again", "rb.g.again", &[C("capture.repeat")]),
];

const ANALYSIS: &[Shape] = &[
    (
        "results",
        "rb.g.results",
        &[F(Field::Headline, ""), P("summary", "rb.all_results", Drop)],
    ),
    // (while a range is read alone, "Read all of it" stands in the place of "Read the selection only": `item_of`)
    (
        "buses",
        "rb.g.read",
        &[
            P("decode", "rb.do.decode", Drop),
            C("analysis.run"),
            C("analysis.range"),
        ],
    ),
    (
        "by_hand",
        "rb.g.by_hand",
        &[C("analysis.manual"), P("analysis", "rb.do.analysis", Settings)],
    ),
    ("judged", "rb.g.pass", &[P("run", "rb.do.run", Below)]),
];

const ANALYSIS_MORE: &[Shape] = &[
    (
        "reading",
        "rb.reading",
        &[P("drafts", "panel.drafts", Below), C("analysis.use_for_capture")],
    ),
    ("compare", "rb.g.compare", &[P("claims", "rb.do.claims", Below)]),
    ("recording", "detail.recording", &[P("info", "rb.do.info", Drop)]),
    // where a CSV is written, its row interval
    (
        "export",
        "rb.g.export",
        &[
            C("analysis.export"),
            C("export.csv"),
            F(Field::CsvEvery, "ui.csv_every"),
        ],
    ),
];

const TOOLS: &[Shape] = &[
    (
        "measure",
        "rb.g.time",
        &[
            P("stats", "rb.do.stats", Below),
            P("periods", "panel.periods", Below),
            P("delays", "rb.do.delays", Below),
        ],
    ),
    (
        "find",
        "side.find",
        &[
            P("search", "rb.do.search", Drop),
            P("pattern", "rb.do.pattern", Below),
            F(Field::GoTo, ""),
        ],
    ),
    // in the order of use: put one, turn the selection into one, the table
    (
        "marks",
        "rb.g.mark",
        &[
            C("marker.add"),
            C("marker.from_range"),
            P("markers", "rb.do.markers", Below),
        ],
    ),
    // (always there: greyed, with the reason, on a recording without analog lines)
    (
        "analog",
        "tools.analog",
        &[
            P("spectrum", "rb.do.spectrum", Below),
            P("xy", "rb.do.xy", Below),
            P("persist", "rb.do.persist", Below),
        ],
    ),
];

const TOOLS_MORE: &[Shape] = &[
    ("compare", "rb.g.compare", &[P("compare", "rb.compare_with", Drop)]),
    (
        "marks_more",
        "rb.g.mark",
        &[C("marker.hide_all"), C("callout.add"), C("cursor.a"), C("cursor.b")],
    ),
    ("auto", "panel.auto", &[P("auto", "rb.rules", Drop)]),
];

const VIEW: &[Shape] = &[
    (
        "zoom",
        "rb.g.zoom",
        &[C("view.fit"), C("view.zoom_in"), C("view.zoom_out"), C("view.back")],
    ),
    // in the order of what is wanted (docs/design.md §6.1): look at a part, back; then, under the group's own
    // "More": keep it, beside, cut
    (
        "range",
        "rb.range",
        &[C("range.narrow"), C("range.whole"), F(Field::RangeMore, "")],
    ),
    ("values", "rb.g.values", &[F(Field::Radix, "rb.radix")]),
    // the lanes: their height, and the hidden channels' lanes thin (each with its name) or left out, and all of
    // them shown again
    (
        "lanes",
        "rb.g.lanes",
        &[
            F(Field::LaneScale, "rb.lane_h"),
            C("view.hidden_out"),
            C("view.show_hidden"),
        ],
    ),
];

const VIEW_MORE: &[Shape] = &[
    ("time", "menu.time_base", &[F(Field::TimeBase, "")]),
    // the marks where the readings took their bits, the bands, the layers under a bus
    (
        "wave",
        "rb.g.wave",
        &[
            C("view.read_marks"),
            C("view.findings"),
            F(Field::Bands, ""),
            F(Field::AnnLayers, "ui.ann_layers"),
        ],
    ),
    ("zoom_more", "rb.g.zoom", &[C("view.autoset")]),
    (
        "add",
        "menu.add",
        &[C("view.add"), C("list.add"), C("terminal.add"), C("list.detach")],
    ),
    ("arrange", "menu.arrange", &[F(Field::Arrangement, "")]),
];

/// A command's name as a group that says what it is about shows it ("Narrow" under "Range"), where the
/// catalogue's name is a sentence of its own ("Narrow to the range"): the text `rb.short.<id>`, when there is one.
fn short_label(cmd: &str, lang: crate::text::Lang) -> Option<String> {
    let key = format!("rb.short.{cmd}");
    let text = tr(&key, lang);
    (text != key).then(|| text.to_string())
}

fn shapes(tab: RibbonTab) -> &'static [Shape] {
    match tab {
        RibbonTab::Capture => CAPTURE,
        RibbonTab::Analysis => ANALYSIS,
        RibbonTab::Tools => TOOLS,
        RibbonTab::View => VIEW,
    }
}

/// What is under a tab's "More".
fn more_shapes(tab: RibbonTab) -> &'static [Shape] {
    match tab {
        RibbonTab::Capture => CAPTURE_MORE,
        RibbonTab::Analysis => ANALYSIS_MORE,
        RibbonTab::Tools => TOOLS_MORE,
        RibbonTab::View => VIEW_MORE,
    }
}

/// A text of the catalogue by a key made here; empty where there is none.
fn text_of(key: &str, lang: crate::text::Lang) -> String {
    let text = tr(key, lang);
    if text == key { String::new() } else { text.to_string() }
}

impl Field {
    /// Its name in ids and text keys ("lane_scale": as it is serialised).
    pub fn id(self) -> String {
        serde_json::to_value(self)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_default()
    }
}

/// Where an item stands: on a tab's band, or on the card of the channels chosen (`chancard`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Scope {
    Tab(RibbonTab),
    Card,
}

impl Session {
    /// The channels the card of the channels chosen is about (`chancard`): those picked (`Session::picked`) when
    /// there are several, else the one chosen (`Session::subject`), else the one picked.
    pub fn chan_targets(&self) -> Vec<String> {
        if self.picked.len() > 1 {
            return self.picked.clone();
        }
        match self.subject() {
            Subject::Channel(k) => vec![k],
            _ => self.picked.clone(),
        }
    }

    /// An item of a band or of the card as it stands now.
    pub(crate) fn item_of(&self, e: &Entry, scope: Scope) -> Item {
        let lang = self.lang;
        let t = |k: &'static str| tr(k, lang).to_string();
        let has_doc = self.doc.as_ref();
        let capturing = self.capture.capturing();
        // what makes a range a recording of its own, where the range it would take cannot be one: why, in words
        let cut_why = |cmd: &str| -> Option<String> {
            let r = match cmd {
                "export.range" | "range.crop" => self.selection.filter(|(a, b)| a != b)?,
                "range.open_tab" => self.range_of(crate::range::RangeFrom::Auto).ok()?,
                _ => return None,
            };
            self.cut_refused(r)
        };
        // why a command cannot be used now (None: it can)
        let why_cmd = |cmd: &str| -> Option<String> {
            let selected = self.selection.is_some_and(|(a, b)| a != b);
            let ranged = || {
                self.range_of(crate::range::RangeFrom::Auto)
                    .is_ok_and(|r| r != self.bounds())
            };
            let of_doc = [
                "view.",
                "analysis.",
                "marker.",
                "callout.",
                "cursor.",
                "range.",
                "export.",
            ]
            .iter()
            .any(|p| cmd.starts_with(p));
            let key = match cmd {
                "capture.repeat" if capturing => "why.capturing",
                "capture.repeat" if self.capture.last.is_none() => "why.no_last",
                _ if of_doc && has_doc.is_none() => "why.no_doc",
                "analysis.range" | "export.range" | "range.crop" | "marker.from_range" if !selected => {
                    "why.no_selection"
                }
                "range.whole" if has_doc.is_some_and(|d| d.shown.is_none()) => "why.not_narrowed",
                "view.show_hidden" if !self.layout.channels.iter().any(|c| c.hidden) => "why.nothing_hidden",
                "range.narrow" | "range.open_tab" if !ranged() => "why.no_range",
                _ => return cut_why(cmd),
            };
            Some(t(key))
        };
        let targets = || !self.chan_targets().is_empty();
        let analog = has_doc.is_some_and(|d| !d.analog.is_empty());
        // (while a range is read alone, what brings the whole back stands in the place of what reads a range)
        let e = match *e {
            C("analysis.range") if has_doc.is_some_and(|d| d.analysis_range.is_some()) => C("analysis.whole"),
            e => e,
        };
        match e {
            C(cmd) => {
                let why = why_cmd(cmd);
                let key = self.key_text(cmd);
                let said = text_of(&format!("tip.{cmd}"), lang);
                Item {
                    kind: ItemKind::Command(cmd),
                    // (a switch says what a press does now)
                    label: (cmd == "view.hidden_out" && self.layout.omit_hidden)
                        .then(|| t("rb.hidden_thin"))
                        .or_else(|| {
                            (cmd == "view.read_marks" && self.layout.read_marks_off).then(|| t("rb.reads_show"))
                        })
                        .or_else(|| (cmd == "view.findings" && self.layout.findings_off).then(|| t("rb.findings_show")))
                        .or_else(|| short_label(cmd, lang))
                        .unwrap_or_else(|| info(cmd).map(|c| c.label(lang)).unwrap_or(cmd).to_string()),
                    tip: if key.is_empty() || said.is_empty() {
                        format!("{said}{key}")
                    } else {
                        format!("{said} ({key})")
                    },
                    enabled: why.is_none(),
                    why: why.unwrap_or_default(),
                }
            }
            P(name, key, place) => {
                let why = match (name, place) {
                    (_, Settings) | ("capture" | "auto" | "compare" | "drafts", _) => None,
                    _ if has_doc.is_none() => Some(t("why.no_doc")),
                    ("spectrum" | "xy" | "persist", _) if !analog => Some(t("why.no_analog")),
                    _ if scope == Scope::Card && !targets() => Some(t("rb.no_target_hint")),
                    _ => None,
                };
                Item {
                    kind: ItemKind::Panel { name, place },
                    label: t(key),
                    tip: text_of(&format!("tip.panel.{name}"), lang),
                    enabled: why.is_none(),
                    why: why.unwrap_or_default(),
                }
            }
            F(f, key) => {
                let why = match scope {
                    Scope::Tab(RibbonTab::Capture | RibbonTab::Analysis) => None,
                    Scope::Card => (!targets()).then(|| t("rb.no_target_hint")),
                    Scope::Tab(RibbonTab::Tools | RibbonTab::View) => {
                        (has_doc.is_none() && f != Field::Arrangement).then(|| t("why.no_doc"))
                    }
                };
                Item {
                    kind: ItemKind::Field(f),
                    label: if key.is_empty() { String::new() } else { t(key) },
                    tip: text_of(&format!("tip.field.{}", f.id()), lang),
                    enabled: why.is_none(),
                    why: why.unwrap_or_default(),
                }
            }
        }
    }

    /// One tab's band as it stands now.
    pub fn band(&self, tab: RibbonTab) -> Band {
        let lang = self.lang;
        let t = |k: &'static str| tr(k, lang).to_string();
        let quick = (tab == RibbonTab::Capture).then(|| self.quick());
        let quick_value = |i: usize| quick.as_ref().and_then(|q| q.get(i)).map(|q| q.value.clone());
        let group = |(id, caption, entries): &Shape, on_band: bool| {
            let items = entries.iter().map(|e| self.item_of(e, Scope::Tab(tab))).collect();
            let value = match (tab, *id) {
                (RibbonTab::Capture, "device") => quick_value(0),
                (RibbonTab::Capture, "lines") => quick_value(1),
                (RibbonTab::Capture, "how") => quick_value(2),
                (RibbonTab::Capture, "trigger") => quick_value(3),
                (RibbonTab::View, "values") => Some(t(self.layout.radix.text_key())),
                // how many are hidden, on its folded button too
                (RibbonTab::View, "lanes") => {
                    let n = self.layout.channels.iter().filter(|c| c.hidden).count();
                    (n > 0).then(|| n.to_string())
                }
                // a view narrowed says so on its folded button too
                (RibbonTab::View, "range") => self.doc.as_ref().and_then(|d| d.shown).map(|(a, b)| {
                    let x = self.axis();
                    let brief = crate::range::brief;
                    format!("{} – {}", brief(&x.label(a as f64)), brief(&x.label(b as f64)))
                }),
                _ => None,
            };
            Group {
                id,
                caption: t(caption),
                value: value.unwrap_or_default(),
                keep: if on_band { keep_of(tab, id) } else { 0 },
                items,
            }
        };
        Band {
            tab,
            name: t(tab.text_key()),
            groups: shapes(tab).iter().map(|g| group(g, true)).collect(),
            more: more_shapes(tab).iter().map(|g| group(g, false)).collect(),
            more_label: t("rb.more"),
            more_tip: t("rb.more_tip"),
        }
    }

    /// Every tab's band, in order.
    pub fn ribbon(&self) -> Vec<Band> {
        RibbonTab::ALL.into_iter().map(|t| self.band(t)).collect()
    }

    /// The channels the card is about, in words: "D1", "D3 D4 D6", "12 channels", or that none is chosen.
    pub fn chan_target_text(&self) -> String {
        let targets = self.chan_targets();
        match targets.len() {
            0 => tr("rb.no_target", self.lang).to_string(),
            1..=4 => targets
                .iter()
                .map(|k| self.layout.full_name(k, self.lang))
                .collect::<Vec<_>>()
                .join(" "),
            n => crate::plan::fill(tr("rb.n_channels", self.lang), &[("n", n.to_string())]),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::Command;

    #[test]
    fn the_bands_name_commands_and_texts_there_are() {
        let s = Session::new();
        for lang in crate::Lang::all() {
            let mut s2 = Session::new();
            s2.lang = lang;
            for b in s2.ribbon() {
                assert_ne!(b.name, b.tab.text_key(), "{:?}", b.tab);
                assert!(!b.more.is_empty() && !b.more_label.contains('.') && !b.more_tip.contains("rb."));
                for g in b.groups.iter().chain(&b.more) {
                    assert!(
                        !g.caption.contains('.') || g.caption.contains(' '),
                        "{}: {}",
                        g.id,
                        g.caption
                    );
                    for i in &g.items {
                        if let ItemKind::Command(id) = i.kind {
                            assert!(info(id).is_some(), "{id}");
                            // (these two need a range selected)
                            let ranged = matches!(id, "analysis.range" | "marker.from_range");
                            assert!(ranged || s.command_for(id).is_some(), "{id}");
                        }
                        if !matches!(i.kind, ItemKind::Field(_)) {
                            assert!(!i.label.is_empty() && !i.label.starts_with("rb."), "{:?}", i.kind);
                        }
                    }
                }
            }
        }
        // a group's id is said once in its tab, on the band or under "More"
        for t in RibbonTab::ALL {
            let ids: Vec<_> = shapes(t).iter().chain(more_shapes(t)).map(|g| g.0).collect();
            let mut d = ids.clone();
            d.sort();
            d.dedup();
            assert_eq!(d.len(), ids.len(), "{t:?}");
        }
    }

    /// A session with a recording: the demo device's, captured.
    fn recorded() -> Session {
        use crate::capture::{CaptureCmd, Length};
        let mut s = Session::new();
        s.ask_unsaved = false;
        s.set_capture_registry(wireskein_capture::Registry::new().with(Box::new(wireskein_capture::demo_now::DemoNow)));
        s.apply(Command::Resize { width: 1000.0 }).unwrap();
        for c in [
            CaptureCmd::Demo,
            CaptureCmd::SetLength(Length::Seconds(0.05)),
            CaptureCmd::Start,
        ] {
            s.apply(Command::Capture(c)).unwrap();
            s.step_capture_tasks();
        }
        while s.step_jobs(1 << 12) {}
        s
    }

    /// Every item of a tab, on its band and under its "More".
    fn items(b: &Band) -> impl Iterator<Item = &Item> {
        b.groups.iter().chain(&b.more).flat_map(|g| &g.items)
    }

    #[test]
    fn every_control_says_what_it_does_and_why_it_cannot_be_used() {
        // with nothing open (most is greyed) and with a recording (most is not), in every language
        let with_doc = recorded;
        for lang in crate::Lang::all() {
            for mut s in [Session::new(), with_doc()] {
                s.lang = lang;
                for b in s.ribbon() {
                    for i in items(&b) {
                        // one sentence: more than the key it is called by
                        assert!(
                            i.tip.chars().count() > 12 && !i.tip.starts_with("tip."),
                            "{lang:?} {:?}: no sentence ({:?})",
                            i.kind,
                            i.tip
                        );
                        assert_eq!(i.enabled, i.why.is_empty(), "{lang:?} {:?}: {:?}", i.kind, i.why);
                        assert!(!i.why.starts_with("why."), "{:?}", i.kind);
                    }
                }
                // the choices of a group's own "More" say it too
                let m = s.field_model(Field::RangeMore, &s.field_cx(RibbonTab::View));
                assert_eq!(m.choices.len(), 3);
                assert!(m.choices.iter().all(|c| c.tip.chars().count() > 12), "{:?}", m.choices);
            }
        }
        // nothing open: what needs a recording says so, and what does not is there to press
        let s = Session::new();
        let b = s.band(RibbonTab::Tools);
        let of = |b: &Band, k: ItemKind| items(b).find(|i| i.kind == k).cloned().unwrap();
        let stats = of(
            &b,
            ItemKind::Panel {
                name: "stats",
                place: PanelPlace::Below,
            },
        );
        assert_eq!(
            (stats.enabled, stats.why.as_str()),
            (false, "Usable once a recording is open or captured")
        );
        assert!(
            of(
                &b,
                ItemKind::Panel {
                    name: "compare",
                    place: PanelPlace::Drop
                }
            )
            .enabled
        );
        let b = s.band(RibbonTab::Capture);
        assert_eq!(
            of(&b, ItemKind::Command("capture.repeat")).why,
            "Nothing was captured yet"
        );
        // a recording, no range selected, no analog line: each says its own reason
        let s = with_doc();
        assert!(s.doc.is_some());
        {
            let b = s.band(RibbonTab::Tools);
            assert_eq!(
                of(&b, ItemKind::Command("marker.from_range")).why,
                "Select a range first: Shift and a drag over the waveform"
            );
            assert!(of(&b, ItemKind::Command("marker.add")).enabled);
            let b = s.band(RibbonTab::View);
            assert_eq!(of(&b, ItemKind::Command("view.show_hidden")).why, "No lane is hidden");
            assert_eq!(
                of(&b, ItemKind::Command("range.whole")).why,
                "The whole recording is shown already"
            );
        }
    }

    #[test]
    fn a_tab_has_each_thing_once_and_a_band_only_what_is_used_often() {
        for t in RibbonTab::ALL {
            let all: Vec<&Shape> = shapes(t).iter().chain(more_shapes(t)).collect();
            let mut seen = std::collections::BTreeSet::new();
            for (_, _, entries) in &all {
                for e in entries.iter() {
                    let key = match *e {
                        C(id) => format!("c:{id}"),
                        P(name, _, _) => format!("p:{name}"),
                        F(f, _) => format!("f:{}", f.id()),
                    };
                    assert!(seen.insert(key.clone()), "{t:?}: {key} twice");
                }
            }
            // four or five groups, each of one to five controls
            let band = shapes(t);
            assert!((4..=5).contains(&band.len()), "{t:?}: {} groups", band.len());
            for (id, _, entries) in band {
                assert!((1..=5).contains(&entries.len()), "{t:?} {id}");
            }
        }
        // what a band had before "More" is all still there: on a band, under a "More", or in a group's own menu
        let s = Session::new();
        let mut there = std::collections::BTreeSet::new();
        for b in s.ribbon() {
            for i in items(&b) {
                match i.kind {
                    ItemKind::Command(id) => there.insert(id.to_string()),
                    ItemKind::Panel { name, .. } => there.insert(name.to_string()),
                    ItemKind::Field(f) => there.insert(f.id()),
                };
            }
        }
        there.extend(crate::fields::RANGE_MORE.iter().map(|c| c.to_string()));
        for was in [
            "capture",
            "auto",
            "capture.repeat",
            "summary",
            "decode",
            "analysis.run",
            "analysis.range",
            "analysis.manual",
            "analysis",
            "drafts",
            "analysis.use_for_capture",
            "run",
            "claims",
            "info",
            "analysis.export",
            "stats",
            "periods",
            "delays",
            "spectrum",
            "xy",
            "persist",
            "compare",
            "search",
            "pattern",
            "go_to",
            "marker.add",
            "marker.from_range",
            "markers",
            "marker.hide_all",
            "callout.add",
            "cursor.a",
            "cursor.b",
            "view.fit",
            "view.zoom_in",
            "view.zoom_out",
            "view.back",
            "view.autoset",
            "range.narrow",
            "range.whole",
            "export.range",
            "range.open_tab",
            "range.crop",
            "time_base",
            "radix",
            "ann_layers",
            "csv_every",
            "lane_scale",
            "view.hidden_out",
            "view.show_hidden",
            "view.read_marks",
            "view.findings",
            "bands",
            "view.add",
            "list.add",
            "terminal.add",
            "list.detach",
            "arrangement",
            "optional",
            "device",
            "lines",
            "how",
            "trigger",
            "go",
            "headline",
        ] {
            assert!(there.contains(was), "{was} is on no tab");
        }
    }

    #[test]
    fn a_range_read_alone_offers_the_whole_in_its_place() {
        let mut s = recorded();
        let read = |s: &Session| {
            let b = s.band(RibbonTab::Analysis);
            b.groups.iter().find(|g| g.id == "buses").unwrap().items[2].clone()
        };
        assert_eq!(read(&s).kind, ItemKind::Command("analysis.range"));
        s.doc.as_mut().unwrap().analysis_range = Some((10, 20));
        let it = read(&s);
        assert_eq!(
            (it.kind, it.label.as_str(), it.enabled),
            (ItemKind::Command("analysis.whole"), "Read all of it", true)
        );
    }

    fn rooms(open: &[f32], folded: f32, last: &[usize]) -> Vec<GroupRoom> {
        open.iter()
            .enumerate()
            .map(|(i, o)| GroupRoom {
                open: *o,
                folded,
                keep: last.contains(&i) as u8,
            })
            .collect()
    }

    #[test]
    fn what_is_used_most_stays_open_the_longest() {
        use Fit::{Folded, Open, Over};
        // kept 3, 2, 1, 2, 0, 0: the two of 0 fold first (from the right), then the 1, then the 2s from the right
        let g: Vec<GroupRoom> = [3, 2, 1, 2, 0, 0]
            .iter()
            .map(|k| GroupRoom {
                open: 100.0,
                folded: 40.0,
                keep: *k,
            })
            .collect();
        let at = |room: f32| folds(&g, room, 0.0, 30.0);
        assert_eq!(at(600.0), vec![Open; 6]);
        assert_eq!(at(540.0), vec![Open, Open, Open, Open, Open, Folded]);
        assert_eq!(at(480.0), vec![Open, Open, Open, Open, Folded, Folded]);
        assert_eq!(at(420.0), vec![Open, Open, Folded, Open, Folded, Folded]);
        assert_eq!(at(360.0), vec![Open, Open, Folded, Folded, Folded, Folded]);
        assert_eq!(at(300.0), vec![Open, Folded, Folded, Folded, Folded, Folded]);
        assert_eq!(at(240.0), vec![Folded; 6]);
        // under the end in the same order
        assert_eq!(at(230.0), vec![Folded, Folded, Folded, Folded, Folded, Over]);
        assert_eq!(at(150.0), vec![Folded, Folded, Over, Folded, Over, Over]);
        // every band: what it is for stays to the end, and what is set once in a while gives way first
        for t in RibbonTab::ALL {
            let ids: Vec<_> = shapes(t).iter().map(|g| g.0).collect();
            let keeps: Vec<u8> = ids.iter().map(|id| keep_of(t, id)).collect();
            assert_eq!(
                keeps.iter().filter(|k| **k == 3).count(),
                1,
                "{t:?}: one group kept to the end"
            );
            assert!(keeps.iter().any(|k| *k < 2), "{t:?}: a group that gives way first");
        }
        // the View tab in a room too small by a little: how the values read stays, the lanes' group folds
        let s = Session::new();
        let band = s.band(RibbonTab::View);
        let g: Vec<GroupRoom> = band
            .groups
            .iter()
            .map(|g| GroupRoom {
                open: 100.0,
                folded: 40.0,
                keep: g.keep,
            })
            .collect();
        let f = folds(&g, 100.0 * g.len() as f32 - 50.0, 0.0, 30.0);
        let of = |id: &str| f[band.groups.iter().position(|g| g.id == id).unwrap()];
        assert_eq!((of("values"), of("zoom"), of("range")), (Open, Open, Open));
        assert_eq!(of("lanes"), Folded);
    }

    #[test]
    fn the_groups_fold_from_the_right_and_then_go_under_the_end() {
        use Fit::{Folded, Open, Over};
        // room for all: none folded
        let g = rooms(&[100.0, 200.0, 150.0, 80.0], 60.0, &[3]);
        assert_eq!(folds(&g, 600.0, 10.0, 30.0), vec![Open; 4]);
        // not for all: from the right, the one that folds last kept open
        assert_eq!(folds(&g, 500.0, 10.0, 30.0), vec![Open, Open, Folded, Open]);
        assert_eq!(folds(&g, 400.0, 10.0, 30.0), vec![Open, Folded, Folded, Open]);
        // what was folded on the way and fits after all is unfolded again, from the left
        assert_eq!(folds(&g, 380.0, 10.0, 30.0), vec![Open, Folded, Folded, Open]);
        assert_eq!(folds(&g, 345.0, 10.0, 30.0), vec![Open, Folded, Folded, Open]);
        assert_eq!(folds(&g, 330.0, 10.0, 30.0), vec![Folded, Folded, Folded, Open]);
        // the one kept for last folds when the others are not enough
        assert_eq!(folds(&g, 290.0, 10.0, 30.0), vec![Folded, Folded, Folded, Folded]);
        // all folded are still too many: those at the right under the button at the end, the last one last
        assert_eq!(folds(&g, 250.0, 10.0, 30.0), vec![Folded, Folded, Over, Folded]);
        assert_eq!(folds(&g, 110.0, 10.0, 30.0), vec![Over, Over, Over, Folded]);
        assert_eq!(folds(&g, 20.0, 10.0, 30.0), vec![Over; 4]);
        // a group no narrower folded than open is not folded
        let g = rooms(&[50.0, 200.0], 60.0, &[]);
        assert_eq!(folds(&g, 200.0, 10.0, 30.0), vec![Open, Folded]);
        assert_eq!(folds_narrow(3), vec![Folded; 3]);
        // every band's groups, whatever their widths: none is lost, and what is shown fits when anything can
        for room in [0.0_f32, 90.0, 333.0, 1000.0] {
            let g = rooms(&[120.0, 90.0, 300.0, 40.0, 220.0], 70.0, &[0]);
            let f = folds(&g, room, 17.0, 34.0);
            assert_eq!(f.len(), g.len());
            let used: f32 = g
                .iter()
                .zip(&f)
                .map(|(g, f)| match f {
                    Open => g.open + 17.0,
                    Folded => g.folded + 17.0,
                    Over => 0.0,
                })
                .sum::<f32>()
                + if f.contains(&Over) { 34.0 + 17.0 } else { 0.0 };
            assert!(used <= room || f.iter().all(|x| *x == Over), "{room}: {f:?} {used}");
        }
    }

    #[test]
    fn a_panel_has_one_place() {
        assert_eq!(place_of("capture"), Place::Drop(RibbonTab::Capture));
        assert_eq!(place_of("decode"), Place::Drop(RibbonTab::Analysis));
        assert_eq!(place_of("search"), Place::Drop(RibbonTab::Tools));
        assert_eq!(place_of("stats"), Place::Under);
        assert_eq!(place_of("terminal-3"), Place::Under);
        assert_eq!(place_of("detail"), Place::Detail);
        assert_eq!(place_of("keys"), Place::Settings("keys"));
        assert_eq!(place_of("jobs"), Place::Jobs);
        // every panel an item of a band opens is where the item says it is
        for tab in RibbonTab::ALL {
            for (_, _, entries) in shapes(tab) {
                for e in entries.iter() {
                    if let P(name, _, at) = *e {
                        match (at, place_of(name)) {
                            (Drop, Place::Drop(_)) | (Below, Place::Under) | (Settings, _) => {}
                            x => panic!("{name}: {x:?}"),
                        }
                    }
                }
            }
        }
        assert_eq!(bottom_of("channels"), Bottom::Channels);
        assert_eq!(bottom_of("claims"), Bottom::Buses);
        assert_eq!(bottom_of("terminal-2"), Bottom::Text);
        assert_eq!(bottom_of("xy"), Bottom::Tool("xy".into()));
        assert_eq!(
            serde_json::to_string(&place_of("auto")).unwrap(),
            r#"{"at":"drop","of":"capture"}"#
        );
    }

    /// A tool below is there from the press of its button until it is closed: closed, nothing but its button brings
    /// it back, and the one in front after it is the results.
    #[test]
    fn a_tool_closed_stays_closed_until_it_is_asked_for() {
        let mut s = Session::new();
        let tool = |n: &str| Bottom::Tool(n.to_string());
        let screen = |s: &mut Session, c: ScreenCmd| s.apply(Command::Screen(c)).unwrap();
        for n in ["periods", "stats", "periods"] {
            screen(&mut s, ScreenCmd::Bottom(tool(n)));
        }
        assert_eq!(s.screen.tools, ["periods", "stats"], "each once, in the order opened");
        assert_eq!(s.screen.bottom, tool("periods"));
        // the one in front closed: gone, the results in front
        screen(&mut s, ScreenCmd::CloseTool("periods".into()));
        assert_eq!(
            (s.screen.tools.clone(), s.screen.bottom.clone()),
            (vec!["stats".to_string()], Bottom::Results)
        );
        // whatever else the screen does, it does not come back
        for c in [
            ScreenCmd::Bottom(Bottom::Channels),
            ScreenCmd::Bottom(Bottom::Results),
            ScreenCmd::BottomOpen(false),
            ScreenCmd::BottomOpen(true),
            ScreenCmd::Tab(RibbonTab::Tools),
            ScreenCmd::Press(RibbonTab::View),
            ScreenCmd::Bottom(tool("stats")),
            ScreenCmd::Card(false),
        ] {
            screen(&mut s, c);
            assert_eq!(s.screen.tools, ["stats"]);
        }
        // one behind closed: the one in front stays in front
        screen(&mut s, ScreenCmd::Bottom(tool("delays")));
        screen(&mut s, ScreenCmd::CloseTool("stats".into()));
        assert_eq!(
            (s.screen.tools.clone(), s.screen.bottom.clone()),
            (vec!["delays".to_string()], tool("delays"))
        );
        // its button again: back, at the end
        screen(&mut s, ScreenCmd::Bottom(tool("stats")));
        assert_eq!(s.screen.tools, ["delays", "stats"]);
        // a name that is no tool's opens no tab: a panel that drops from the band, a table that is always there,
        // what is chosen (a phone shows it among the lists)
        for n in ["capture", "summary", "channels", "list", "terminal-1", "detail"] {
            screen(&mut s, ScreenCmd::Bottom(tool(n)));
        }
        assert_eq!(s.screen.tools, ["delays", "stats"]);
        // as JSON, and a screen kept before there were tools in it
        let j = serde_json::to_string(&Command::Screen(ScreenCmd::CloseTool("stats".into()))).unwrap();
        assert_eq!(j, r#"{"Screen":{"CloseTool":"stats"}}"#);
        assert_eq!(
            serde_json::to_value(&s.screen).unwrap()["tools"],
            serde_json::json!(["delays", "stats"])
        );
        let old: Screen = serde_json::from_str(r#"{"tab":"view","bottom":"results"}"#).unwrap();
        assert!(old.tools.is_empty());
    }

    #[test]
    fn the_screen_s_state_is_changed_by_commands() {
        let mut s = Session::new();
        assert_eq!(s.screen, Screen::default());
        assert_eq!(s.screen.tab, RibbonTab::Capture);
        s.apply(Command::Screen(ScreenCmd::Tab(RibbonTab::View))).unwrap();
        s.apply(Command::Screen(ScreenCmd::Fold(true))).unwrap();
        s.apply(Command::Screen(ScreenCmd::BottomOpen(false))).unwrap();
        s.apply(Command::Screen(ScreenCmd::Bottom(Bottom::Tool("stats".into()))))
            .unwrap();
        assert_eq!(
            s.screen,
            Screen {
                tab: RibbonTab::View,
                folded: true,
                bottom: Bottom::Tool("stats".into()),
                bottom_open: true,
                tools: vec!["stats".into()],
                start_open: true,
                card: false
            }
        );
        // as JSON: the names a frontend of another language writes
        // a tab's name pressed: folded, the band unfolds at it; open, the one shown folds it, another is switched to
        let press = |s: &mut Session, t| s.apply(Command::Screen(ScreenCmd::Press(t))).unwrap();
        press(&mut s, RibbonTab::Analysis);
        assert_eq!((s.screen.tab, s.screen.folded), (RibbonTab::Analysis, false));
        press(&mut s, RibbonTab::Tools);
        assert_eq!((s.screen.tab, s.screen.folded), (RibbonTab::Tools, false));
        press(&mut s, RibbonTab::Tools);
        assert_eq!((s.screen.tab, s.screen.folded), (RibbonTab::Tools, true));
        press(&mut s, RibbonTab::Tools);
        assert_eq!((s.screen.tab, s.screen.folded), (RibbonTab::Tools, false));
        s.apply(Command::Screen(ScreenCmd::Fold(true))).unwrap();
        s.apply(Command::Screen(ScreenCmd::Show(RibbonTab::View))).unwrap();
        assert_eq!((s.screen.tab, s.screen.folded), (RibbonTab::View, false));
        let j = serde_json::to_string(&Command::Screen(ScreenCmd::Tab(RibbonTab::Analysis))).unwrap();
        assert_eq!(j, r#"{"Screen":{"Tab":"analysis"}}"#);
        // a screen kept by a version that had a "Channels" tab is read (a channel's settings are its card now)
        let old: Screen = serde_json::from_str(r#"{"tab":"channels","folded":false,"card":true}"#).unwrap();
        assert_eq!((old.tab, old.card), (RibbonTab::Capture, false));
        // the card of the channels chosen: opened and closed by a command, said in the state, not kept
        s.apply(Command::Screen(ScreenCmd::Card(true))).unwrap();
        assert!(s.screen.card);
        assert_eq!(serde_json::to_value(&s.screen).unwrap()["card"], true);
        s.apply(Command::Screen(ScreenCmd::Card(false))).unwrap();
        assert!(!s.screen.card);
        assert_eq!(
            serde_json::to_string(&Bottom::Tool("xy".into())).unwrap(),
            r#"{"tool":"xy"}"#
        );
    }
}
