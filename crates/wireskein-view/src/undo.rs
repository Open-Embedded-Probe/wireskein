//! The edits undone and done again across the tools (`Command::Undo` / `Redo`, Ctrl+Z / Ctrl+Shift+Z; gui study
//! §18.129, §18.130): one journal of what was edited, in order, so the last edit is undone whichever tool made it.
//! Each entry holds which tool, what the edit was called (`Edit::what`, shown on the buttons: "Undo: move a marker")
//! and what the tool's part was before it, copied whole (none of them is more than a few hundred things):
//! - the mask: what of it is kept with the recording (`MaskFile`); its own *Undo* / *Redo* (the persistence panel's)
//!   undo the last of its entries here, so both ways stay in one order;
//! - the markers and the callouts;
//! - the lines' layout: their order, groups, buses, looks and the math and threshold lines (`Layout`);
//! - the measurements table: the lines measured and its setup (the quantities shown, the limits, the levels, the
//!   buses and the items of one's own);
//! - the hints on the reading (the annotation bands' corrections);
//! - the pattern searched for (its stages and scope);
//! - the rules of automated actions (session-wide: undone on any recording);
//! - the decoding asked for by hand: the buses added by hand and the range analyzed alone (`AddManualBus`,
//!   `RemoveManualBus`, `AnalyzeRange`), read again when undone;
//! - a note added: notes are never rewritten nor removed (wireskein-format §5), so undoing one appends a note that
//!   withdraws it (`Document::withdraw_note`) and doing it again withdraws the withdrawal;
//! - the keys bound (`BindKey`, `UnbindKey`; session-wide).
//!
//! An edit is a command that changed its tool's part (one that changed nothing is not kept; the markers' always are).
//! A drag's moves of one thing (a marker, a callout, an analog lane's scale) come as many commands; one after another
//! on the same one are one edit until the frontend says the drag ended (`Command::EndDrag`) or another edit comes.
//! Putting a whole part in place as the app restores it (`SetLayout`, the rules' `SetRules`) is not an edit.
//!
//! The view's way back (`ViewBack`) is not an edit (it changes nothing kept) and stays apart. Another recording
//! opened lets the journal go (what it holds is the recording before's).

use crate::Tick;
use crate::automation::{Rule, RuleState};
use crate::callouts::CalloutSet;
use crate::command::{Command, Keymap};
use crate::hints::Hint;
use crate::layout::Layout;
use crate::limits::MeasureSetup;
use crate::markers::MarkerSet;
use crate::mask::{MaskCmd, MaskFile};
use crate::pattern::{Pattern, PatternCmd, Stage};
use crate::protocols::ManualBus;
use crate::session::{Outcome, Session};
use crate::stats::{MeasureCmd, Scope};
use crate::text::tr;
use crate::time::TimeBase;

/// The most edits kept (the oldest let go).
pub const MAX: usize = 64;

/// The tools whose edits are undone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tool {
    Mask,
    Marks,
    Layout,
    Measures,
    Hints,
    Pattern,
    Rules,
    Decode,
    Note,
    Keys,
}

/// A tool's part as it was before an edit.
#[derive(Clone, Debug)]
pub enum Kept {
    Mask(Box<MaskFile>),
    Marks {
        markers: MarkerSet,
        callouts: CalloutSet,
    },
    Layout(Box<Layout>),
    Measures {
        lines: Option<Vec<String>>,
        setup: Box<MeasureSetup>,
    },
    Hints(Vec<Hint>),
    Pattern {
        pattern: Box<Pattern>,
        stages: Vec<Stage>,
        scope: Scope,
    },
    Rules {
        rules: Vec<Rule>,
        states: Vec<RuleState>,
    },
    /// the buses asked for by hand and the part's range analyzed alone
    Decode {
        manual: Vec<ManualBus>,
        range: Option<(Tick, Tick)>,
    },
    /// the number of the note an undo withdraws (a note added, or a withdrawal to withdraw in turn)
    Note(usize),
    Keys(Box<Keymap>),
}

