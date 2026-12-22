//! The ribbon above the waveform, as every frontend shows it (docs/design.md §6): its tabs (Capture, Channels,
//! Analysis, Tools, View), each a band of groups with a caption, left to right in the order of the work, each group
//! a few items. An item is a command (by its id), a panel that opens (below from its group, or among the lists
//! under the waveform), or a field a frontend draws by what it is ([`Field`]): the values of the fields are the
//! session's own (`quick`, `chantable`, the layout), so the band, a lane's label and the tables below edit one
//! thing. A group that does not fit folds to a button of its caption and its value now ([`Group::value`]).
//!
//! The screen's state that is not a frontend's private matter is here too ([`Screen`], `Session::screen`): the tab
//! shown, the band folded, which of the lists below is in front and whether they are folded. The tab a selection
//! marks ([`Session::ribbon_marked`]) is worked out, not kept: choosing a lane marks "Channels" and does not switch
//! to it.

use crate::Session;
use crate::command::info;
use crate::detail::Subject;
use crate::text::tr;
use serde::{Deserialize, Serialize};

/// A tab of the ribbon.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RibbonTab {
    #[default]
    Capture,
    Channels,
    Analysis,
    Tools,
    View,
}

impl RibbonTab {
    pub const ALL: [RibbonTab; 5] = [
        RibbonTab::Capture,
        RibbonTab::Channels,
        RibbonTab::Analysis,
        RibbonTab::Tools,
        RibbonTab::View,
    ];
    pub fn text_key(self) -> &'static str {
        match self {
            RibbonTab::Capture => "rb.capture",
            RibbonTab::Channels => "rb.channels",
            RibbonTab::Analysis => "rb.analysis",
            RibbonTab::Tools => "rb.tools",
            RibbonTab::View => "rb.view",
        }
    }
    /// Its name in ids and the automation API ("capture").
    pub fn id(self) -> &'static str {
        match self {
            RibbonTab::Capture => "capture",
            RibbonTab::Channels => "channels",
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
    pub fn text_key(&self) -> &'static str {
        match self {
            Bottom::Results => "bottom.list",
            Bottom::Channels => "rb.channels",
            Bottom::Buses => "bt.title",
            Bottom::Text => "bt.text",
            Bottom::Tool(_) => "rb.tools",
        }
    }
}

/// What the screen shows, beyond the recording and how it is looked at.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Screen {
    pub tab: RibbonTab,
    /// the band folded away (a tab pressed drops it for the moment: that is the frontend's)
    pub folded: bool,
    pub bottom: Bottom,
    /// the lists below shown (false: folded to their head)
    pub bottom_open: bool,
}

impl Default for Screen {
    fn default() -> Self {
        Screen {
            tab: RibbonTab::Capture,
            folded: false,
            bottom: Bottom::Results,
            bottom_open: true,
        }
    }
}

/// A change of the screen (`Command::Screen`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScreenCmd {
    Tab(RibbonTab),
    Fold(bool),
    /// one of the lists below brought to the front (and unfolded)
    Bottom(Bottom),
    BottomOpen(bool),
}

