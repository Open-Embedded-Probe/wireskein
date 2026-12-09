//! The edits undone and done again across the tools (`Command::Undo` / `Redo`, Ctrl+Z / Ctrl+Shift+Z; gui study
//! §18.129): one journal of what was edited, in order, so the last edit is undone whichever tool made it. Each tool
//! keeps what it was before in its own way; the journal holds which tool and, for the markers and the callouts, what
//! they were:
//! - the mask: its own `mask::History` (what of it is kept with the recording); the journal only says "the mask",
//!   and its own *Undo* / *Redo* move its entry here too, so both ways stay in one order;
//! - the markers and the callouts: both as they were before the edit (a few hundred at most: copied whole). A drag's
//!   moves of one marker or callout come as many commands; one after another on the same one are one edit (two drags of
//!   it with no other edit between them too: no command says a drag ended).
//!
//! The view's way back (`ViewBack`) is not an edit (it changes nothing kept) and stays apart. Another recording
//! opened lets the journal go (what it holds is the recording before's).

use crate::callouts::CalloutSet;
use crate::command::Command;
use crate::markers::MarkerSet;
use crate::mask::MaskCmd;
use crate::session::{Outcome, Session};
use crate::text::tr;
use crate::time::TimeBase;

/// The most edits kept (the oldest let go).
pub const MAX: usize = 64;

/// An edit as the journal keeps it.
#[derive(Clone, Debug)]
pub enum Edit {
    /// the mask (what it was is in `mask::History`)
    Mask,
    /// the markers and the callouts as they were (on the recording of that generation)
    Marks {
        generation: u64,
        markers: MarkerSet,
        callouts: CalloutSet,
    },
}

impl Edit {
    fn is_mask(&self) -> bool {
        matches!(self, Edit::Mask)
    }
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
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Moving {
    Marker(crate::markers::MarkerId),
    Callout(crate::callouts::CalloutId),
}

/// Whether a command edits the markers or the callouts (what is copied before it), and the move it goes on with.
pub(crate) fn marks_edit(c: &Command) -> Option<Option<Moving>> {
    use Command as C;
    Some(match c {
        C::MoveMarker { id, .. } => Some(Moving::Marker(*id)),
        C::MoveCallout { id, .. }
        | C::PointCallout { id, .. }
        | C::ResizeCallout { id, .. }
        | C::PointCalloutArrow { id, .. } => Some(Moving::Callout(*id)),
        C::AddMarker { .. }
        | C::AddSpanMarker { .. }
        | C::RemoveMarker(_)
        | C::RenameMarker { .. }
        | C::SetMarkerNote { .. }
        | C::SetMarkerColor { .. }
        | C::SnapMarker { .. }
        | C::AddCallout { .. }
        | C::SetCalloutText { .. }
        | C::SetCalloutColor { .. }
        | C::SetCalloutRange { .. }
        | C::RemoveCallout(_)
        | C::AddCalloutArrows(_)
        | C::RemoveCalloutArrow { .. }
        | C::SetCalloutArrowColor { .. } => None,
        _ => return None,
    })
}

impl Edits {
    fn push_undo(&mut self, e: Edit) {
        self.undo.push(e);
        if self.undo.len() > MAX {
            self.undo.remove(0);
        }
    }

    /// An edit made: kept to undo, what was undone let go. `moving`: a move that goes on (one edit while it does).
    pub(crate) fn made(&mut self, e: Edit, moving: Option<Moving>) {
        if moving.is_some() && moving == self.moving {
            return;
        }
        self.moving = moving;
        self.push_undo(e);
        self.redo.clear();
    }

    /// Whether `c`, a marks edit going on with `moving`, continues the move recorded last (nothing to copy).
    pub(crate) fn goes_on(&self, moving: Option<Moving>) -> bool {
        moving.is_some() && moving == self.moving
    }

    /// The mask's edit undone by its own button: its entry moved to be done again.
    pub(crate) fn mask_undone(&mut self) {
        if let Some(i) = self.undo.iter().rposition(Edit::is_mask) {
            self.undo.remove(i);
        }
        self.redo.push(Edit::Mask);
        self.moving = None;
    }

    /// The mask's edit done again by its own button.
    pub(crate) fn mask_redone(&mut self) {
        if let Some(i) = self.redo.iter().rposition(Edit::is_mask) {
            self.redo.remove(i);
        }
        self.push_undo(Edit::Mask);
        self.moving = None;
    }

    /// Everything let go (another recording).
    pub fn clear(&mut self) {
        *self = Edits::default();
    }
}

impl Session {
    /// A command, what it edits kept in the journal first (`Session::apply`); `Command::Undo` / `Redo` here.
    pub(crate) fn apply_journaled(&mut self, cmd: Command) -> Result<Outcome, String> {
        match cmd {
            Command::Undo => return self.undo_edit(true).map(|()| Outcome::None),
            Command::Redo => return self.undo_edit(false).map(|()| Outcome::None),
            _ => {}
        }
        let Some(moving) = marks_edit(&cmd) else {
            return self.apply_inner(cmd);
        };
        let before = if self.edits.goes_on(moving) {
            None
        } else {
            self.doc.as_ref().map(|d| Edit::Marks {
                generation: d.generation,
                markers: d.markers.clone(),
                callouts: d.callouts.clone(),
            })
        };
        let r = self.apply_inner(cmd);
        if r.is_ok()
            && let Some(e) = before
        {
            self.edits.made(e, moving);
        }
        r
    }

    /// The last edit undone (`undo`) or the one undone last done again.
    fn undo_edit(&mut self, undo: bool) -> Result<(), String> {
        let last = if undo {
            self.edits.undo.last()
        } else {
            self.edits.redo.last()
        };
        match last {
            None => Err(tr(if undo { "edit.no_undo" } else { "edit.no_redo" }, self.lang).into()),
            Some(Edit::Mask) => {
                let r = self.apply_mask(if undo { MaskCmd::Undo } else { MaskCmd::Redo });
                if r.is_err() {
                    // the mask kept nothing of it (let go past its own most): its entry too
                    if undo {
                        &mut self.edits.undo
                    } else {
                        &mut self.edits.redo
                    }
                    .pop();
                }
                r
            }
            Some(Edit::Marks { .. }) => {
                let lang = self.lang;
                let (from, to) = if undo {
                    (&mut self.edits.undo, &mut self.edits.redo)
                } else {
                    (&mut self.edits.redo, &mut self.edits.undo)
                };
                let Some(Edit::Marks {
                    generation,
                    markers,
                    callouts,
                }) = from.pop()
                else {
                    unreachable!("the last is the markers'")
                };
                let Some(d) = self.doc.as_mut().filter(|d| d.generation == generation) else {
                    return Err(tr("edit.other_recording", lang).into());
                };
                let was = Edit::Marks {
                    generation,
                    markers: std::mem::replace(&mut d.markers, markers),
                    callouts: std::mem::replace(&mut d.callouts, callouts),
                };
                d.markers.dirty = true;
                if let TimeBase::Marker(id) = self.time_base
                    && d.markers.get(id).is_none()
                {
                    self.time_base = TimeBase::Start;
                }
                to.push(was);
                if to.len() > MAX {
                    to.remove(0);
                }
                self.edits.moving = None;
                Ok(())
            }
        }
    }
}