impl Kept {
    pub fn tool(&self) -> Tool {
        match self {
            Kept::Mask(_) => Tool::Mask,
            Kept::Marks { .. } => Tool::Marks,
            Kept::Layout(_) => Tool::Layout,
            Kept::Measures { .. } => Tool::Measures,
            Kept::Hints(_) => Tool::Hints,
            Kept::Pattern { .. } => Tool::Pattern,
            Kept::Rules { .. } => Tool::Rules,
            Kept::Decode { .. } => Tool::Decode,
            Kept::Note(_) => Tool::Note,
            Kept::Keys(_) => Tool::Keys,
        }
    }
}

/// An edit as the journal keeps it.
#[derive(Clone, Debug)]
pub struct Edit {
    /// what it is called (a text key, `edit.what.*`)
    pub what: &'static str,
    /// the recording it was of (None: the rules, of none)
    pub generation: Option<u64>,
    pub kept: Kept,
}

/// The journal (`Session::edits`).
#[derive(Clone, Debug, Default)]
pub struct Edits {
    pub undo: Vec<Edit>,
    pub redo: Vec<Edit>,
    /// what the last edit recorded was a move of (a drag's next move of it not recorded again)
    moving: Option<Moving>,
}

/// A move that goes on over many commands (a drag).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Moving {
    Marker(crate::markers::MarkerId),
    Callout(crate::callouts::CalloutId),
    /// an analog lane's scale (by its line)
    Scale(String),
}

/// Whether a command edits a tool's part: the tool, what the edit is called, and the move it goes on with.
pub(crate) fn journaled(c: &Command) -> Option<(Tool, &'static str, Option<Moving>)> {
    use Command as C;
    use Tool as T;
    let plain = |t, w| Some((t, w, None));
    match c {
        C::MoveMarker { id, .. } => Some((T::Marks, "edit.what.move_marker", Some(Moving::Marker(*id)))),
        C::MoveCallout { id, .. }
        | C::PointCallout { id, .. }
        | C::ResizeCallout { id, .. }
        | C::PointCalloutArrow { id, .. } => Some((T::Marks, "edit.what.move_callout", Some(Moving::Callout(*id)))),
        C::AddMarker { .. } | C::AddSpanMarker { .. } => plain(T::Marks, "edit.what.add_marker"),
        C::RemoveMarker(_) => plain(T::Marks, "edit.what.remove_marker"),
        C::SnapMarker { .. } => plain(T::Marks, "edit.what.move_marker"),
        C::RenameMarker { .. } | C::SetMarkerNote { .. } | C::SetMarkerColor { .. } => {
            plain(T::Marks, "edit.what.marker")
        }
        C::AddCallout { .. } => plain(T::Marks, "edit.what.add_callout"),
        C::RemoveCallout(_) => plain(T::Marks, "edit.what.remove_callout"),
        C::SetCalloutText { .. }
        | C::SetCalloutColor { .. }
        | C::SetCalloutRange { .. }
        | C::AddCalloutArrows(_)
        | C::RemoveCalloutArrow { .. }
        | C::SetCalloutArrowColor { .. } => plain(T::Marks, "edit.what.callout"),
        C::Pattern(PatternCmd::Mark) => plain(T::Marks, "edit.what.mark_hits"),
        C::Persist(crate::persist::PersistCmd::Mask(m)) => match m {
            MaskCmd::Undo | MaskCmd::Redo | MaskCmd::Next | MaskCmd::Prev | MaskCmd::On(_) => None,
            _ => plain(T::Mask, "edit.what.mask"),
        },
        C::ScaleAnalog { key, .. } => Some((T::Layout, "edit.what.line_look", Some(Moving::Scale(key.clone())))),
        C::EditChannels {
            edit: crate::chantable::ChanEdit::Group(_),
            ..
        } => plain(T::Layout, "edit.what.rows"),
        C::RenameChannel { .. }
        | C::EditChannels { .. }
        | C::NameByRoles(_)
        | C::SetChannelColor { .. }
        | C::SetChannelHeight { .. }
        | C::SetLaneScale { .. }
        | C::HideChannel { .. }
        | C::SetGlitchFilter { .. }
        | C::SetAnalogRange { .. }
        | C::SetAnalogProbe { .. }
        | C::SetAnalogOffset { .. }
        | C::SetAnalogUnit { .. }
        | C::FitAnalog { .. }
        | C::Autoset => plain(T::Layout, "edit.what.line_look"),
        C::MoveRow { .. }
        | C::MoveChannels { .. }
        | C::MoveRowsBefore { .. }
        | C::AddGroup { .. }
        | C::RemoveGroup(_)
        | C::CollapseGroup { .. }
        | C::GroupClaim(_)
        | C::AddBus { .. }
        | C::RemoveBus(_)
        | C::SetBusRadix { .. } => plain(T::Layout, "edit.what.rows"),
        C::SetDerived { .. } => plain(T::Layout, "edit.what.threshold"),
        C::SetMath { .. } => plain(T::Layout, "edit.what.math"),
        C::Measure(m) => match m {
            MeasureCmd::Lines(_) | MeasureCmd::Line { .. } => plain(T::Measures, "edit.what.measure_lines"),
            MeasureCmd::Limit { .. } | MeasureCmd::LimitText { .. } | MeasureCmd::Setup(_) => {
                plain(T::Measures, "edit.what.limits")
            }
            MeasureCmd::Levels(_)
            | MeasureCmd::LineLevels { .. }
            | MeasureCmd::LineLevelsText { .. }
            | MeasureCmd::Shown { .. }
            | MeasureCmd::Show { .. }
            | MeasureCmd::Bus { .. }
            | MeasureCmd::Custom(_)
            | MeasureCmd::RemoveCustom(_) => plain(T::Measures, "edit.what.measure_items"),
            MeasureCmd::On(_)
            | MeasureCmd::Scope(_)
            | MeasureCmd::NextFail
            | MeasureCmd::PrevFail
            | MeasureCmd::ShowFail(_) => None,
        },
        C::AddHint(_) | C::RemoveHint(_) | C::ClearHints => plain(T::Hints, "edit.what.hints"),
        C::Pattern(p) => match p {
            PatternCmd::Run | PatternCmd::Next | PatternCmd::Prev | PatternCmd::Show(_) | PatternCmd::Mark => None,
            _ => plain(T::Pattern, "edit.what.pattern"),
        },
        C::Auto(a) => {
            use crate::automation::AutoCmd as A;
            match a {
                A::Add(_) | A::Replace { .. } | A::Remove(_) | A::Enable { .. } | A::Import(_) => {
                    plain(T::Rules, "edit.what.rules")
                }
                A::SetRules(_) | A::Export | A::ClearLog | A::SystemNotices(_) => None,
            }
        }
        C::AddManualBus(_) => plain(T::Decode, "edit.what.add_manual_bus"),
        C::RemoveManualBus(_) => plain(T::Decode, "edit.what.remove_manual_bus"),
        C::AnalyzeRange { .. } => plain(T::Decode, "edit.what.analysis_range"),
        C::AddNote { .. } | C::AddNoteAt { .. } => plain(T::Note, "edit.what.add_note"),
        C::BindKey { .. } | C::UnbindKey(_) => plain(T::Keys, "edit.what.keys"),
        _ => None,
    }
}

