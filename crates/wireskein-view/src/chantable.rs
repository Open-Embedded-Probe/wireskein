//! The channels as a table (docs/design.md §6): a row a channel, every field a channel has as a column: shown,
//! colour, name, the role found (and whether it was corrected), group, height, whether the next capture takes it,
//! the threshold, the trigger's mark, the short pulses hidden, an analog line's range, probe, offset, unit and the
//! threshold that makes a digital line of it. The rows ticked (`Session::picked`) are changed together: the bulk row
//! ([`Bulk`]) has what they share in each column, and one change ([`ChanEdit`], `Command::EditChannels`) goes to
//! them all.
//!
//! Nothing is kept here: a row reads the layout (how a channel is shown), the analysis (the role), the capture's
//! settings (taken, threshold, trigger), and a change is the command that part already has. The ribbon's "Channels"
//! tab shows the same bulk row for the channels chosen (`Session::chan_targets`), and a lane's label the same
//! trigger mark: one thing edited from three places.
//!
//! Before anything is captured (no recording open) the rows are the device's lines, as the next capture will take
//! them: their names and the trigger can be set, how they look cannot yet.

use crate::Session;
use crate::capture::{CaptureCmd, TrigMark};
use crate::command::Command;
use crate::layout::{PALETTE, Rgba};
use crate::plan::fill;
use crate::text::tr;
use serde::{Deserialize, Serialize};

/// A column of the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Col {
    Name,
    Color,
    Shown,
    Role,
    Group,
    Height,
    Use,
    Threshold,
    Trigger,
    Glitch,
    Range,
    Probe,
    Offset,
    Unit,
    Digitised,
}

/// What a run of columns is about (a caption over them).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Section {
    Look,
    Capture,
    Filter,
    Analog,
}

impl Section {
    pub fn text_key(self) -> &'static str {
        match self {
            Section::Look => "ct.look",
            Section::Capture => "rb.next_capture",
            Section::Filter => "rb.filter",
            Section::Analog => "rb.analog",
        }
    }
}

impl Col {
    pub const ALL: [Col; 15] = [
        Col::Name,
        Col::Color,
        Col::Shown,
        Col::Role,
        Col::Group,
        Col::Height,
        Col::Use,
        Col::Threshold,
        Col::Trigger,
        Col::Glitch,
        Col::Range,
        Col::Probe,
        Col::Offset,
        Col::Unit,
        Col::Digitised,
    ];
    pub fn text_key(self) -> &'static str {
        match self {
            Col::Name => "detail.name",
            Col::Color => "detail.colour",
            Col::Shown => "ui.shown",
            Col::Role => "ct.role",
            Col::Group => "ui.group",
            Col::Height => "ui.height",
            Col::Use => "ct.use",
            Col::Threshold => "ct.threshold",
            Col::Trigger => "quick.trigger",
            Col::Glitch => "ct.glitch",
            Col::Range => "ui.analog_range",
            Col::Probe => "ui.analog_probe",
            Col::Offset => "ui.analog_offset",
            Col::Unit => "ui.analog_unit",
            Col::Digitised => "ct.digitised",
        }
    }
    pub fn section(self) -> Section {
        match self {
            Col::Name | Col::Color | Col::Shown | Col::Role | Col::Group | Col::Height => Section::Look,
            Col::Use | Col::Threshold | Col::Trigger => Section::Capture,
            Col::Glitch => Section::Filter,
            Col::Range | Col::Probe | Col::Offset | Col::Unit | Col::Digitised => Section::Analog,
        }
    }
}

/// A column as shown: its title, the section it is under.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ColInfo {
    pub col: Col,
    pub title: String,
    pub section: Section,
    /// what the columns of its section are about ("Look and role")
    pub section_title: String,
}

/// A trigger's mark in words, for a frontend that lists them: its glyph, its name.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MarkText {
    pub mark: TrigMark,
    pub glyph: &'static str,
    pub name: String,
}

