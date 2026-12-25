//! What each field of the ribbon's bands ([`crate::ribbon::Field`]) shows and offers, as every frontend draws it:
//! its value now in words, what is said under it, the alternatives to choose from, the buttons, the boxes ticked
//! and the texts typed, each with the command it sends. A frontend draws these by what they are (a list, a row of
//! buttons, a box) and decides nothing of its own: which alternatives there are, which is set, what a press does
//! and what is greyed are the same on the desktop and on the web.
//!
//! Nothing is kept here: a model reads the session (`quick`, `chan_table`, the layout) when it is asked for.

use crate::Session;
use crate::bands::BandKind;
use crate::capture::{CaptureCmd, TrigMark};
use crate::chantable::{Bulk, ChanEdit, ChanTable};
use crate::command::{Command, info};
use crate::detail::Subject;
use crate::layout::{PALETTE, Radix};
use crate::plan::fill;
use crate::quick::{Quick, QuickKind};
use crate::ribbon::Field;
use crate::summary::Level;
use crate::text::tr;
use crate::time::TimeBase;
use serde::Serialize;

/// What a press does.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Act {
    /// these commands, in turn
    Cmds(Vec<Command>),
    /// a command by its id (`Session::command_for`)
    Id(&'static str),
    /// a panel opened, by its name ("decode")
    Panel(&'static str),
    /// the frontend's own: "capture" (start with what is set, or show the settings: `Session::quick_ready`),
    /// "optional" (the capture's every setting with its optional part unfolded), "lines" (the grid of the
    /// device's lines), "arrange:NAME", "keep_layout", "reset_layout", "fixed" (the arrangement fixed or free)
    Ui(String),
}

/// An alternative of a list, or a button.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Choice {
    pub label: String,
    /// under it, dimmer
    pub detail: String,
    /// said when the pointer rests on it, and read out with it (empty: the label is enough)
    pub tip: String,
    /// it is what is set
    pub on: bool,
    pub enabled: bool,
    pub act: Act,
}

impl Choice {
    fn new(label: impl Into<String>, on: bool, act: Act) -> Choice {
        Choice {
            label: label.into(),
            detail: String::new(),
            tip: String::new(),
            on,
            enabled: true,
            act,
        }
    }
    fn cmd(label: impl Into<String>, on: bool, c: Command) -> Choice {
        Choice::new(label, on, Act::Cmds(vec![c]))
    }
    fn tip(mut self, tip: impl Into<String>) -> Choice {
        self.tip = tip.into();
        self
    }
    fn can(mut self, enabled: bool) -> Choice {
        self.enabled = enabled;
        self
    }
}

/// A box ticked: what each state sends.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Check {
    pub label: String,
    /// None: the rows differ
    pub on: Option<bool>,
    pub enabled: bool,
    pub set: Command,
    pub unset: Command,
}

/// A text typed, sent when the field is left (`Session::typed_command`).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Typed {
    /// what it edits ("Name", "Glitch", "Range", "Height", "CsvEvery", "AnnLayers", "Color"): `typed_command`'s
    pub edit: &'static str,
    pub label: String,
    /// None: the rows differ (said in its place)
    pub value: Option<String>,
    /// shown while it is empty: an example of what is typed
    pub hint: String,
    pub enabled: bool,
    /// a number between these, and what stands after it ("px")
    pub number: Option<(f32, f32)>,
    pub suffix: &'static str,
}

/// A name with its colour ("#rrggbb"; empty: the text's).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Named {
    pub name: String,
    pub color: String,
}

/// How the alternatives are meant: one of a list that opens, or all side by side.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Shape {
    /// nothing to choose from (a text, buttons, boxes)
    #[default]
    Plain,
    /// a list that opens, the one set shown
    List,
    /// a few, side by side, the one set marked
    Radio,
    /// a list of actions that opens under the field's name
    Menu,
    /// colours to press (each choice's label is its "#rrggbb")
    Swatches,
}

/// A row of choices of one thing (`FieldModel::rows`).
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Rowed {
    pub name: String,
    pub choices: Vec<Choice>,
}