impl Edits {
    fn push(to: &mut Vec<Edit>, e: Edit) {
        to.push(e);
        if to.len() > MAX {
            to.remove(0);
        }
    }

    /// An edit made: kept to undo, what was undone let go. `moving`: a move that goes on (one edit while it does).
    pub(crate) fn made(&mut self, e: Edit, moving: Option<Moving>) {
        self.moving = moving;
        Self::push(&mut self.undo, e);
        self.redo.clear();
    }

    /// Whether a move continues the move recorded last (nothing to copy).
    pub(crate) fn goes_on(&self, moving: &Option<Moving>) -> bool {
        moving.is_some() && *moving == self.moving
    }

    /// A drag ended: its next move is another edit.
    pub(crate) fn drag_ended(&mut self) {
        self.moving = None;
    }

    /// How many edits of `tool` there are to undo and to do again.
    pub fn count(&self, tool: Tool) -> (usize, usize) {
        let n = |v: &[Edit]| v.iter().filter(|e| e.kept.tool() == tool).count();
        (n(&self.undo), n(&self.redo))
    }

    /// Everything let go (another recording).
    pub fn clear(&mut self) {
        *self = Edits::default();
    }
}

impl Session {
    /// A command, what it edits kept in the journal first (`Session::apply`); `Command::Undo` / `Redo`, the mask's
    /// own and `EndDrag` here.
    pub(crate) fn apply_journaled(&mut self, cmd: Command) -> Result<Outcome, String> {
        use crate::persist::PersistCmd;
        match cmd {
            Command::Undo => return self.undo_edit(None, true).map(|()| Outcome::None),
            Command::Redo => return self.undo_edit(None, false).map(|()| Outcome::None),
            Command::EndDrag => {
                self.edits.drag_ended();
                return Ok(Outcome::None);
            }
            Command::Persist(PersistCmd::Mask(m @ (MaskCmd::Undo | MaskCmd::Redo))) => {
                return self
                    .undo_edit(Some(Tool::Mask), m == MaskCmd::Undo)
                    .map(|()| Outcome::None);
            }
            _ => {}
        }
        let Some((tool, what, moving)) = journaled(&cmd) else {
            return self.apply_inner(cmd);
        };
        if self.edits.goes_on(&moving) {
            return self.apply_inner(cmd);
        }
        let generation = self.doc.as_ref().map(|d| d.generation);
        let before = self.kept(tool);
        let r = self.apply_inner(cmd);
        if r.is_ok()
            && let Some(kept) = before
            && self.changed(&kept)
        {
            let generation = if matches!(tool, Tool::Rules | Tool::Keys) {
                None
            } else {
                generation
            };
            // a note's undo withdraws the note added (the last), not the one before
            let kept = match tool {
                Tool::Note => self.kept(tool).unwrap_or(kept),
                _ => kept,
            };
            self.edits.made(Edit { what, generation, kept }, moving);
        }
        r
    }

