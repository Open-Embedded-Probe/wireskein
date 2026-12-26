//! How a results list is told what to show (docs/design.md §6), in steps where there was one drop-down of every
//! bus × layer: the buses as chips in a row (the line of results' chips: the same words, the same order), the
//! layers of the bus chosen as a few buttons, and, only when the analysis has candidates beside the buses it is
//! sure of, a switch between the two. What is chosen is always in words ([`ListPick::said`]). A row too narrow for
//! the chips keeps those that fit and the one chosen, the rest under "N more" ([`fit_chips`]): there every bus is
//! listed and narrowed by words ([`ListPick::matching`]).
//!
//! The model is worked out from the list and the analysis ([`Session::list_pick`]); each press is
//! `Command::ListShow`, and a chip of the line of results (`Command::ShowSummaryTarget`) chooses the same bus.

use crate::Session;
use crate::analysis::{Claim, Verdict};
use crate::command::Command;
use crate::lane_info::layer_name;
use crate::list::ListId;
use crate::plan::fill;
use crate::summary::Level;
use crate::text::tr;
use serde::Serialize;

/// A bus to choose, as a chip.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PickBus {
    /// its index in the analysis's claims
    pub claim: usize,
    /// as the line of results writes it: "SPI 50 kHz · 4 transfers" (`results::BusRow::chip`)
    pub chip: String,
    /// its lines and speed, said under the pointer and in the list of all: "D3 D4 D5 D6 · 50 kHz"
    pub lines: String,
    pub level: Level,
    /// what is to be looked at: errors, stretches not read (None: nothing)
    pub warn: Option<String>,
    /// one the analysis is sure of (false: a candidate)
    pub sure: bool,
    /// the one the list shows
    pub on: bool,
    /// what a press sends: the bus's layer of the name shown now when it has one, else its first
    pub cmd: Command,
}

/// A layer of the bus chosen, as a button.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PickLayer {
    pub layer: usize,
    /// "transfers", "words D4" (the line where another layer has the name)
    pub name: String,
    /// its rows
    pub count: usize,
    pub on: bool,
    pub cmd: Command,
}

/// A side of the switch between the buses the analysis is sure of and its candidates.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PickSide {
    /// "Confirmed 3", "Candidates 2"
    pub label: String,
    pub sure: bool,
    pub on: bool,
    /// what a press sends: the side's first bus
    pub cmd: Command,
}

/// A side of the switch between the two ways a bus's reading is read: a table of rows, or its bytes as text.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct PickMode {
    /// "table" or "text"
    pub id: &'static str,
    /// "Table", "Text"
    pub label: String,
    /// what this way of reading is, in a sentence; where it cannot be chosen, why
    pub tip: String,
    pub on: bool,
    pub enabled: bool,
    pub cmd: Command,
}

/// What a results list offers to choose from, and what is chosen.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ListPick {
    pub list: ListId,
    /// the switch (empty: the analysis has only buses it is sure of, or only candidates)
    pub sides: Vec<PickSide>,
    /// every bus, in the analysis's order (the line of results'); the row shows those of the side chosen
    /// (`PickBus::sure` as `sure`), the list of all every one
    pub buses: Vec<PickBus>,
    /// the side shown: the buses it is sure of, or the candidates
    pub sure: bool,
    /// the layers of the bus chosen
    pub layers: Vec<PickLayer>,
    /// after the bus and the layer, how it is read: as a table of rows, or as text ("Text" not enabled, and saying
    /// why, for a bus whose reading has no bytes)
    pub modes: Vec<PickMode>,
    /// it is read as text now (the list's choice, and a bus with bytes): the frontend draws the list's terminal
    /// (`term`) in the place of the table; the layers do not apply then
    pub text: bool,
    /// the terminal the text is read in (`Session::list_terminal`)
    pub term: Option<crate::terminal::TermId>,
    /// what is chosen, in words: "SPI 50 kHz · 4 transfers — words D4"
    pub said: String,
    /// "{n} more" with {n} to fill (the chips that found no room: `fit_chips`), and the words over the list of all
    pub more: String,
    pub filter_hint: String,
}