/// A field as it stands.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct FieldModel {
    pub field: Field,
    pub enabled: bool,
    /// why it is not enabled, where the field itself knows (no device is open): said under the pointer, not
    /// written under every field (docs/design.md §6). Empty: nothing to say
    pub why: String,
    pub shape: Shape,
    /// what it is set to now (None: nothing to say, or the rows differ)
    pub value: Option<String>,
    /// how the value reads (a headline's, a device's state)
    pub level: Option<Level>,
    /// the channels it is about, each in its colour
    pub names: Vec<Named>,
    /// what stands out (something given that will be used again)
    pub alert: Option<String>,
    /// said under it, dimmer
    pub notes: Vec<String>,
    pub choices: Vec<Choice>,
    /// the choices of each thing of many, a row each (the trigger's: a line and the conditions it can be given)
    pub rows: Vec<Rowed>,
    /// buttons beside or under it
    pub actions: Vec<Choice>,
    pub checks: Vec<Check>,
    pub typed: Vec<Typed>,
}

impl FieldModel {
    fn new(field: Field) -> FieldModel {
        FieldModel {
            field,
            enabled: true,
            why: String::new(),
            shape: Shape::Plain,
            value: None,
            level: None,
            names: vec![],
            alert: None,
            notes: vec![],
            choices: vec![],
            rows: vec![],
            actions: vec![],
            checks: vec![],
            typed: vec![],
        }
    }
}

/// The commands "Go to" offers, in order.
pub const GOTO: [&str; 12] = [
    "view.time",
    "error.next",
    "error.prev",
    "marker.next",
    "marker.prev",
    "pattern.next",
    "pattern.prev",
    "run.next_ng",
    "run.prev_ng",
    "stats.next_fail",
    "stats.prev_fail",
    "periods.next_outlier",
];

/// What "More" of the View tab's *Range* group offers, in the order of what is wanted: keep the range, look at it
/// beside, cut the rest.
pub const RANGE_MORE: [&str; 3] = ["export.range", "range.open_tab", "range.crop"];

/// The arrangements of the app's own: their names in `Act::Ui("arrange:NAME")` and their text keys.
pub const ARRANGEMENTS: [(&str, &str); 3] = [
    ("standard", "layout.standard"),
    ("list", "arrange.list"),
    ("two", "layout.two"),
];

/// The width under which pulses are hidden when the box is ticked without one typed.
pub const GLITCH_DEFAULT: &str = "50ns";

/// What the models of a band share, worked out once for all its fields.
pub struct FieldCx {
    pub quick: Vec<Quick>,
    pub table: Option<ChanTable>,
    pub bulk: Option<Bulk>,
}

fn edit(e: ChanEdit) -> Command {
    Command::EditChannels { keys: vec![], edit: e }
}

impl Session {
    /// What a band's fields share (the capture's settings are worked out only for the band that shows them).
    pub fn field_cx(&self, tab: crate::ribbon::RibbonTab) -> FieldCx {
        use crate::ribbon::RibbonTab;
        FieldCx {
            quick: if tab == RibbonTab::Capture {
                self.quick()
            } else {
                vec![]
            },
            table: None,
            bulk: None,
        }
    }

    /// What the fields of the card of the channels chosen share (`chancard`): the channels' table and the bulk row
    /// of those chosen.
    pub fn card_cx(&self) -> FieldCx {
        FieldCx {
            quick: vec![],
            table: Some(self.chan_table()),
            bulk: self.chan_bulk(),
        }
    }

    /// The first key of a command ("F5"; empty: none bound).
    pub fn key_text(&self, id: &str) -> String {
        self.keymap
            .keys_of(id)
            .first()
            .map(|k| k.to_string())
            .unwrap_or_default()
    }

    /// A command's name in the session's language.
    fn cmd_label(&self, id: &'static str) -> String {
        info(id).map(|c| c.label(self.lang)).unwrap_or(id).to_string()
    }

    fn by_id(&self, id: &'static str, on: bool) -> Choice {
        Choice::new(self.cmd_label(id), on, Act::Id(id)).tip(self.key_text(id))
    }