/// A channel's row.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ChanRow {
    /// the channel's key in the layout (its name in the recording); before a recording, the device's id of the line
    pub key: String,
    /// ticked (`Session::picked`)
    pub picked: bool,
    /// the one chosen (`Session::subject`)
    pub chosen: bool,
    /// the name shown
    pub name: String,
    /// the name given in place of the recorded one (empty: none)
    pub named: String,
    pub color: Rgba,
    pub shown: bool,
    /// the role the analysis found ("I2C SCL"; empty: none)
    pub role: String,
    /// the claims that read it (their indices in the analysis)
    pub claims: Vec<usize>,
    /// something was said of it by hand (a hint names it): its role was corrected, or given
    pub hinted: bool,
    /// what is to be looked at, in words ("rate too low?"); None: nothing
    pub warn: Option<String>,
    /// its group's name (empty: in none)
    pub group: String,
    pub height: f32,
    pub analog: bool,
    /// how it looks can be changed (a recording is open)
    pub look: bool,
    /// the device's line the next capture takes it by (None: the device open has no such line)
    pub line: Option<String>,
    /// the next capture takes it
    pub used: bool,
    pub trigger: TrigMark,
    /// pulses shorter than this are not drawn ("50 ns"; empty: all drawn)
    pub glitch: String,
    /// an analog line's: its range ("0..3.3"), probe ("×10"), offset, unit, and the threshold that makes a digital
    /// line of it ("1.65"); empty: none set
    pub range: String,
    pub probe: String,
    pub offset: String,
    pub unit: String,
    pub digitised: String,
}

/// What the rows ticked share, column by column (None: they differ).
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Bulk {
    /// how many rows
    pub n: usize,
    pub keys: Vec<String>,
    pub named: Option<String>,
    pub color: Option<Rgba>,
    pub shown: Option<bool>,
    pub role: Option<String>,
    pub group: Option<String>,
    pub height: Option<f32>,
    pub used: Option<bool>,
    pub trigger: Option<TrigMark>,
    pub glitch: Option<String>,
    pub range: Option<String>,
    pub probe: Option<String>,
    pub offset: Option<String>,
    pub unit: Option<String>,
    pub digitised: Option<String>,
    /// any of them is analog, any digital
    pub any_analog: bool,
    pub any_digital: bool,
    /// how they look can be changed
    pub look: bool,
    /// each is a line of the device open
    pub lines: bool,
}

/// The table.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ChanTable {
    pub cols: Vec<ColInfo>,
    pub rows: Vec<ChanRow>,
    /// the rows ticked together (None: none is)
    pub bulk: Option<Bulk>,
    /// the marks a line's trigger can be given (empty: the device has none, or none is open)
    pub marks: Vec<TrigMark>,
    /// every mark there is, in words (one set stays said where the device as it is set has none of its kind)
    pub mark_texts: Vec<MarkText>,
    /// the threshold, the device's one for all its lines ("1.65 V", "fixed by the device", "—")
    pub threshold: String,
    /// it can be set (`CaptureCmd::SetThreshold`)
    pub threshold_set: bool,
    /// the rows are the device's lines: nothing is captured yet
    pub before_capture: bool,
    /// a line over the table: how many, what can be done
    pub note: String,
}

/// A change of a column, for one row or the rows ticked.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ChanEdit {
    /// the name shown (empty: the recorded one again); before a recording, the name it will be recorded by
    Name(String),
    Color(Rgba),
    Shown(bool),
    /// into the group of this name (made when there is none); None: out of their groups
    Group(Option<String>),
    Height(f32),
    /// taken by the next capture
    Use(bool),
    /// the trigger's mark: on the first of the rows (a device has one trigger line)
    Trigger(TrigMark),
    /// pulses under this width not drawn ("50ns"; empty: all drawn)
    Glitch(String),
    Range(String),
    Probe(String),
    Offset(String),
    Unit(String),
    /// the threshold that makes a digital line of an analog one ("1.65", "1.4..1.9"; empty: the line let go)
    Digitise(String),
}

fn common<T: PartialEq + Clone>(rows: &[&ChanRow], f: impl Fn(&ChanRow) -> T) -> Option<T> {
    let first = f(rows.first()?);
    rows.iter().all(|r| f(r) == first).then_some(first)
}