impl ListPick {
    /// The buses of the side shown, by their indices in `buses`: the chips of the row.
    pub fn row(&self) -> Vec<usize> {
        (0..self.buses.len())
            .filter(|i| self.buses[*i].sure == self.sure)
            .collect()
    }
    /// The buses the words typed match (every word in its chip or its lines, whatever the case), by their indices
    /// in `buses`: the list of all, narrowed. No word: all.
    pub fn matching(&self, typed: &str) -> Vec<usize> {
        let words: Vec<String> = typed.split_whitespace().map(|w| w.to_lowercase()).collect();
        (0..self.buses.len())
            .filter(|i| {
                let b = &self.buses[*i];
                let text = format!("{} {}", b.chip, b.lines).to_lowercase();
                words.iter().all(|w| text.contains(w))
            })
            .collect()
    }
    /// "3 more".
    pub fn more_text(&self, n: usize) -> String {
        fill(&self.more, &[("n", n.to_string())])
    }
}

/// The chips shown in a row `room` wide (`chips`: each one's width with the gap after it; `more`: the width of
/// "N more"): all when they fit; else those that fit from the left beside "N more", the one chosen (`on`, an index
/// of `chips`) always among them, in their order. What is shown, and how many are not.
pub fn fit_chips(room: f32, chips: &[f32], more: f32, on: Option<usize>) -> (Vec<usize>, usize) {
    if chips.iter().sum::<f32>() <= room {
        return ((0..chips.len()).collect(), 0);
    }
    let on = on.filter(|i| *i < chips.len());
    let mut left = room - more - on.map(|i| chips[i]).unwrap_or(0.0);
    let mut shown: Vec<usize> = vec![];
    // (from the left without a gap: the first that does not fit ends them, but for the one chosen)
    let mut open = true;
    for (i, w) in chips.iter().enumerate() {
        if Some(i) == on {
            shown.push(i);
        } else if open && left >= *w {
            left -= *w;
            shown.push(i);
        } else {
            open = false;
        }
    }
    let n = chips.len() - shown.len();
    (shown, n)
}

fn sure(c: &Claim) -> bool {
    matches!(c.verdict, Verdict::Confirmed | Verdict::Declared)
}

/// A layer's name among its claim's: the layer in words, its line after it where another has the name.
fn layer_label(c: &Claim, layer: usize, lang: crate::text::Lang) -> String {
    let Some(l) = c.layers.get(layer) else {
        return String::new();
    };
    let mut s = layer_name(&l.name, lang);
    let pin = l.pin.as_deref();
    if let Some(p) = pin.filter(|_| c.layers.iter().any(|o| o.name == l.name && o.pin.as_deref() != pin)) {
        s += " ";
        s += p;
    }
    s
}

