//! The waveform's menu (a right click, a finger held still): its entries, and the place it was opened at.
//!
//! The menu carries its place: the tick and the line under the pointer when it opened. An entry that means "here"
//! (a cursor, a marker, a callout) is the command with that place written into it, not one that asks the session
//! where the pointer is as it is run: by then the pointer is on the menu (a web page has told the session it left
//! the waveform), and "here" used to become the middle of the view.

use serde::Serialize;

use crate::Tick;
use crate::command::{Command, Cursor, ViewId};
use crate::layout::LaneKind;
use crate::session::Session;

/// Where on a waveform a menu was opened.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct At {
    /// the tick under the pointer (between samples as the pointer is; a command snaps it as it snaps any)
    pub t: f64,
    /// the digital line of the lane under it
    pub line: Option<usize>,
    /// the bus's row under it (`rows`): its claim and its place among the bus's rows (`rows::rows_of`)
    pub row: Option<(usize, usize)>,
}

/// An entry of the menu.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct MenuItem {
    /// the catalogue's id (`command::info`), or a text key for an entry that is no catalogue command
    pub id: &'static str,
    pub label: String,
    /// the first key bound to it
    pub keys: Option<String>,
    /// what choosing it sends; None: nothing to do here now (drawn as one that cannot be chosen)
    pub cmd: Option<Command>,
}

/// The menu of a waveform view.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct WaveMenu {
    /// where it was opened (None: not over the plot, e.g. on a label; "here" is then the view's middle)
    pub at: Option<At>,
    pub items: Vec<MenuItem>,
}

/// The entries, in the menu's order.
const IDS: &[&str] = &[
    "cursor.a",
    "cursor.b",
    "cursor.clear",
    "marker.add",
    "callout.add",
    "callout.add_range",
    "view.zoom_range",
    "range.clear",
    "marker.from_range",
    "range.narrow",
    "range.whole",
    "analysis.range",
    "export.range",
    "range.open_tab",
    "range.crop",
    "range.delete_before",
    "range.delete_after",
    "range.crop_view",
    "export.csv",
    "export.png",
    "view.fit",
    "view.add",
];

impl Session {
    /// The place of a point of view `view`: `x` from the plot's left edge, `lane_y` down the lanes (their scroll
    /// added). None outside the plot's width.
    pub fn place_at(&self, view: ViewId, x: f32, lane_y: f32) -> Option<At> {
        let vp = self.view_by(view)?.vp;
        if !(0.0..=vp.width).contains(&x) {
            return None;
        }
        let line = match self.hover_at(vp.t_of(x), lane_y) {
            Command::Hover { line, .. } => line,
            _ => None,
        };
        // a bus's row under it: the menu hides it
        let row = self.lane_at(lane_y).and_then(|(l, _)| {
            let (LaneKind::Ann { claim, .. } | LaneKind::Bits { claim }) = l.kind else {
                return None;
            };
            let c = self.analysis()?.claims.get(claim)?;
            let n = crate::rows::rows_of(c).iter().position(|r| r.key == l.row)?;
            Some((claim, n))
        });
        Some(At {
            t: vp.t_of(x),
            line,
            row,
        })
    }

    /// The command of a catalogue id chosen from a menu opened at `at`: one that means "here" has the place written
    /// in; any other is `command_for`'s.
    pub fn command_at(&self, id: &str, at: Option<At>) -> Option<Command> {
        let Some(at) = at else {
            return self.command_for(id);
        };
        let d = self.doc.as_ref()?;
        let (lo, hi) = d.bounds();
        let t = (at.t.round() as Tick).clamp(lo, hi);
        Some(match id {
            "cursor.a" => Command::SetCursor { which: Cursor::A, t },
            "cursor.b" => Command::SetCursor { which: Cursor::B, t },
            "marker.add" => Command::AddMarker { t: Some(t), name: None },
            "callout.add" => Command::AddCallout {
                t: Some(t),
                line: at.line.and_then(|i| Some(d.lines.get(i)?.name.clone())),
                text: String::new(),
                range: None,
            },
            _ => return self.command_for(id),
        })
    }

    /// The menu of a waveform opened at `at`.
    pub fn wave_menu(&self, at: Option<At>) -> WaveMenu {
        let mut items: Vec<MenuItem> = IDS
            .iter()
            // (a callout over the range: only with a range)
            .filter(|id| **id != "callout.add_range" || self.selection.is_some())
            .map(|id| MenuItem {
                id,
                label: crate::command::info(id)
                    .map(|c| c.label(self.lang))
                    .unwrap_or(id)
                    .to_string(),
                keys: self.keymap.keys_of(id).first().map(|k| k.to_string()),
                cmd: self.command_at(id, at),
            })
            .collect();
        if let Some((t0, t1)) = self.selection {
            items.push(MenuItem {
                id: "ui.span_marker",
                label: crate::text::tr("ui.span_marker", self.lang).to_string(),
                keys: None,
                cmd: Some(Command::AddSpanMarker { t0, t1, name: None }),
            });
        }
        // over a bus's row: the row hidden (its eye's press)
        if let Some((claim, n)) = at.and_then(|a| a.row)
            && let Some(c) = self.analysis().and_then(|a| a.claims.get(claim))
            && let Some(r) = crate::rows::rows_of(c).get(n)
        {
            items.push(MenuItem {
                id: "lanes.row_hide",
                label: crate::command::info("lanes.row_hide")
                    .map(|c| c.label(self.lang))
                    .unwrap_or("lanes.row_hide")
                    .to_string(),
                keys: None,
                cmd: Some(Command::HideRow {
                    claim,
                    row: r.key.clone(),
                    hidden: true,
                }),
            });
        }
        WaveMenu { at, items }
    }
}
