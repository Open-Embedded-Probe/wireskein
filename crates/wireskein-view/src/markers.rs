//! Markers: as many as wanted, each a point or a span with a name, a note and a colour, kept in the recording's
//! `markers/markers.json` (wireskein-format §5.2) through wireskein-io.
//!
//! The markers of the part in view are edited here; those of the file's other parts are carried as they were read
//! and written back with them. Keys a marker has that this crate does not know stay as they are. The colour is kept
//! in the marker's `color` key ("#rrggbb"), which other readers pass over.

use crate::Tick;
use crate::layout::Rgba;
use serde::{Deserialize, Serialize};
use wireskein_io::j::J;

/// A marker's id in the session (not kept in the file).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct MarkerId(pub u32);

/// A marker of the part in view.
#[derive(Clone, Debug, PartialEq)]
pub struct Marker {
    pub id: MarkerId,
    pub name: String,
    pub note: String,
    pub color: Option<Rgba>,
    pub t: Tick,
    /// a span's end
    pub end: Option<Tick>,
    /// who placed it ("viewer" for one placed here)
    pub by: Option<String>,
    /// when it was placed (ISO 8601), as the file has it
    pub time: Option<String>,
    /// hidden in the viewer: not drawn, passed by "next marker", still listed (the file's `hidden`)
    pub hidden: bool,
    /// the channel it is on: framed there alone (the file's `line`, a name of the recording's); None: over every lane
    pub line: Option<String>,
    /// the keys this crate does not know, as read
    pub extra: Vec<(String, J)>,
}

impl Marker {
    /// A marker placed in the viewer at tick t.
    pub fn new(id: MarkerId, name: &str, t: Tick) -> Self {
        Marker {
            id,
            name: name.into(),
            note: String::new(),
            color: None,
            t,
            end: None,
            by: Some("viewer".into()),
            time: None,
            hidden: false,
            line: None,
            extra: vec![],
        }
    }
    /// The span it covers ([t, t] for a point).
    pub fn range(&self) -> (Tick, Tick) {
        let e = self.end.unwrap_or(self.t);
        (self.t.min(e), self.t.max(e))
    }

    /// From an entry of markers.json (None when it has no number t).
    pub fn from_j(id: MarkerId, m: &J) -> Option<Self> {
        let num = |v: &J| match v {
            J::Int(i) => Some(*i),
            J::Float(f) => Some(f.round() as i64),
            _ => None,
        };
        let t = num(m.get("t"))?;
        let mut extra = vec![];
        for (k, v) in m.items() {
            if !matches!(
                k.as_str(),
                "t" | "end" | "label" | "note" | "by" | "time" | "color" | "part" | "hidden" | "line"
            ) {
                extra.push((k.clone(), v.clone()));
            }
        }
        Some(Marker {
            id,
            name: m.get("label").s().unwrap_or("").into(),
            note: m.get("note").s().unwrap_or("").into(),
            color: m.get("color").s().and_then(Rgba::from_hex),
            t,
            end: num(m.get("end")),
            by: m.get("by").s().map(String::from),
            time: m.get("time").s().map(String::from),
            hidden: m.get("hidden") == &J::Bool(true),
            line: m.get("line").s().map(String::from),
            extra,
        })
    }

    /// As an entry of markers.json, of part `part` (when the file has several).
    pub fn to_j(&self, part: Option<usize>) -> J {
        let mut d: Vec<(String, J)> = vec![("t".into(), J::Int(self.t))];
        if let Some(e) = self.end.filter(|&e| e != self.t) {
            d.push(("end".into(), J::Int(e)));
        }
        d.push(("label".into(), J::from(self.name.as_str())));
        if !self.note.is_empty() {
            d.push(("note".into(), J::from(self.note.as_str())));
        }
        if let Some(b) = &self.by {
            d.push(("by".into(), J::from(b.as_str())));
        }
        if let Some(t) = &self.time {
            d.push(("time".into(), J::from(t.as_str())));
        }
        if let Some(c) = self.color {
            d.push(("color".into(), J::from(c.hex().as_str())));
        }
        if self.hidden {
            d.push(("hidden".into(), J::Bool(true)));
        }
        if let Some(l) = &self.line {
            d.push(("line".into(), J::from(l.as_str())));
        }
        if let Some(p) = part {
            d.push(("part".into(), J::Int(p as i64)));
        }
        d.extend(self.extra.iter().cloned());
        J::Dict(d)
    }
}