impl Session {
    /// What list `id` offers to choose from and what it shows (None: no such list, no analysis, no bus with a
    /// layer).
    pub fn list_pick(&self, id: ListId) -> Option<ListPick> {
        let lang = self.lang;
        let m = self.list(id)?;
        let a = self.analysis().filter(|a| !a.claims.is_empty())?;
        let hz = self.doc.as_ref().map(|d| d.tick_hz);
        let now = m.claim.min(a.claims.len() - 1);
        let now_name = a.claims[now]
            .layers
            .get(m.layer)
            .map(|l| (l.name.clone(), l.pin.clone()));
        // a bus pressed shows its layer of the kind shown now (the bytes of one UART, then of another), else its
        // first
        let show = |claim: usize| {
            let c = &a.claims[claim];
            let same = now_name
                .as_ref()
                .and_then(|(n, p)| {
                    let named = |l: &&crate::analysis::Layer| l.name == *n;
                    c.layers
                        .iter()
                        .position(|l| l.name == *n && l.pin == *p)
                        .or_else(|| c.layers.iter().position(|l| named(&l)))
                })
                .unwrap_or(0);
            Command::ListShow {
                list: id,
                claim,
                layer: if claim == now { m.layer } else { same },
            }
        };
        let buses: Vec<PickBus> = a
            .claims
            .iter()
            .enumerate()
            .filter(|(_, c)| !c.layers.is_empty())
            .map(|(i, c)| {
                let row = crate::results::bus_row(i, c, hz, &self.layout, lang);
                PickBus {
                    claim: i,
                    chip: row.chip(),
                    lines: row.lines,
                    level: row.level,
                    warn: row.warn,
                    sure: sure(c),
                    on: i == now,
                    cmd: show(i),
                }
            })
            .collect();
        if buses.is_empty() {
            return None;
        }
        let side = buses.iter().find(|b| b.on).map(|b| b.sure).unwrap_or(buses[0].sure);
        let count = |s: bool| buses.iter().filter(|b| b.sure == s).count();
        let sides = if count(true) > 0 && count(false) > 0 {
            [(true, "pick.sure"), (false, "pick.candidates")]
                .into_iter()
                .filter_map(|(s, key)| {
                    Some(PickSide {
                        label: format!("{} {}", tr(key, lang), count(s)),
                        sure: s,
                        on: s == side,
                        cmd: buses.iter().find(|b| b.sure == s)?.cmd.clone(),
                    })
                })
                .collect()
        } else {
            vec![]
        };
        let c = &a.claims[now];
        let layers: Vec<PickLayer> = c
            .layers
            .iter()
            .enumerate()
            .map(|(i, l)| PickLayer {
                layer: i,
                name: layer_label(c, i, lang),
                count: l.len(),
                on: i == m.layer,
                cmd: Command::ListShow {
                    list: id,
                    claim: now,
                    layer: i,
                },
            })
            .collect();
        // text: the bus's bytes run together, where its reading has any
        let has_text = crate::terminal::sources(a)
            .iter()
            .any(|(s, _)| *s == crate::terminal::TermSource::Claim(now));
        let term = self.list_terminal(id);
        let text = m.text && has_text && term.is_some();
        let mode = |id_: &'static str, on: bool, enabled: bool, tip: &'static str| PickMode {
            id: id_,
            label: tr(if id_ == "text" { "mode.text" } else { "mode.table" }, lang).to_string(),
            tip: tr(tip, lang).to_string(),
            on,
            enabled,
            cmd: Command::ListText {
                list: id,
                on: id_ == "text",
            },
        };
        let modes = vec![
            mode("table", !text, true, "mode.table_tip"),
            mode(
                "text",
                text,
                has_text,
                if has_text { "mode.text_tip" } else { "mode.text_none" },
            ),
        ];
        let chip = buses.iter().find(|b| b.on).map(|b| b.chip.clone()).unwrap_or_default();
        let layer = layers.iter().find(|l| l.on).map(|l| l.name.clone()).unwrap_or_default();
        Some(ListPick {
            list: id,
            sides,
            buses,
            sure: side,
            layers,
            said: if text {
                format!("{chip} — {}", tr("mode.text", lang))
            } else {
                format!("{chip} — {layer}")
            },
            modes,
            text,
            term,
            more: tr("pick.more", lang).to_string(),
            filter_hint: tr("pick.filter", lang).to_string(),
        })
    }

    /// The layer after (`step` 1) or before (-1) the one list `id` shows, of its bus, around at the ends: what
    /// "next layer" sends.
    pub fn list_layer_step(&self, id: ListId, step: i32) -> Option<Command> {
        let p = self.list_pick(id)?;
        let n = p.layers.len() as i32;
        let at = p.layers.iter().position(|l| l.on)? as i32;
        p.layers.get((at + step).rem_euclid(n) as usize).map(|l| l.cmd.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::fit_chips;

    #[test]
    fn the_chips_that_fit_and_the_one_chosen() {
        let w = [100.0, 100.0, 100.0, 100.0, 100.0];
        // all fit: all, none under "more"
        assert_eq!(fit_chips(500.0, &w, 60.0, Some(4)), (vec![0, 1, 2, 3, 4], 0));
        // not all: from the left beside "N more"
        assert_eq!(fit_chips(499.0, &w, 60.0, None), (vec![0, 1, 2, 3], 1));
        assert_eq!(fit_chips(300.0, &w, 60.0, None), (vec![0, 1], 3));
        // the one chosen is always among them, in its place
        assert_eq!(fit_chips(300.0, &w, 60.0, Some(4)), (vec![0, 4], 3));
        assert_eq!(fit_chips(300.0, &w, 60.0, Some(0)), (vec![0, 1], 3));
        assert_eq!(fit_chips(300.0, &w, 60.0, Some(1)), (vec![0, 1], 3));
        // no room at all: the one chosen alone (cut by the frontend), else none
        assert_eq!(fit_chips(50.0, &w, 60.0, Some(2)), (vec![2], 4));
        assert_eq!(fit_chips(50.0, &w, 60.0, None), (vec![], 5));
        // a wide one ends those taken from the left: no narrower one after it jumps the order
        assert_eq!(fit_chips(260.0, &[100.0, 300.0, 50.0], 60.0, None), (vec![0], 2));
        assert_eq!(fit_chips(100.0, &[], 60.0, Some(3)), (vec![], 0));
    }
}