    /// A tool's part as it is now (None: the markers' without a recording).
    fn kept(&self, tool: Tool) -> Option<Kept> {
        Some(match tool {
            Tool::Mask => Kept::Mask(Box::new(self.mask_file())),
            Tool::Marks => {
                let d = self.doc.as_ref()?;
                Kept::Marks {
                    markers: d.markers.clone(),
                    callouts: d.callouts.clone(),
                }
            }
            Tool::Layout => Kept::Layout(Box::new(self.layout.clone())),
            Tool::Measures => Kept::Measures {
                lines: self.measures.lines.clone(),
                setup: Box::new(self.measures.setup.clone()),
            },
            Tool::Hints => Kept::Hints(self.hints.clone()),
            Tool::Pattern => Kept::Pattern {
                pattern: Box::new(self.pattern.pattern.clone()),
                stages: self.pattern.stages.clone(),
                scope: self.pattern.scope,
            },
            Tool::Rules => Kept::Rules {
                rules: self.auto.rules.clone(),
                states: self.auto.states.clone(),
            },
            Tool::Decode => Kept::Decode {
                manual: self.manual.clone(),
                range: self.doc.as_ref()?.analysis_range,
            },
            Tool::Note => Kept::Note(self.doc.as_ref()?.notes.len()),
            Tool::Keys => Kept::Keys(Box::new(self.keymap.clone())),
        })
    }

    /// Whether the part kept before differs from the tool's now (the markers': always taken as changed).
    fn changed(&self, k: &Kept) -> bool {
        match k {
            Kept::Mask(f) => **f != self.mask_file(),
            Kept::Marks { .. } => true,
            Kept::Layout(l) => **l != self.layout,
            Kept::Measures { lines, setup } => *lines != self.measures.lines || **setup != self.measures.setup,
            Kept::Hints(h) => *h != self.hints,
            Kept::Pattern { pattern, stages, scope } => {
                **pattern != self.pattern.pattern || *stages != self.pattern.stages || *scope != self.pattern.scope
            }
            Kept::Rules { rules, .. } => *rules != self.auto.rules,
            Kept::Decode { manual, range } => {
                *manual != self.manual || Some(*range) != self.doc.as_ref().map(|d| d.analysis_range)
            }
            Kept::Note(n) => Some(*n) != self.doc.as_ref().map(|d| d.notes.len()),
            Kept::Keys(k) => **k != self.keymap,
        }
    }