    /// The command a text typed into a field sends (`Typed::edit`); None: nothing to send (not a number where
    /// one is wanted).
    pub fn typed_command(&self, edit_of: &str, text: &str) -> Option<Command> {
        let s = text.to_string();
        Some(match edit_of {
            "Name" => edit(ChanEdit::Name(s)),
            "Glitch" => edit(ChanEdit::Glitch(s)),
            "Range" => edit(ChanEdit::Range(s)),
            "Probe" => edit(ChanEdit::Probe(s)),
            "Offset" => edit(ChanEdit::Offset(s)),
            "Unit" => edit(ChanEdit::Unit(s)),
            "Digitise" => edit(ChanEdit::Digitise(s)),
            "Height" => edit(ChanEdit::Height(text.trim().parse::<f32>().ok()?.clamp(8.0, 600.0))),
            "Color" => edit(ChanEdit::Color(crate::layout::Rgba::from_hex(text.trim())?)),
            // (typed as it is shown: "1.5", "×1.5", "1.5 ×")
            "LaneScale" => Command::SetLaneScale {
                scale: Some(
                    text.trim()
                        .trim_matches(|c: char| c == '×' || c == 'x' || c.is_whitespace())
                        .parse::<f32>()
                        .ok()
                        .filter(|k| k.is_finite() && *k > 0.0)?,
                ),
            },
            "CsvEvery" => Command::SetCsvEvery { every: s },
            "AnnLayers" => Command::SetAnnLayers(text.trim().parse::<usize>().ok()?.min(8)),
            _ => return None,
        })
    }