/// The markers of the part in view, and those of the other parts as read.
#[derive(Clone, Debug, Default)]
pub struct MarkerSet {
    items: Vec<Marker>,
    next: u32,
    /// the file's markers of other parts, written back as they are
    pub others: Vec<J>,
    /// changed since read or kept
    pub dirty: bool,
}

impl MarkerSet {
    /// The markers of a file (its markers.json's entries) for part `part`.
    pub fn from_file(entries: &[J], part: usize) -> Self {
        let mut s = MarkerSet::default();
        for m in entries {
            let p = m.get("part").i().unwrap_or(0) as usize;
            if p == part {
                let id = s.fresh();
                if let Some(mk) = Marker::from_j(id, m) {
                    s.items.push(mk);
                }
            } else {
                s.others.push(m.clone());
            }
        }
        s.sort();
        s
    }
    fn fresh(&mut self) -> MarkerId {
        self.next += 1;
        MarkerId(self.next)
    }
    fn sort(&mut self) {
        self.items.sort_by_key(|m| (m.t, m.id));
    }
    /// The markers in time order.
    pub fn iter(&self) -> impl Iterator<Item = &Marker> {
        self.items.iter()
    }
    pub fn len(&self) -> usize {
        self.items.len()
    }
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }
    pub fn get(&self, id: MarkerId) -> Option<&Marker> {
        self.items.iter().find(|m| m.id == id)
    }
    /// A marker changed in place (kept in time order).
    pub fn edit(&mut self, id: MarkerId, f: impl FnOnce(&mut Marker)) -> bool {
        let Some(m) = self.items.iter_mut().find(|m| m.id == id) else {
            return false;
        };
        f(m);
        self.dirty = true;
        self.sort();
        true
    }
    /// A new marker at tick t (named `M<n>` when no name is given); its id.
    pub fn add(&mut self, name: Option<&str>, t: Tick, end: Option<Tick>) -> MarkerId {
        let id = self.fresh();
        let name = name
            .map(String::from)
            .unwrap_or_else(|| format!("M{}", self.items.len() + 1));
        let mut m = Marker::new(id, &name, t);
        m.end = end;
        self.items.push(m);
        self.dirty = true;
        self.sort();
        id
    }
    pub fn remove(&mut self, id: MarkerId) -> bool {
        let n = self.items.len();
        self.items.retain(|m| m.id != id);
        self.dirty |= n != self.items.len();
        n != self.items.len()
    }
    /// The first marker after tick t (or before it, backwards).
    pub fn next_from(&self, t: Tick, forward: bool) -> Option<&Marker> {
        if forward {
            self.items.iter().find(|m| m.t > t)
        } else {
            self.items.iter().rev().find(|m| m.t < t)
        }
    }
    /// The stretch a marker stands for: a span's own; a point's up to the next marker's start (the first one after
    /// its tick), else up to `end` (the recording's): markers read as dividers without a kind of their own.
    pub fn stretch(&self, id: MarkerId, end: Tick) -> Option<(Tick, Tick)> {
        let m = self.get(id)?;
        let (a, b) = m.range();
        if b > a {
            return Some((a, b));
        }
        let next = self.items.iter().map(|o| o.t).find(|&t| t > a).unwrap_or(end);
        Some((a, next.max(a)))
    }
    /// How many are hidden.
    pub fn n_hidden(&self) -> usize {
        self.items.iter().filter(|m| m.hidden).count()
    }
    /// Every marker as markers.json's entries: those of this part (`part` given when the file has several parts),
    /// then the others as read.
    pub fn to_file(&self, part: Option<usize>) -> Vec<J> {
        let mut out: Vec<J> = self.items.iter().map(|m| m.to_j(part)).collect();
        out.extend(self.others.iter().cloned());
        out
    }
}