impl Bulk {
    fn of(rows: &[&ChanRow]) -> Bulk {
        Bulk {
            n: rows.len(),
            keys: rows.iter().map(|r| r.key.clone()).collect(),
            named: common(rows, |r| r.named.clone()),
            color: common(rows, |r| r.color),
            shown: common(rows, |r| r.shown),
            role: common(rows, |r| r.role.clone()),
            group: common(rows, |r| r.group.clone()),
            height: common(rows, |r| r.height),
            used: common(rows, |r| r.used),
            trigger: common(rows, |r| r.trigger),
            glitch: common(rows, |r| r.glitch.clone()),
            range: common(rows, |r| r.range.clone()),
            probe: common(rows, |r| r.probe.clone()),
            offset: common(rows, |r| r.offset.clone()),
            unit: common(rows, |r| r.unit.clone()),
            digitised: common(rows, |r| r.digitised.clone()),
            any_analog: rows.iter().any(|r| r.analog),
            any_digital: rows.iter().any(|r| !r.analog),
            look: rows.iter().all(|r| r.look),
            lines: rows.iter().all(|r| r.line.is_some()),
        }
    }
}

impl ChanTable {
    /// A row's lane has the trigger's mark on its label: the device open has triggers and that line, or the mark
    /// is set (a line the device no longer has: seen, so that it can be taken off).
    pub fn trigger_shown(&self, row: &ChanRow) -> bool {
        !self.marks.is_empty() && (row.line.is_some() || row.trigger != TrigMark::None)
    }

    /// The row after (`forward`) or before the last of `targets` in the lanes' order, round the ends; with none
    /// chosen the first, or the last. None: no rows.
    pub fn step_from(&self, targets: &[String], forward: bool) -> Option<&str> {
        let n = self.rows.len() as i64;
        if n == 0 {
            return None;
        }
        let at = targets.last().and_then(|k| self.rows.iter().position(|r| r.key == *k));
        let to = match at {
            Some(i) => (i as i64 + if forward { 1 } else { -1 }).rem_euclid(n),
            None if forward => 0,
            None => n - 1,
        };
        Some(&self.rows[to as usize].key)
    }
}

/// What a label shows in the trigger's place of a line with none set, under the pointer only (the place a press sets
/// one at): a line without a trigger has no sign of it on its label.
pub const TRIGGER_HINT: &str = "T";

/// What a channel's lane says on its label beyond its name and role (docs/design.md §6): the trigger's mark of its
/// line (where the device open has it) and what is to be looked at, in words.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct LaneMark {
    /// the channel's key
    pub key: String,
    /// the mark set (None: the label has no trigger mark: the device open has no such line, or no triggers)
    pub trigger: Option<TrigMark>,
    /// as it is written on the label: the mark's glyph; empty while none is set (a line without a trigger has no
    /// sign on its label: `TRIGGER_HINT` is shown under the pointer only, where a press sets one)
    pub glyph: &'static str,
    /// as it is read out: "Trigger of D1: rising edge"
    pub said: String,
    /// "⚠ rate too low?" (None: nothing)
    pub warn: Option<String>,
    /// what the eye is read out as: "Hide D1"
    pub hide: String,
}