    /// A part kept put back in place of the tool's now (what it was then returned, to go the other way).
    fn put_back(&mut self, k: Kept) -> Result<Kept, String> {
        if let Kept::Note(n) = k {
            // withdrawn by a note of its own, which the other way withdraws in turn
            let time = self.local_now().ok_or("no clock to write a note's time by")?;
            let d = self.doc.as_mut().ok_or("no recording open")?;
            return d.withdraw_note(n, &time).map(Kept::Note);
        }
        let tool = k.tool();
        let now = self.kept(tool).ok_or("no recording open")?;
        match k {
            Kept::Mask(f) => self.mask_put_back(&f),
            Kept::Marks { markers, callouts } => {
                let d = self.doc.as_mut().ok_or("no recording open")?;
                d.markers = markers;
                d.callouts = callouts;
                d.markers.dirty = true;
                if let TimeBase::Marker(id) = self.time_base
                    && d.markers.get(id).is_none()
                {
                    self.time_base = TimeBase::Start;
                }
            }
            Kept::Layout(l) => {
                self.apply_inner(Command::SetLayout(*l))?;
            }
            Kept::Measures { lines, setup } => {
                self.measures.lines = lines;
                self.apply_measure(MeasureCmd::Setup(*setup))?;
            }
            Kept::Hints(h) => {
                self.hints = h;
                if self.doc.is_some() {
                    self.hints_changed()?;
                }
            }
            Kept::Pattern { pattern, stages, scope } => {
                self.pattern.pattern = *pattern;
                self.pattern.stages = stages;
                self.pattern.scope = scope;
            }
            Kept::Rules { rules, states } => self.rules_put_back(rules, states),
            Kept::Decode { manual, range } => {
                self.manual = manual;
                let d = self.doc.as_mut().ok_or("no recording open")?;
                if d.analysis_range != range {
                    d.set_analysis_range(range);
                }
                self.decode_manual()?;
            }
            Kept::Note(_) => unreachable!("put back above"),
            Kept::Keys(k) => self.keymap = *k,
        }
        Ok(now)
    }

    /// The last edit (of `tool`, the mask's own buttons; else of any) undone (`undo`) or the one undone last done
    /// again.
    pub(crate) fn undo_edit(&mut self, tool: Option<Tool>, undo: bool) -> Result<(), String> {
        let lang = self.lang;
        let from = if undo { &self.edits.undo } else { &self.edits.redo };
        let Some(i) = from.iter().rposition(|e| tool.is_none_or(|t| e.kept.tool() == t)) else {
            let k = match (tool, undo) {
                (Some(_), true) => "mask.no_undo",
                (Some(_), false) => "mask.no_redo",
                (None, true) => "edit.no_undo",
                (None, false) => "edit.no_redo",
            };
            return Err(tr(k, lang).into());
        };
        let e = if undo {
            self.edits.undo.remove(i)
        } else {
            self.edits.redo.remove(i)
        };
        self.edits.moving = None;
        if let Some(g) = e.generation
            && self.doc.as_ref().map(|d| d.generation) != Some(g)
        {
            return Err(tr("edit.other_recording", lang).into());
        }
        let now = self.put_back(e.kept)?;
        let back = Edit {
            what: e.what,
            generation: e.generation,
            kept: now,
        };
        Edits::push(
            if undo {
                &mut self.edits.redo
            } else {
                &mut self.edits.undo
            },
            back,
        );
        Ok(())
    }

    /// The time now as the notes' log writes it: the frontend's clock (`clock`), else the system's (`native`).
    pub fn local_now(&self) -> Option<String> {
        if let Some(c) = self.clock {
            return Some(c());
        }
        #[cfg(feature = "native")]
        return Some(wireskein_io::attach::now_local());
        #[cfg(not(feature = "native"))]
        None
    }

    /// What the next undo would undo (the edit's name, in the session's language), if any.
    pub fn undo_name(&self) -> Option<&'static str> {
        self.edits.undo.last().map(|e| tr(e.what, self.lang))
    }

    /// What the next redo would do again, if any.
    pub fn redo_name(&self) -> Option<&'static str> {
        self.edits.redo.last().map(|e| tr(e.what, self.lang))
    }

    /// The undo's (`undo`) or the redo's button and menu item, with what it would undo or do again: "Undo: Move a
    /// marker", "元に戻す: マーカーの移動"; "Undo" alone when there is nothing.
    pub fn edit_label(&self, undo: bool) -> String {
        let (key, name) = if undo {
            ("edit.undo_short", self.undo_name())
        } else {
            ("edit.redo_short", self.redo_name())
        };
        let verb = tr(key, self.lang);
        match name {
            Some(n) => format!("{verb}: {n}"),
            None => verb.to_string(),
        }
    }
}