    /// One field's model.
    pub fn field_model(&self, f: Field, cx: &FieldCx) -> FieldModel {
        let lang = self.lang;
        let t = |k: &'static str| tr(k, lang).to_string();
        let mut m = FieldModel::new(f);
        let capturing = self.capture.capturing();
        let quick = |k: QuickKind| cx.quick.iter().find(|q| q.kind == k);
        let from_quick = |m: &mut FieldModel, q: &Quick, shape: Shape| {
            m.shape = shape;
            m.enabled = q.enabled && !capturing;
            m.value = Some(q.value.clone());
            m.choices = q
                .choices
                .iter()
                .map(|c| {
                    let mut cmds = vec![Command::Capture(c.cmd.clone())];
                    if q.kind == QuickKind::Device {
                        // its settings are on the band now: F5 starts
                        cmds.push(Command::Capture(CaptureCmd::Shown));
                    }
                    Choice {
                        label: c.label.clone(),
                        detail: c.detail.clone(),
                        tip: String::new(),
                        on: c.on,
                        enabled: true,
                        act: Act::Cmds(cmds),
                    }
                })
                .collect();
            m.rows = q
                .rows
                .iter()
                .map(|r| Rowed {
                    name: r.name.clone(),
                    choices: r
                        .choices
                        .iter()
                        .map(|c| {
                            Choice::cmd(c.label.clone(), c.on, Command::Capture(c.cmd.clone())).tip(c.detail.clone())
                        })
                        .collect(),
                })
                .collect();
        };
        // a setting that waits for a device to be open: the reason, which its field says under the pointer
        let open_first = t("cap.open_first");
        let no_device =
            |q: &Quick| (!q.enabled && q.note.as_deref() == Some(open_first.as_str())).then(|| open_first.clone());
        let b = cx.bulk.as_ref();
        let typed = |edit: &'static str, label: String, value: Option<&str>, hint: &str, enabled: bool| Typed {
            edit,
            label,
            value: value.map(str::to_string),
            hint: hint.to_string(),
            enabled,
            number: None,
            suffix: "",
        };
        match f {
            // ---- capture
            Field::Device => {
                let Some(q) = quick(QuickKind::Device) else { return m };
                from_quick(&mut m, q, Shape::List);
                let rows = crate::start::device_rows(self);
                let row = rows.iter().find(|d| d.chosen);
                let open = row.is_some_and(|d| d.open);
                m.level = Some(if open { Level::Ok } else { Level::Dim });
                // (that no device is open is said here, once: the fields beside it say it under the pointer only)
                m.notes.push(match row {
                    Some(d) if !d.detail.is_empty() => d.detail.clone(),
                    Some(_) if open => t("rb.connected"),
                    Some(_) => t("rb.device_first"),
                    None => q.note.clone().unwrap_or_else(|| t("rb.device_first")),
                });
                m.actions
                    .push(Choice::cmd(t("rb.rescan"), false, Command::Capture(CaptureCmd::Refresh)).can(!capturing));
            }
            Field::Lines => {
                let Some(q) = quick(QuickKind::Channels) else { return m };
                from_quick(&mut m, q, Shape::Radio);
                match no_device(q) {
                    Some(why) => m.why = why,
                    None => m.notes.extend(q.note.clone()),
                }
                let can = m.enabled;
                m.actions.push(
                    Choice::new(format!("{} {}", t("rb.lines"), q.value), false, Act::Ui("lines".into()))
                        .tip(format!("{} {}", q.name, q.value))
                        .can(can),
                );
            }
            Field::How => {
                let Some(q) = quick(QuickKind::How) else { return m };
                // (a list: the ways side by side, each with what it is for, took the room of two groups)
                from_quick(&mut m, q, Shape::List);
                match no_device(q) {
                    Some(why) => m.why = why,
                    // (with no way to choose from: why, where its value does not say it already)
                    None if q.choices.is_empty() => m.notes.extend(q.note.clone().filter(|n| *n != q.value)),
                    None => {}
                }
            }
            Field::Trigger => {
                let Some(q) = quick(QuickKind::Trigger) else { return m };
                from_quick(&mut m, q, Shape::List);
                match no_device(q) {
                    Some(why) => m.why = why,
                    None => m.notes.push(match q.note.as_ref().filter(|_| !q.enabled) {
                        Some(n) => n.clone(),
                        None => t("rb.trigger_hint"),
                    }),
                }
            }
            Field::Optional => {
                let given = crate::plan::given(&self.capture.settings, lang);
                match &given {
                    Some(g) => m.alert = Some(g.clone()),
                    None => m.notes.push(t("rb.find_auto")),
                }
                m.actions
                    .push(Choice::new(t("rb.optional_open"), false, Act::Ui("optional".into())));
                if given.is_some() {
                    m.actions.push(Choice::cmd(
                        t("cap.forget"),
                        false,
                        Command::Capture(CaptureCmd::Forget),
                    ));
                }
            }
            Field::Go => {
                let c = if capturing {
                    Choice::cmd(
                        format!("■ {}", t("quick.stop")),
                        true,
                        Command::Capture(CaptureCmd::Stop),
                    )
                    .tip(self.key_text("capture.stop"))
                } else {
                    // greyed until a capture can start, why said under it and under the pointer
                    let blocked = self.capture_blocked();
                    m.enabled = blocked.is_none();
                    if let Some(b) = blocked {
                        m.why = b.text.clone();
                        m.notes.push(b.text);
                    }
                    Choice::new(format!("● {}", t("quick.capture")), false, Act::Ui("capture".into()))
                        .tip(self.key_text("capture.start"))
                        .can(m.enabled)
                };
                m.value = Some(t(if capturing { "quick.stop" } else { "quick.capture" }));
                m.actions.push(c);
            }
            // ---- the channels chosen
            Field::Target => {
                let targets = self.chan_targets();
                m.names = targets
                    .iter()
                    .take(4)
                    .map(|k| Named {
                        name: self.layout.shown_name(k).to_string(),
                        color: self.layout.style(k).map(|c| c.color.hex()).unwrap_or_default(),
                    })
                    .collect();
                if targets.len() > 4 {
                    m.names.push(Named {
                        name: format!("+{}", targets.len() - 4),
                        color: String::new(),
                    });
                }
                m.value = Some(self.chan_target_text());
                m.notes.push(match (targets.len(), b) {
                    (0, _) => t("rb.no_target_hint"),
                    (1, Some(b)) => b.role.clone().unwrap_or_default(),
                    (n, _) => fill(tr("rb.n_same", lang), &[("n", n.to_string())]),
                });
                // the channel before and after, in the lanes' order
                for (glyph, key, forward) in [("◀", "rb.prev", false), ("▶", "rb.next", true)] {
                    let to = cx.table.as_ref().and_then(|t| t.step_from(&targets, forward));
                    let act = match to {
                        Some(k) => Act::Cmds(vec![Command::PickChannels {
                            keys: vec![k.to_string()],
                        }]),
                        None => Act::Cmds(vec![]),
                    };
                    m.actions
                        .push(Choice::new(glyph, false, act).tip(t(key)).can(to.is_some()));
                }
                m.actions.push(
                    Choice::new(
                        t("rb.unchoose"),
                        false,
                        Act::Cmds(vec![
                            Command::PickChannels { keys: vec![] },
                            Command::Choose(Subject::Recording),
                        ]),
                    )
                    .can(!targets.is_empty()),
                );
            }
            Field::Name => {
                let Some(b) = b else { return m };
                if b.n == 1 {
                    m.typed
                        .push(typed("Name", t("detail.name"), b.named.as_deref(), &b.keys[0], true));
                } else {
                    m.notes.push(t("rb.each_name"));
                }
            }
            Field::Color => {
                let Some(b) = b else { return m };
                m.shape = Shape::Swatches;
                m.value = b.color.map(|c| c.hex());
                m.choices = PALETTE
                    .iter()
                    .take(8)
                    .map(|c| Choice::cmd(c.hex(), b.color == Some(*c), edit(ChanEdit::Color(*c))))
                    .collect();
                if let Some(c) = b.color {
                    let hex = c.hex();
                    m.typed
                        .push(typed("Color", t("detail.colour"), Some(&hex), "#rrggbb", true));
                }
            }
            Field::Shown => {
                let Some(b) = b else { return m };
                m.checks.push(Check {
                    label: t("ui.shown"),
                    on: b.shown,
                    enabled: true,
                    set: edit(ChanEdit::Shown(true)),
                    unset: edit(ChanEdit::Shown(false)),
                });
            }
            Field::Height => {
                let Some(b) = b else { return m };
                let h = format!("{}", b.height.unwrap_or(crate::layout::DIGITAL_H).round());
                let mut ty = typed(
                    "Height",
                    t("ui.height"),
                    b.height.is_some().then_some(h.as_str()),
                    &h,
                    b.look,
                );
                ty.number = Some((8.0, 600.0));
                ty.suffix = "px";
                m.typed.push(ty);
            }
            Field::Group => {
                let Some(b) = b else { return m };
                m.shape = Shape::List;
                let now = b.group.as_deref();
                m.value = Some(match now {
                    None => t("rb.mixed"),
                    Some("") => t("rb.no_group"),
                    Some(g) => g.to_string(),
                });
                m.choices.push(Choice::cmd(
                    t("rb.no_group"),
                    now == Some(""),
                    edit(ChanEdit::Group(None)),
                ));
                let names: Vec<&String> = self.layout.groups.iter().map(|g| &g.name).collect();
                for n in &names {
                    m.choices.push(Choice::cmd(
                        n.as_str(),
                        now == Some(n.as_str()),
                        edit(ChanEdit::Group(Some((*n).clone()))),
                    ));
                }
                let new = format!("{} {}", t("ui.group"), names.len() + 1);
                m.choices
                    .push(Choice::cmd(t("rb.new_group"), false, edit(ChanEdit::Group(Some(new)))));
            }
            Field::Order => {
                let Some(b) = b else { return m };
                for (up, glyph, key) in [(true, "↑", "rb.up"), (false, "↓", "rb.down")] {
                    m.actions.push(
                        Choice::cmd(
                            glyph,
                            false,
                            Command::MoveChannels {
                                keys: b.keys.clone(),
                                up,
                            },
                        )
                        .tip(t(key))
                        .can(b.look),
                    );
                }
            }
            Field::Role => {
                let (Some(b), Some(table)) = (b, &cx.table) else {
                    return m;
                };
                let row = table.rows.iter().find(|r| b.keys.contains(&r.key));
                m.value = Some(match (b.n, row) {
                    (1, Some(r)) if r.role.is_empty() => t("rb.role_none"),
                    (1, Some(r)) => fill(
                        tr(if r.hinted { "rb.role_given" } else { "rb.role_found" }, lang),
                        &[("role", r.role.clone())],
                    ),
                    _ => match &b.role {
                        Some(r) if !r.is_empty() => r.clone(),
                        _ => t("rb.role_each"),
                    },
                });
                let key = if b.n == 1 { "rb.add_bus_here" } else { "rb.read_as_bus" };
                m.actions
                    .push(Choice::new(t(key), false, Act::Panel("decode")).can(b.look));
                // the reading that is not it refused: read again without it
                if let Some(c) = row
                    .filter(|_| b.n == 1)
                    .and_then(|r| r.claims.first())
                    .and_then(|i| self.analysis()?.claims.get(*i))
                {
                    m.actions.push(
                        Choice::cmd(
                            t("detail.not_this"),
                            false,
                            Command::AddHint(crate::hints::Hint::not_claim(c)),
                        )
                        .tip(t("ui.not_this_tip")),
                    );
                }
                if b.n > 1 {
                    let mut lines = b.keys.clone();
                    lines.sort();
                    m.actions.push(
                        Choice::cmd(
                            t("ui.one_bus"),
                            false,
                            Command::AddHint(crate::hints::Hint::Group { lines }),
                        )
                        .tip(t("ui.one_bus_tip"))
                        .can(b.look),
                    );
                }
                m.notes.push(t("rb.role_fix_hint"));
            }
            Field::Use => {
                let Some(b) = b else { return m };
                m.checks.push(Check {
                    label: t("ct.use"),
                    on: b.used,
                    enabled: b.lines && !capturing,
                    set: edit(ChanEdit::Use(true)),
                    unset: edit(ChanEdit::Use(false)),
                });
            }
            Field::Threshold => {
                m.value = cx.table.as_ref().map(|t| t.threshold.clone());
            }
            Field::TrigMark => {
                let (Some(b), Some(table)) = (b, &cx.table) else {
                    return m;
                };
                if table.marks.is_empty() {
                    m.notes.push(t("trig.no_device"));
                    return m;
                }
                m.shape = Shape::Radio;
                m.enabled = b.lines && !capturing;
                let line = b.keys[0].clone();
                m.choices = table
                    .marks
                    .iter()
                    .map(|mark| {
                        let label = if *mark == TrigMark::None {
                            t("trig.none_short")
                        } else {
                            mark.glyph().to_string()
                        };
                        let mut c = Choice::cmd(
                            label,
                            b.trigger == Some(*mark),
                            Command::EditChannels {
                                keys: vec![line.clone()],
                                edit: ChanEdit::Trigger(*mark),
                            },
                        )
                        .tip(fill(
                            tr("trig.mark", lang),
                            &[("line", line.clone()), ("mark", t(mark.text_key()))],
                        ));
                        c.detail = t(mark.text_key());
                        c
                    })
                    .collect();
            }
            Field::Glitch => {
                let Some(b) = b else { return m };
                let can = b.look && b.any_digital;
                m.enabled = can;
                m.checks.push(Check {
                    label: t("rb.hide_short"),
                    on: b.glitch.as_deref().map(|g| !g.is_empty()),
                    enabled: can,
                    set: edit(ChanEdit::Glitch(GLITCH_DEFAULT.into())),
                    unset: edit(ChanEdit::Glitch(String::new())),
                });
                m.typed
                    .push(typed("Glitch", t("ui.glitch"), b.glitch.as_deref(), "50 ns", can));
            }
            Field::Analog => {
                let Some(b) = b else { return m };
                for (edit_of, key, cur, hint) in [
                    ("Range", "ui.analog_range", &b.range, "0..3.3"),
                    ("Probe", "ui.analog_probe", &b.probe, "×1"),
                    ("Offset", "ui.analog_offset", &b.offset, "0"),
                    ("Unit", "ui.analog_unit", &b.unit, "V"),
                    ("Digitise", "ct.digitised", &b.digitised, "1.65"),
                ] {
                    m.typed.push(typed(edit_of, t(key), cur.as_deref(), hint, true));
                }
                m.actions.push(
                    Choice::new(
                        t("ui.analog_fit"),
                        false,
                        Act::Cmds(b.keys.iter().map(|k| Command::FitAnalog { key: k.clone() }).collect()),
                    )
                    .tip(t("ui.analog_fit_hint")),
                );
                // the digital line made of it at the threshold its samples ask for
                m.actions.push(
                    Choice::new(
                        t("ui.threshold_auto"),
                        false,
                        Act::Cmds(vec![Command::EditChannels {
                            keys: b.keys.clone(),
                            edit: ChanEdit::Digitise("auto".into()),
                        }]),
                    )
                    .tip(t("ui.threshold_auto_tip")),
                );
            }
            // ---- analysis
            Field::Headline => {
                let r = crate::results::Results::of(self);
                m.level = Some(r.level);
                m.value = Some(r.headline);
            }
            // ---- tools
            Field::GoTo => {
                m.shape = Shape::Menu;
                m.value = Some(t("menu.goto"));
                m.choices = GOTO.iter().map(|id| self.by_id(id, false)).collect();
            }
            // ---- view
            // each with what it does in a sentence, and why it cannot be used now (the core's `Session::band`
            // says both for a command of a band)
            Field::RangeMore => {
                m.shape = Shape::Menu;
                m.value = Some(t("rb.more"));
                m.choices = RANGE_MORE
                    .iter()
                    .map(|id| {
                        let it = self.item_of(
                            &crate::ribbon::Entry::C(id),
                            crate::ribbon::Scope::Tab(crate::ribbon::RibbonTab::View),
                        );
                        let mut c = Choice::new(it.label, false, Act::Id(id)).can(it.enabled);
                        c.tip = if it.why.is_empty() { it.tip } else { it.why };
                        c
                    })
                    .collect();
            }
            Field::TimeBase => {
                m.shape = Shape::List;
                let now = self.time_base;
                m.choices = [
                    ("time.start", now == TimeBase::Start),
                    ("time.shown", now == TimeBase::Shown),
                    ("time.trigger", now == TimeBase::Trigger),
                    ("time.marker", matches!(now, TimeBase::Marker(_))),
                    ("time.clock", now == TimeBase::Clock),
                    ("time.wall", now == TimeBase::Wall),
                ]
                .into_iter()
                .map(|(id, on)| self.by_id(id, on))
                .collect();
                m.value = Some(
                    m.choices
                        .iter()
                        .find(|c| c.on)
                        .map(|c| c.label.clone())
                        .unwrap_or_default(),
                );
            }
            Field::Radix => {
                m.shape = Shape::List;
                let now = self.layout.radix;
                m.value = Some(t(now.text_key()));
                m.choices = Radix::ALL
                    .into_iter()
                    .map(|r| Choice::cmd(t(r.text_key()), now == r, Command::SetRadix(r)))
                    .collect();
            }
            Field::AnnLayers => {
                let n = self.layout.ann_layers.to_string();
                let mut ty = typed("AnnLayers", t("ui.ann_layers"), Some(&n), &n, true);
                ty.number = Some((0.0, 8.0));
                m.typed.push(ty);
            }
            Field::CsvEvery => {
                let cur = self.csv_every.map(crate::time::fmt_time).unwrap_or_default();
                m.typed
                    .push(typed("CsvEvery", t("ui.csv_every"), Some(&cur), "1 ms", true));
            }
            // lower, the scale now (typed: set by hand), taller, and "Auto" shown pressed while the lanes are
            // fitted to the view's height: the field stays where it is and says the scale the fitting came to,
            // so nothing beside it moves when "Auto" is chosen (docs/design.md §6)
            Field::LaneScale => {
                use crate::layout::{LANE_MAX, LANE_MIN};
                let auto = self.layout.lane_scale.is_none();
                let now = format!("{:.2}", self.layout.scale());
                let mut ty = typed("LaneScale", t("ui.lanes"), Some(&now), &now, true);
                ty.number = Some((LANE_MIN, LANE_MAX));
                ty.suffix = "×";
                m.typed.push(ty);
                m.value = Some(now);
                for (glyph, id) in [("−", "view.lanes_shorter"), ("+", "view.lanes_taller")] {
                    let key = self.key_text(id);
                    let tip = format!("{} {key}", self.cmd_label(id));
                    m.actions.push(Choice::new(glyph, false, Act::Id(id)).tip(tip.trim()));
                }
                m.choices.push(
                    Choice::cmd(t("ui.lanes_fit"), auto, Command::SetLaneScale { scale: None })
                        .tip(t("tip.lanes_auto")),
                );
            }
            Field::Bands => {
                m.shape = Shape::Menu;
                m.value = Some(t("bands.title"));
                m.checks = BandKind::ALL
                    .into_iter()
                    .map(|k| Check {
                        label: t(k.text_key()),
                        on: Some(self.bands.get(k)),
                        enabled: true,
                        set: Command::SetBands { kind: k, on: true },
                        unset: Command::SetBands { kind: k, on: false },
                    })
                    .collect();
            }
            Field::Arrangement => {
                m.shape = Shape::Menu;
                m.value = Some(t("menu.arrange"));
                m.choices = ARRANGEMENTS
                    .iter()
                    .map(|(k, name)| Choice::new(t(name), false, Act::Ui(format!("arrange:{k}"))))
                    .collect();
                m.choices
                    .push(Choice::new(t("ui.keep_layout"), false, Act::Ui("keep_layout".into())));
                m.actions
                    .push(Choice::new(t("arrange.fixed"), false, Act::Ui("fixed".into())).tip(t("arrange.fixed_tip")));
                m.actions.push(
                    Choice::new(t("arrange.reset"), false, Act::Ui("reset_layout".into())).tip(t("arrange.reset_tip")),
                );
            }
        }
        m
    }

    /// The lanes' height as the line over a waveform and the "View" tab show it (`Field::LaneScale`): one model
    /// for both.
    pub fn lane_height(&self) -> FieldModel {
        self.field_model(
            Field::LaneScale,
            &FieldCx {
                quick: vec![],
                table: None,
                bulk: None,
            },
        )
    }

    /// Every field of a band and of its "More", in their order (a field said once), each with its model.
    pub fn field_models(&self, tab: crate::ribbon::RibbonTab) -> Vec<FieldModel> {
        let cx = self.field_cx(tab);
        let mut out: Vec<FieldModel> = vec![];
        let band = self.band(tab);
        for g in band.groups.into_iter().chain(band.more) {
            for it in g.items {
                if let crate::ribbon::ItemKind::Field(f) = it.kind
                    && !out.iter().any(|m| m.field == f)
                {
                    let mut m = self.field_model(f, &cx);
                    m.enabled &= it.enabled;
                    out.push(m);
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ribbon::RibbonTab;

    #[test]
    fn every_field_has_a_model_in_both_languages() {
        for lang in crate::Lang::all() {
            let mut s = Session::new();
            s.lang = lang;
            for tab in RibbonTab::ALL {
                for m in s.field_models(tab) {
                    for c in m.choices.iter().chain(&m.actions) {
                        assert!(!c.label.is_empty(), "{:?}", m.field);
                        if let Act::Id(id) = &c.act {
                            assert!(info(id).is_some(), "{id}");
                        }
                    }
                    for ty in &m.typed {
                        // what is typed can be sent
                        let text = if ty.number.is_some() { "12" } else { "1" };
                        assert!(
                            ty.edit == "Color" || s.typed_command(ty.edit, text).is_some(),
                            "{}",
                            ty.edit
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn the_view_s_fields_say_what_is_set_and_send_the_change() {
        let mut s = Session::new();
        let cx = s.field_cx(RibbonTab::View);
        let m = s.field_model(Field::Radix, &cx);
        assert_eq!(m.shape, Shape::List);
        assert_eq!(m.choices.len(), Radix::ALL.len());
        assert_eq!(m.choices.iter().filter(|c| c.on).count(), 1);
        let Act::Cmds(c) = m.choices[1].act.clone() else {
            panic!()
        };
        s.apply(c[0].clone()).unwrap();
        let m = s.field_model(Field::Radix, &cx);
        assert!(m.choices[1].on && m.value.as_deref() == Some(m.choices[1].label.as_str()));
        let m = s.field_model(Field::TimeBase, &cx);
        assert_eq!(m.choices.len(), 6);
        assert!(m.choices[0].on);
        let m = s.field_model(Field::GoTo, &cx);
        assert_eq!(m.choices.len(), GOTO.len());
        let m = s.field_model(Field::Bands, &cx);
        assert_eq!(m.checks.len(), 3);
        // the lanes' height: the field is there fitted or not, with the scale now; "Auto" is on while fitted, and
        // a scale typed or a step leaves it
        let m = s.lane_height();
        assert_eq!(m.typed[0].value.as_deref(), Some("1.00"));
        assert!(m.choices[0].on && m.actions.len() == 2);
        s.layout.fit_scale = 1.75;
        let m = s.lane_height();
        assert_eq!(m.typed[0].value.as_deref(), Some("1.75"));
        assert!(m.choices[0].on);
        s.apply(s.typed_command("LaneScale", "×2").unwrap()).unwrap();
        let m = s.lane_height();
        assert_eq!((m.typed[0].value.as_deref(), m.choices[0].on), (Some("2.00"), false));
        assert_eq!(m.typed.len(), 1);
        let Act::Cmds(c) = m.choices[0].act.clone() else {
            panic!()
        };
        s.apply(c[0].clone()).unwrap();
        let m = s.lane_height();
        assert_eq!((m.typed[0].value.as_deref(), m.choices[0].on), (Some("1.75"), true));
        // a step from the fitted scale leaves "Auto" at the scale next to it
        s.apply(s.command_for("view.lanes_taller").unwrap()).unwrap();
        assert!(!s.lane_height().choices[0].on && s.layout.lane_scale == Some(1.75 * 1.25));
        s.apply(Command::SetLaneScale { scale: None }).unwrap();
        assert_eq!(s.typed_command("LaneScale", "tall"), None);
        // a number typed where one is wanted, and what is no number
        assert_eq!(s.typed_command("AnnLayers", "5"), Some(Command::SetAnnLayers(5)));
        assert_eq!(s.typed_command("AnnLayers", "many"), None);
        assert_eq!(s.typed_command("Nothing", "1"), None);
        // as JSON, as a frontend of another language reads it
        let j = serde_json::to_value(s.field_model(Field::Arrangement, &cx)).unwrap();
        assert_eq!(j["choices"][0]["act"]["ui"], "arrange:standard");
        assert_eq!(j["shape"], "menu");
    }
}