/// A note of the recording's log (`notes/NNNN.json`, append-only: wireskein-format §5).
#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub time: String,
    /// its content as text (a JSON value other than a string written as JSON)
    pub text: String,
    pub raw: J,
}

impl Note {
    pub fn from_j(n: &J) -> Note {
        let c = n.get("content");
        Note {
            time: n.get("time").s().unwrap_or("").into(),
            text: c.s().map(String::from).unwrap_or_else(|| c.dumps()),
            raw: n.clone(),
        }
    }

    /// The number of the note this one withdraws (`{"kind": "withdraw", "note": N}`: an edit undone; notes are
    /// never rewritten nor removed, wireskein-format §5), if it is one.
    pub fn withdraws(&self) -> Option<usize> {
        (self.raw.get("kind").s() == Some("withdraw"))
            .then(|| self.raw.get("note").i())
            .flatten()
            .and_then(|n| usize::try_from(n).ok())
            .filter(|&n| n >= 1)
    }
}

/// Which of the notes (in their numbers' order) are withdrawn: named by a later withdrawal that stands itself (one
/// withdrawn again puts its note back). The withdrawals themselves are `Note::withdraws`.
pub fn withdrawn(notes: &[Note]) -> Vec<bool> {
    let mut out = vec![false; notes.len()];
    for i in (0..notes.len()).rev() {
        if out[i] {
            continue;
        }
        if let Some(n) = notes[i].withdraws()
            && n - 1 < i
        {
            out[n - 1] = true;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markers_round_trip_their_unknown_keys_and_other_parts() {
        let entries = vec![
            J::parse(r#"{"t": 10, "end": 20, "label": "a", "note": "n", "by": "tool", "x": 1, "part": 0}"#).unwrap(),
            J::parse(r#"{"t": 5, "label": "b", "part": 1}"#).unwrap(),
            J::parse(r##"{"t": 3, "label": "c", "color": "#ff0000"}"##).unwrap(),
        ];
        let mut s = MarkerSet::from_file(&entries, 0);
        assert_eq!(s.len(), 2);
        assert_eq!(s.others.len(), 1);
        let first = s.iter().next().unwrap();
        assert_eq!((first.name.as_str(), first.t), ("c", 3));
        assert_eq!(first.color, Some(Rgba([255, 0, 0, 255])));
        let id = s.add(None, 7, None);
        assert_eq!(s.get(id).unwrap().name, "M3");
        let out = s.to_file(Some(0));
        assert_eq!(out.len(), 4);
        let a = out.iter().find(|m| m.get("label").s() == Some("a")).unwrap();
        assert_eq!(a.get("x"), &J::Int(1));
        assert_eq!(a.get("end"), &J::Int(20));
        assert_eq!(s.next_from(7, true).unwrap().name, "a");
        assert_eq!(s.next_from(7, false).unwrap().name, "c");
        // a point reads up to the next marker, the last one to the end; a span is its own
        let c = s.iter().next().unwrap().id;
        assert_eq!(s.stretch(c, 100), Some((3, 7)));
        assert_eq!(s.stretch(id, 100), Some((7, 10)));
        let a = s.iter().find(|m| m.name == "a").unwrap().id;
        assert_eq!(s.stretch(a, 100), Some((10, 20)));
        // hidden is kept in the file, and only when set
        s.edit(c, |m| m.hidden = true);
        assert_eq!(s.n_hidden(), 1);
        let out = s.to_file(None);
        let back = MarkerSet::from_file(&out, 0);
        assert_eq!(
            back.iter()
                .filter(|m| m.hidden)
                .map(|m| m.name.as_str())
                .collect::<Vec<_>>(),
            ["c"]
        );
        assert!(
            !out.iter()
                .find(|m| m.get("label").s() == Some("a"))
                .unwrap()
                .has("hidden")
        );
    }
}