impl Screen {
    pub fn apply(&mut self, c: ScreenCmd) {
        match c {
            ScreenCmd::Tab(t) => self.tab = t,
            ScreenCmd::Fold(f) => self.folded = f,
            ScreenCmd::Bottom(b) => {
                self.bottom = b;
                self.bottom_open = true;
            }
            ScreenCmd::BottomOpen(o) => self.bottom_open = o,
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
    // the channels chosen (`Session::chan_table`'s bulk row)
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
    /// a command's or a panel's name; a field's caption (empty: it has none of its own)
    pub label: String,
    pub enabled: bool,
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
    pub items: Vec<Item>,
}

/// A tab and its band.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Band {
    pub tab: RibbonTab,
    pub name: String,
    /// what is chosen belongs to this tab (a lane: "Channels"), in a few words ("D1", "3"); None: not marked
    pub mark: Option<String>,
    pub groups: Vec<Group>,
}

/// The static shape of a group: id, caption's key, items.
type Shape = (&'static str, &'static str, &'static [Entry]);

/// An item's shape: a command, a panel (name, its text key, place), or a field (its caption's key, or "").
#[derive(Clone, Copy)]
enum Entry {
    C(&'static str),
    P(&'static str, &'static str, PanelPlace),
    F(Field, &'static str),
}

use Entry::{C, F, P};
use PanelPlace::{Below, Drop, Settings};

const CAPTURE: &[Shape] = &[
    ("device", "quick.device", &[F(Field::Device, "")]),
    ("lines", "rb.lines", &[F(Field::Lines, "")]),
    ("how", "quick.how", &[F(Field::How, "")]),
    ("trigger", "quick.trigger", &[F(Field::Trigger, "")]),
    ("optional", "rb.optional", &[F(Field::Optional, "")]),
    (
        "more",
        "rb.more",
        &[P("capture", "quick.more", Drop), P("auto", "panel.auto", Drop)],
    ),
    ("go", "rb.go", &[F(Field::Go, ""), C("capture.repeat")]),
];

const CHANNELS: &[Shape] = &[
    ("target", "rb.target", &[F(Field::Target, "")]),
    (
        "basic",
        "rb.basic",
        &[
            F(Field::Name, "detail.name"),
            F(Field::Color, "detail.colour"),
            F(Field::Shown, "ui.shown"),
        ],
    ),
    (
        "arrange",
        "rb.arrange",
        &[
            F(Field::Height, "ui.height"),
            F(Field::Group, "ui.group"),
            F(Field::Order, "rb.order"),
        ],
    ),
    ("role", "rb.role", &[F(Field::Role, "")]),
    (
        "capture",
        "rb.next_capture",
        &[
            F(Field::Use, "ct.use"),
            F(Field::Threshold, "ct.threshold"),
            F(Field::TrigMark, "quick.trigger"),
        ],
    ),
    ("filter", "rb.filter", &[F(Field::Glitch, "ui.glitch")]),
    ("analog", "rb.analog", &[F(Field::Analog, "")]),
    (
        "tools",
        "rb.with_these",
        &[
            P("stats", "panel.stats", Below),
            P("periods", "panel.periods", Below),
            P("delays", "panel.delays", Below),
            P("pattern", "panel.pattern", Below),
        ],
    ),
];

const ANALYSIS: &[Shape] = &[
    (
        "results",
        "results.title",
        &[F(Field::Headline, ""), P("summary", "rb.all_results", Drop)],
    ),
    (
        "buses",
        "rb.buses",
        &[
            P("decode", "rl.add_bus", Drop),
            C("analysis.run"),
            C("analysis.range"),
            C("analysis.manual"),
        ],
    ),
    (
        "reading",
        "rb.reading",
        &[
            P("analysis", "panel.analysis_settings", Settings),
            P("drafts", "panel.drafts", Below),
            C("analysis.use_for_capture"),
        ],
    ),
    (
        "judged",
        "rb.judged",
        &[P("run", "panel.run", Below), P("claims", "rb.reference", Below)],
    ),
    (
        "recording",
        "detail.recording",
        &[P("info", "panel.info", Drop), C("analysis.export")],
    ),
];

const TOOLS: &[Shape] = &[
    (
        "measure",
        "side.measure",
        &[
            P("stats", "panel.stats", Below),
            P("periods", "panel.periods", Below),
            P("delays", "panel.delays", Below),
        ],
    ),
    (
        "analog",
        "tools.analog",
        &[
            P("spectrum", "panel.spectrum", Below),
            P("xy", "panel.xy", Below),
            P("persist", "panel.persist", Below),
        ],
    ),
    ("compare", "panel.compare", &[P("compare", "rb.compare_with", Drop)]),
    (
        "find",
        "side.find",
        &[
            P("search", "panel.search", Drop),
            P("pattern", "panel.pattern", Below),
            P("markers", "panel.markers", Drop),
            F(Field::GoTo, "menu.goto"),
        ],
    ),
    (
        "marks",
        "menu.marks",
        &[C("marker.add"), C("callout.add"), C("cursor.a"), C("cursor.b")],
    ),
    ("auto", "panel.auto", &[P("auto", "rb.rules", Drop)]),
];

const VIEW: &[Shape] = &[
    (
        "zoom",
        "menu.zoom",
        &[
            C("view.fit"),
            C("view.zoom_in"),
            C("view.zoom_out"),
            C("view.back"),
            C("view.autoset"),
        ],
    ),
    ("time", "menu.time_base", &[F(Field::TimeBase, "")]),
    (
        "values",
        "channels.values",
        &[
            F(Field::Radix, "ui.radix"),
            F(Field::AnnLayers, "ui.ann_layers"),
            F(Field::CsvEvery, "ui.csv_every"),
        ],
    ),
    ("lanes", "rb.lanes", &[F(Field::LaneScale, "")]),
    ("bands", "bands.title", &[F(Field::Bands, "")]),
    (
        "add",
        "menu.add",
        &[C("view.add"), C("list.add"), C("terminal.add"), C("list.detach")],
    ),
    ("arrange", "menu.arrange", &[F(Field::Arrangement, "")]),
];

fn shapes(tab: RibbonTab) -> &'static [Shape] {
    match tab {
        RibbonTab::Capture => CAPTURE,
        RibbonTab::Channels => CHANNELS,
        RibbonTab::Analysis => ANALYSIS,
        RibbonTab::Tools => TOOLS,
        RibbonTab::View => VIEW,
    }
}

impl Session {
    /// The tab what is chosen belongs to, and the mark it gets there: a channel chosen, or several picked, mark
    /// "Channels" ("D1", "3"). The tab shown does not change by it.
    pub fn ribbon_marked(&self) -> Option<(RibbonTab, String)> {
        let targets = self.chan_targets();
        match targets.len() {
            0 => None,
            1 => Some((RibbonTab::Channels, self.layout.shown_name(&targets[0]).to_string())),
            n => Some((RibbonTab::Channels, n.to_string())),
        }
    }

    /// The channels the "Channels" tab is about: those picked (`Session::picked`) when there are several, else the
    /// one chosen (`Session::subject`), else the one picked.
    pub fn chan_targets(&self) -> Vec<String> {
        if self.picked.len() > 1 {
            return self.picked.clone();
        }
        match self.subject() {
            Subject::Channel(k) => vec![k],
            _ => self.picked.clone(),
        }
    }

    /// One tab's band as it stands now.
    pub fn band(&self, tab: RibbonTab) -> Band {
        let lang = self.lang;
        let t = |k: &'static str| tr(k, lang).to_string();
        let has_doc = self.doc.is_some();
        let analog = self.doc.as_ref().is_some_and(|d| !d.analog.is_empty());
        let targets = self.chan_targets();
        let analog_target = targets.iter().any(|k| self.layout.style(k).is_some_and(|c| c.analog));
        let quick = (tab == RibbonTab::Capture).then(|| self.quick());
        let quick_value = |i: usize| quick.as_ref().and_then(|q| q.get(i)).map(|q| q.value.clone());
        let mut groups = vec![];
        for (id, caption, entries) in shapes(tab) {
            // a group that has nothing to say here is left out
            let there = match (tab, *id) {
                (RibbonTab::Channels, "analog") => analog_target,
                (RibbonTab::Tools, "analog") => analog,
                _ => true,
            };
            if !there {
                continue;
            }
            let on_target = tab == RibbonTab::Channels && *id != "target";
            let items = entries
                .iter()
                .map(|e| match *e {
                    C(cmd) => Item {
                        kind: ItemKind::Command(cmd),
                        label: info(cmd).map(|c| c.label(lang)).unwrap_or(cmd).to_string(),
                        enabled: match cmd {
                            "analysis.range" => self.selection.is_some(),
                            "capture.repeat" => self.capture.last.is_some() && !self.capture.capturing(),
                            c if c.starts_with("view.") || c.starts_with("analysis.") => has_doc,
                            c if c.starts_with("marker.") || c.starts_with("callout.") || c.starts_with("cursor.") => {
                                has_doc
                            }
                            _ => true,
                        },
                    },
                    P(name, key, place) => Item {
                        kind: ItemKind::Panel { name, place },
                        label: t(key),
                        enabled: match (name, place) {
                            (_, Settings) | ("capture" | "auto" | "compare" | "drafts", _) => true,
                            _ => has_doc && (!on_target || !targets.is_empty()),
                        },
                    },
                    F(f, key) => Item {
                        kind: ItemKind::Field(f),
                        label: if key.is_empty() { String::new() } else { t(key) },
                        enabled: match tab {
                            RibbonTab::Capture | RibbonTab::Analysis => true,
                            RibbonTab::Channels => f == Field::Target || !targets.is_empty(),
                            RibbonTab::Tools | RibbonTab::View => has_doc || f == Field::Arrangement,
                        },
                    },
                })
                .collect();
            let value = match (tab, *id) {
                (RibbonTab::Capture, "device") => quick_value(0),
                (RibbonTab::Capture, "lines") => quick_value(1),
                (RibbonTab::Capture, "how") => quick_value(2),
                (RibbonTab::Capture, "trigger") => quick_value(3),
                (RibbonTab::Channels, "target") => Some(self.chan_target_text()),
                (RibbonTab::View, "values") => Some(t(self.layout.radix.text_key())),
                _ => None,
            };
            groups.push(Group {
                id,
                caption: t(caption),
                value: value.unwrap_or_default(),
                items,
            });
        }
        Band {
            tab,
            name: t(tab.text_key()),
            mark: self.ribbon_marked().filter(|(m, _)| *m == tab).map(|(_, text)| text),
            groups,
        }
    }

    /// Every tab's band, in order.
    pub fn ribbon(&self) -> Vec<Band> {
        RibbonTab::ALL.into_iter().map(|t| self.band(t)).collect()
    }

    /// The channels the "Channels" tab is about, in words: "D1", "D3 D4 D6", "12 channels", or that none is chosen.
    pub fn chan_target_text(&self) -> String {
        let targets = self.chan_targets();
        match targets.len() {
            0 => tr("rb.no_target", self.lang).to_string(),
            1..=4 => targets
                .iter()
                .map(|k| self.layout.shown_name(k))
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
                for g in &b.groups {
                    assert!(
                        !g.caption.contains('.') || g.caption.contains(' '),
                        "{}: {}",
                        g.id,
                        g.caption
                    );
                    for i in &g.items {
                        if let ItemKind::Command(id) = i.kind {
                            assert!(info(id).is_some(), "{id}");
                            assert!(id == "analysis.range" || s.command_for(id).is_some(), "{id}");
                        }
                        if !matches!(i.kind, ItemKind::Field(_)) {
                            assert!(!i.label.is_empty());
                        }
                    }
                }
            }
        }
        // a group's id is said once in its band
        for t in RibbonTab::ALL {
            let ids: Vec<_> = shapes(t).iter().map(|g| g.0).collect();
            let mut d = ids.clone();
            d.sort();
            d.dedup();
            assert_eq!(d.len(), ids.len(), "{t:?}");
        }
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
                bottom_open: true
            }
        );
        // as JSON: the names a frontend of another language writes
        let j = serde_json::to_string(&Command::Screen(ScreenCmd::Tab(RibbonTab::Channels))).unwrap();
        assert_eq!(j, r#"{"Screen":{"Tab":"channels"}}"#);
        assert_eq!(
            serde_json::to_string(&Bottom::Tool("xy".into())).unwrap(),
            r#"{"tool":"xy"}"#
        );
    }
}