impl Session {
    /// What is to be looked at on each line, in words, as the reading's quality has it: a clock too fast for the
    /// rate, a line noisy, stopped or oscillating. (line, words), a line once, the first found.
    pub fn line_warnings(&self) -> Vec<(String, String)> {
        let Some(a) = self.analysis() else { return vec![] };
        let lang = self.lang;
        let q = crate::summary::quality_of(a);
        let mut out: Vec<(String, String)> = vec![];
        let mut add = |line: &str, key: &'static str| {
            if !out.iter().any(|(l, _)| l == line) {
                out.push((line.to_string(), tr(key, lang).to_string()));
            }
        };
        for u in &q.undersampled {
            add(&u.clock, "ll.too_slow");
        }
        for x in &q.stopped {
            add(&x.line, if x.oscillating { "ll.oscillating" } else { "ll.stopped" });
        }
        for n in &q.noisy {
            add(&n.line, "ll.noisy");
        }
        out
    }

    /// Each shown channel's label marks, from the table as it stands (`table`: `Session::chan_table`).
    pub fn lane_marks(&self, table: &ChanTable) -> Vec<LaneMark> {
        let lang = self.lang;
        table
            .rows
            .iter()
            .filter(|r| r.look)
            .map(|r| {
                let shown = table.trigger_shown(r);
                LaneMark {
                    key: r.key.clone(),
                    trigger: shown.then_some(r.trigger),
                    glyph: if r.trigger == TrigMark::None {
                        ""
                    } else {
                        r.trigger.glyph()
                    },
                    said: fill(
                        tr("trig.mark", lang),
                        &[
                            ("line", r.name.clone()),
                            ("mark", tr(r.trigger.text_key(), lang).to_string()),
                        ],
                    ),
                    warn: r.warn.as_ref().map(|w| format!("⚠ {w}")),
                    hide: fill(tr("ll.hide", lang), &[("line", r.name.clone())]),
                }
            })
            .collect()
    }

    /// The channels' table as it stands.
    pub fn chan_table(&self) -> ChanTable {
        let lang = self.lang;
        let t = |k: &'static str| tr(k, lang);
        let set = &self.capture.settings;
        let line_of = |key: &str| {
            set.lines
                .iter()
                .chain(&set.analog)
                .find(|l| l.name == key || l.id == key)
        };
        let subject = self.subject();
        let mut rows: Vec<ChanRow> = vec![];
        let before_capture = self.doc.is_none();
        if before_capture {
            // the device's lines, as the next capture takes them
            for (i, l) in set.lines.iter().chain(&set.analog).enumerate() {
                let analog = i >= set.lines.len();
                let name = if l.name.trim().is_empty() { &l.id } else { &l.name };
                rows.push(ChanRow {
                    key: l.id.clone(),
                    picked: self.picked.contains(&l.id),
                    chosen: false,
                    name: name.clone(),
                    named: if l.name != l.id { l.name.clone() } else { String::new() },
                    color: PALETTE[i % PALETTE.len()],
                    shown: true,
                    role: String::new(),
                    claims: vec![],
                    hinted: false,
                    warn: None,
                    group: String::new(),
                    height: if analog {
                        crate::layout::ANALOG_H
                    } else {
                        crate::layout::DIGITAL_H
                    },
                    analog,
                    look: false,
                    line: Some(l.id.clone()),
                    used: l.on,
                    trigger: self.capture.trigger_mark(&l.id),
                    glitch: String::new(),
                    range: String::new(),
                    probe: String::new(),
                    offset: String::new(),
                    unit: String::new(),
                    digitised: String::new(),
                });
            }
        } else {
            let warnings = self.line_warnings();
            let analysis = self.analysis();
            for c in &self.layout.channels {
                let k = &c.key;
                let roles = analysis.map(|a| crate::lane_info::roles_of(a, k)).unwrap_or_default();
                let mut claims: Vec<usize> = roles.iter().map(|r| r.claim).collect();
                claims.dedup();
                let role = roles
                    .first()
                    .map(|r| {
                        format!(
                            "{} {}",
                            crate::lane_info::protocol_name(&r.protocol),
                            r.role.to_uppercase()
                        )
                    })
                    .unwrap_or_default();
                let line = line_of(k);
                let own = crate::derived::Derived::default_name(k);
                rows.push(ChanRow {
                    key: k.clone(),
                    picked: self.picked.contains(k),
                    chosen: subject == crate::detail::Subject::Channel(k.clone()),
                    name: c.shown_name().to_string(),
                    named: c.label.clone().unwrap_or_default(),
                    color: c.color,
                    shown: !c.hidden,
                    role,
                    claims,
                    hinted: self.hints.iter().any(|h| h.lines().contains(&k.as_str())),
                    warn: warnings.iter().find(|(l, _)| l == k).map(|(_, w)| w.clone()),
                    group: self
                        .layout
                        .groups
                        .iter()
                        .find(|g| g.members.contains(k))
                        .map(|g| g.name.clone())
                        .unwrap_or_default(),
                    height: c.height,
                    analog: c.analog,
                    look: true,
                    line: line.map(|l| l.id.clone()),
                    used: line.is_some_and(|l| l.on),
                    trigger: line.map(|l| self.capture.trigger_mark(&l.id)).unwrap_or_default(),
                    glitch: c.glitch_s.map(crate::time::fmt_time).unwrap_or_default(),
                    range: c.range.map(crate::layout::range_text).unwrap_or_default(),
                    probe: c.probe.map(|v| format!("×{v}")).unwrap_or_default(),
                    offset: c.offset.map(|v| format!("{v:+}")).unwrap_or_default(),
                    unit: c.unit.clone().unwrap_or_default(),
                    digitised: self
                        .layout
                        .derived
                        .iter()
                        .find(|x| x.name == own && x.from == *k)
                        .map(|x| x.threshold_text())
                        .unwrap_or_default(),
                });
            }
            // in the order of the lanes
            let at = |k: &str| {
                self.layout
                    .order
                    .iter()
                    .position(|r| matches!(r, crate::layout::RowKey::Channel(x) if x == k))
                    .unwrap_or(usize::MAX)
            };
            rows.sort_by_key(|r| at(&r.key));
        }
        let any_analog = rows.iter().any(|r| r.analog);
        let cols = Col::ALL
            .into_iter()
            .filter(|c| any_analog || c.section() != Section::Analog)
            .map(|c| ColInfo {
                col: c,
                title: t(c.text_key()).to_string(),
                section: c.section(),
                section_title: t(c.section().text_key()).to_string(),
            })
            .collect();
        let ticked: Vec<&ChanRow> = rows.iter().filter(|r| r.picked).collect();
        let bulk = (!ticked.is_empty()).then(|| Bulk::of(&ticked));
        let open = self.capture.device.as_ref().is_some_and(|d| d.source == set.source);
        let form = open.then(|| self.capture.form(lang));
        use wireskein_capture::driver::Thresholds;
        let fixed = form.as_ref().is_none_or(|f| f.thresholds == Thresholds::Fixed);
        let threshold = match (open, fixed, set.threshold_v) {
            (false, _, _) => "—".to_string(),
            (true, true, _) => t("ct.fixed").to_string(),
            (true, false, Some(v)) => format!("{v} V"),
            (true, false, None) => t("ct.default").to_string(),
        };
        let n = rows.len();
        let note = if before_capture && n == 0 {
            t("ct.no_device").to_string()
        } else if before_capture {
            fill(
                t("ct.before"),
                &[("n", rows.iter().filter(|r| r.used).count().to_string())],
            )
        } else if let Some(b) = &bulk {
            fill(t("ct.ticked"), &[("n", b.n.to_string())])
        } else {
            fill(t("ct.count"), &[("n", n.to_string())])
        };
        ChanTable {
            cols,
            rows,
            bulk,
            marks: self.capture.trigger_marks(lang),
            mark_texts: TrigMark::ALL
                .into_iter()
                .map(|mark| MarkText {
                    mark,
                    glyph: mark.glyph(),
                    name: t(mark.text_key()).to_string(),
                })
                .collect(),
            threshold,
            threshold_set: open && !fixed,
            before_capture,
            note,
        }
    }

    /// The bulk row of the channels the "Channels" tab is about (`chan_targets`); None: none chosen.
    pub fn chan_bulk(&self) -> Option<Bulk> {
        let targets = self.chan_targets();
        if targets.is_empty() {
            return None;
        }
        let table = self.chan_table();
        let rows: Vec<&ChanRow> = table.rows.iter().filter(|r| targets.contains(&r.key)).collect();
        (!rows.is_empty()).then(|| Bulk::of(&rows))
    }

    /// `Command::EditChannels`: one change to each of `keys` (empty: the channels chosen, `chan_targets`), by the
    /// command that part has. The first that is refused stops it and is said.
    pub(crate) fn edit_channels(&mut self, keys: Vec<String>, edit: ChanEdit) -> Result<(), String> {
        let keys = if keys.is_empty() { self.chan_targets() } else { keys };
        if keys.is_empty() {
            return Err(tr("rb.no_target", self.lang).into());
        }
        let before = self.doc.is_none();
        let cap = |s: &mut Session, c: CaptureCmd| s.apply_inner(Command::Capture(c)).map(|_| ());
        let line_id = |s: &Session, key: &str| -> Result<String, String> {
            let set = &s.capture.settings;
            set.lines
                .iter()
                .chain(&set.analog)
                .find(|l| l.name == key || l.id == key)
                .map(|l| l.id.clone())
                .ok_or_else(|| fill(tr("ct.no_line", s.lang), &[("line", key.to_string())]))
        };
        // a group is made of them all at once
        if let ChanEdit::Group(g) = &edit {
            if before {
                return Err(tr("ct.after_capture", self.lang).into());
            }
            self.check_channels(&keys)?;
            match g.as_ref().map(|n| n.trim()).filter(|n| !n.is_empty()) {
                None => {
                    for g in &mut self.layout.groups {
                        g.members.retain(|m| !keys.contains(m));
                    }
                    self.layout.groups.retain(|g| !g.members.is_empty());
                }
                Some(name) => match self.layout.groups.iter().position(|g| g.name == name) {
                    Some(i) => {
                        for (j, g) in self.layout.groups.iter_mut().enumerate() {
                            if j != i {
                                g.members.retain(|m| !keys.contains(m));
                            }
                        }
                        let g = &mut self.layout.groups[i];
                        for k in &keys {
                            if !g.members.contains(k) {
                                g.members.push(k.clone());
                            }
                        }
                        self.layout.groups.retain(|g| !g.members.is_empty());
                    }
                    None => {
                        self.layout.add_group(name, keys.clone());
                    }
                },
            }
            return Ok(());
        }
        // a device has one trigger line: the first of them
        if let ChanEdit::Trigger(mark) = &edit {
            let line = line_id(self, &keys[0])?;
            return cap(self, CaptureCmd::SetTriggerMark { line, mark: *mark });
        }
        for key in keys {
            let c = match &edit {
                ChanEdit::Use(on) => {
                    let id = line_id(self, &key)?;
                    let analog = self.capture.settings.analog.iter().any(|l| l.id == id);
                    Command::Capture(if analog {
                        CaptureCmd::SetAnalog { id, on: *on }
                    } else {
                        CaptureCmd::SetLine { id, on: *on }
                    })
                }
                ChanEdit::Name(name) if before => {
                    let id = line_id(self, &key)?;
                    let analog = self.capture.settings.analog.iter().any(|l| l.id == id);
                    // (none given: its own id again)
                    let name = if name.trim().is_empty() {
                        id.clone()
                    } else {
                        name.clone()
                    };
                    Command::Capture(if analog {
                        CaptureCmd::NameAnalog { id, name }
                    } else {
                        CaptureCmd::NameLine { id, name }
                    })
                }
                _ if before => return Err(tr("ct.after_capture", self.lang).into()),
                ChanEdit::Name(name) => Command::RenameChannel {
                    key,
                    name: Some(name.clone()).filter(|n| !n.trim().is_empty()),
                },
                ChanEdit::Color(color) => Command::SetChannelColor { key, color: *color },
                ChanEdit::Shown(shown) => Command::HideChannel { key, hidden: !shown },
                ChanEdit::Height(height) => Command::SetChannelHeight { key, height: *height },
                ChanEdit::Glitch(width) => {
                    if self.layout.style(&key).is_some_and(|c| c.analog) {
                        continue;
                    }
                    Command::SetGlitchFilter {
                        key,
                        width: width.clone(),
                    }
                }
                ChanEdit::Range(_)
                | ChanEdit::Probe(_)
                | ChanEdit::Offset(_)
                | ChanEdit::Unit(_)
                | ChanEdit::Digitise(_)
                    if !self.layout.style(&key).is_some_and(|c| c.analog) =>
                {
                    continue;
                }
                ChanEdit::Range(range) => Command::SetAnalogRange {
                    key,
                    range: range.clone(),
                },
                ChanEdit::Probe(probe) => Command::SetAnalogProbe {
                    key,
                    probe: probe.clone(),
                },
                ChanEdit::Offset(offset) => Command::SetAnalogOffset {
                    key,
                    offset: offset.clone(),
                },
                ChanEdit::Unit(unit) => Command::SetAnalogUnit {
                    key,
                    unit: unit.clone(),
                },
                ChanEdit::Digitise(threshold) => Command::SetDerived {
                    name: Some(crate::derived::Derived::default_name(&key)),
                    from: key,
                    threshold: threshold.clone(),
                },
                ChanEdit::Group(_) | ChanEdit::Trigger(_) => unreachable!("done above"),
            };
            self.apply_inner(c)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::Length;

    fn session() -> Session {
        let mut s = Session::new();
        s.ask_unsaved = false;
        s.set_capture_registry(wireskein_capture::Registry::new().with(Box::new(wireskein_capture::demo_now::DemoNow)));
        s.apply(Command::Resize { width: 1000.0 }).unwrap();
        s
    }

    fn cap(s: &mut Session, c: CaptureCmd) {
        s.apply(Command::Capture(c)).unwrap();
        s.step_capture_tasks();
    }

    fn edit(s: &mut Session, keys: &[&str], e: ChanEdit) -> Result<crate::Outcome, String> {
        s.apply(Command::EditChannels {
            keys: keys.iter().map(|k| k.to_string()).collect(),
            edit: e,
        })
    }

    #[test]
    fn before_a_capture_the_rows_are_the_device_s_lines() {
        let mut s = session();
        assert!(s.chan_table().rows.is_empty());
        cap(&mut s, CaptureCmd::Demo);
        let t = s.chan_table();
        assert!(t.before_capture);
        assert_eq!(t.rows.len(), 16);
        assert_eq!(t.rows.iter().filter(|r| r.used).count(), 8);
        assert!(t.rows.iter().all(|r| !r.look && r.line.is_some()));
        assert!(!t.cols.iter().any(|c| c.section == Section::Analog));
        // a name, a line left out, the trigger: the capture's own settings
        edit(&mut s, &["D1"], ChanEdit::Name("SCL".into())).unwrap();
        edit(&mut s, &["D6", "D7"], ChanEdit::Use(false)).unwrap();
        edit(&mut s, &["D1"], ChanEdit::Trigger(TrigMark::Fall)).unwrap();
        let set = &s.capture.settings;
        assert_eq!(set.lines[1].name, "SCL");
        assert_eq!(set.lines.iter().filter(|l| l.on).count(), 6);
        assert_eq!(
            set.trigger.as_ref().map(|t| (t.line.as_str(), t.kind.as_str())),
            Some(("D1", "fall"))
        );
        let t = s.chan_table();
        assert_eq!((t.rows[1].name.as_str(), t.rows[1].trigger), ("SCL", TrigMark::Fall));
        assert_eq!(t.marks, TrigMark::ALL);
        // how a line looks: once there is a recording
        assert!(edit(&mut s, &["D1"], ChanEdit::Height(40.0)).is_err());
    }

    #[test]
    fn the_trigger_is_one_and_a_mark_moves_it() {
        let mut s = session();
        cap(&mut s, CaptureCmd::Demo);
        let mark = |s: &Session, l: &str| s.capture.trigger_mark(l);
        let set = |s: &mut Session, line: &str, mark: TrigMark| {
            s.apply(Command::Capture(CaptureCmd::SetTriggerMark {
                line: line.into(),
                mark,
            }))
        };
        set(&mut s, "D2", TrigMark::Rise).unwrap();
        set(&mut s, "D3", TrigMark::High).unwrap();
        assert_eq!((mark(&s, "D2"), mark(&s, "D3")), (TrigMark::None, TrigMark::High));
        // "none" on a line that has none leaves the other's
        set(&mut s, "D2", TrigMark::None).unwrap();
        assert_eq!(mark(&s, "D3"), TrigMark::High);
        set(&mut s, "D3", TrigMark::None).unwrap();
        assert!(s.capture.settings.trigger.is_none());
        assert!(set(&mut s, "D99", TrigMark::Rise).is_err());
        // the bar's setting is the same one
        set(&mut s, "D0", TrigMark::Fall).unwrap();
        assert_eq!(s.quick()[3].value, "D0 ↓");
    }

    #[test]
    fn the_rows_ticked_are_changed_together() {
        let mut s = session();
        cap(&mut s, CaptureCmd::Demo);
        cap(&mut s, CaptureCmd::SetLength(Length::Seconds(0.05)));
        cap(&mut s, CaptureCmd::Start);
        while s.step_jobs(1 << 12) {}
        let t = s.chan_table();
        assert!(!t.before_capture);
        assert_eq!(t.rows.len(), 8);
        assert!(t.bulk.is_none());
        assert_eq!(t.rows[1].role, "I2C SCL");
        assert!(t.rows.iter().all(|r| r.used && r.look));
        s.apply(Command::PickChannels {
            keys: vec!["D3".into(), "D4".into(), "D6".into()],
        })
        .unwrap();
        assert_eq!(
            s.ribbon_marked(),
            Some((crate::ribbon::RibbonTab::Channels, "3".into()))
        );
        assert_eq!(
            s.screen.tab,
            crate::ribbon::RibbonTab::Capture,
            "marked, not switched to"
        );
        let b = s.chan_table().bulk.unwrap();
        assert_eq!((b.n, b.shown, b.color), (3, Some(true), None));
        // one change to them all (no keys: the channels chosen)
        edit(&mut s, &[], ChanEdit::Shown(false)).unwrap();
        edit(&mut s, &[], ChanEdit::Color(Rgba::rgb(1, 2, 3))).unwrap();
        edit(&mut s, &[], ChanEdit::Height(40.0)).unwrap();
        edit(&mut s, &[], ChanEdit::Glitch("50ns".into())).unwrap();
        edit(&mut s, &[], ChanEdit::Group(Some("SPI".into()))).unwrap();
        let t = s.chan_table();
        let b = t.bulk.as_ref().unwrap();
        assert_eq!(
            (b.shown, b.color, b.height, b.glitch.as_deref(), b.group.as_deref()),
            (
                Some(false),
                Some(Rgba::rgb(1, 2, 3)),
                Some(40.0),
                Some("50.00 ns"),
                Some("SPI")
            )
        );
        assert_eq!(t.rows.iter().filter(|r| !r.shown).count(), 3);
        // one step back is one change
        s.apply(Command::Undo).unwrap();
        assert_eq!(s.chan_table().bulk.unwrap().group.as_deref(), Some(""));
        // out of a group; a row alone by its key
        edit(&mut s, &[], ChanEdit::Group(Some("SPI".into()))).unwrap();
        edit(&mut s, &["D3"], ChanEdit::Group(None)).unwrap();
        assert_eq!(s.layout.groups[0].members, ["D4", "D6"]);
        edit(&mut s, &["D0"], ChanEdit::Name("TX".into())).unwrap();
        assert_eq!(s.layout.shown_name("D0"), "TX");
        // the ribbon's tab is about the same rows
        assert_eq!(s.chan_bulk().unwrap().keys, ["D3", "D4", "D6"]);
        assert_eq!(s.chan_target_text(), "D3 D4 D6");
        s.apply(Command::PickChannels { keys: vec![] }).unwrap();
        s.apply(Command::Choose(crate::detail::Subject::Channel("D0".into())))
            .unwrap();
        assert_eq!(s.chan_targets(), ["D0"]);
        assert_eq!(s.band(crate::ribbon::RibbonTab::Channels).mark.as_deref(), Some("TX"));
        assert!(edit(&mut s, &["nope"], ChanEdit::Shown(true)).is_err());
    }
}
