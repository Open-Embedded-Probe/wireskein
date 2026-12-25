//! What is kept of a bus by its place among the analysis's claims goes with the bus into the next reading.
//!
//! A results list, a terminal, a measured bus, a condition of the pattern and the bus chosen name their bus by its
//! place (`claim`), as the frontends and the commands do. Another reading (a range narrowed to, a
//! hint, another capture of the same lines) has other places: the second bus of the whole recording is the first of a
//! range the first one is silent in. So as a reading takes the place of the one before, each place is put to where
//! the same bus is now: its protocol, its lines, and which of those alike it is.
//!
//! A bus the new reading has not is remembered: its holders get a place past every claim ([`AWAY`] and up, where no
//! reading has one: they show nothing), and find it again in a later reading that has it. A results list shows
//! another bus meanwhile (`ListModel::away`).
//!
//! The buses hidden are kept by what they are (`Layout::hidden_buses`), in the recording's file and the settings too;
//! their places are found in each reading (`Layout::find_hidden`). The buses measured are kept in the file by their
//! places with what each is beside them (`MeasureSetup::claims`), and found by that when it is opened.

use crate::Session;
use crate::analysis::Claim;
use crate::busval::BusSource;
use crate::detail::Subject;
use crate::limits::MeasureSetup;
use crate::pattern::Pattern;
use crate::rows::{BusAt, BusId};
use crate::terminal::TermSource;
use crate::undo::Kept;

/// The first place of the buses the reading in place has not.
pub(crate) const AWAY: usize = 1 << 30;

/// A bus of a reading.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Bus {
    id: BusId,
    title: String,
    /// its layers: their names, and their lines where they have one
    layers: Vec<(String, Option<String>)>,
}

/// An upper reading of two lines (`Analysis::relations`): its protocol and its lines by role.
type Pair = (serde_json::Value, serde_json::Value);

/// The buses and pairs of the last reading by their places, and those remembered.
#[derive(Clone, Debug, Default)]
pub(crate) struct Buses {
    now: Vec<Bus>,
    away: Vec<Bus>,
    pairs: Vec<Pair>,
    pairs_away: Vec<Pair>,
    /// the buses measured came with the recording's file: by their names, or (one written before it had them) by
    /// their places in its own reading, the one to come
    setup_new: bool,
}

impl Buses {
    fn at(&self, i: usize) -> Option<&Bus> {
        at(&self.now, &self.away, i)
    }
    /// A setup's buses, named as a file names them, put to where they are here. False: it names none.
    fn find(&mut self, s: &mut MeasureSetup) -> bool {
        let named = std::mem::take(&mut s.claims);
        for b in &mut s.buses {
            if let BusSource::Words { claim, .. } = b
                && let Some(x) = named.iter().find(|x| x.claim == *claim)
            {
                let bus = Bus {
                    id: x.bus.clone(),
                    title: format!("{} ({})", x.bus.protocol, x.bus.lines.join(" ")),
                    layers: vec![],
                };
                *claim = put(&self.now, &mut self.away, &bus, |a, b| a.id == b.id);
            }
        }
        !named.is_empty()
    }
}

/// The place of what `is` in `now`; else its place among those remembered, put there if it is not.
fn put<T: Clone>(now: &[T], away: &mut Vec<T>, x: &T, is: impl Fn(&T, &T) -> bool) -> usize {
    if let Some(j) = now.iter().position(|y| is(y, x)) {
        return j;
    }
    AWAY + away.iter().position(|y| is(y, x)).unwrap_or_else(|| {
        away.push(x.clone());
        away.len() - 1
    })
}

fn at<'a, T>(now: &'a [T], away: &'a [T], i: usize) -> Option<&'a T> {
    match i.checked_sub(AWAY) {
        Some(k) => away.get(k),
        None => now.get(i),
    }
}

/// The places of one reading put to those of the next.
struct Moves {
    old: Buses,
    new: Buses,
}

impl Moves {
    fn claim(&mut self, i: usize) -> usize {
        self.layer(i, 0).0
    }
    /// A claim's place and one of its layers'. A place no reading had is left as it is.
    fn layer(&mut self, i: usize, layer: usize) -> (usize, usize) {
        let Some(b) = self.old.at(i) else {
            return (i, layer);
        };
        let j = put(&self.new.now, &mut self.new.away, b, |a, b| a.id == b.id);
        let l = match (b.layers.get(layer), self.new.now.get(j)) {
            (Some(l), Some(n)) => (n.layers.iter().position(|x| x == l))
                .or_else(|| n.layers.iter().position(|x| x.0 == l.0))
                .unwrap_or(0),
            _ => layer,
        };
        (j, l)
    }
    fn pair(&mut self, k: usize) -> usize {
        match at(&self.old.pairs, &self.old.pairs_away, k) {
            Some(p) => put(&self.new.pairs, &mut self.new.pairs_away, p, |a, b| a == b),
            None => k,
        }
    }
    fn source(&mut self, s: &mut BusSource) {
        if let BusSource::Words { claim, layer, .. } = s {
            (*claim, *layer) = self.layer(*claim, *layer);
        }
    }
    fn setup(&mut self, s: &mut MeasureSetup) {
        if !self.new.find(s) {
            s.buses.iter_mut().for_each(|b| self.source(b));
        }
    }
    fn pattern(&mut self, p: &mut Pattern) {
        if let Some(b) = &mut p.bus {
            self.source(&mut b.source);
        }
    }
}

fn buses_of(claims: &[Claim]) -> Vec<Bus> {
    (claims.iter().zip(crate::rows::ids_of(claims)))
        .map(|(c, id)| Bus {
            id,
            title: c.title(),
            layers: c.layers.iter().map(|l| (l.name.clone(), l.pin.clone())).collect(),
        })
        .collect()
}

impl Session {
    /// Everything that holds a bus by its place put to where it is in the reading just put in place.
    pub(crate) fn follow_buses(&mut self) {
        let Some(a) = self.doc.as_ref().and_then(|d| d.analysis.as_ref()) else {
            return;
        };
        let new = Buses {
            now: buses_of(&a.claims),
            pairs: (a.relations.iter())
                .map(|r| (r["protocol"].clone(), r["roles"].clone()))
                .collect(),
            ..Default::default()
        };
        self.layout.find_hidden(&a.claims);
        let old = std::mem::take(&mut self.buses);
        if (&old.now, &old.pairs) == (&new.now, &new.pairs) && !old.setup_new {
            self.buses = old;
            return;
        }
        let setup_new = old.setup_new;
        let mut m = Moves { old, new };
        for l in &mut self.lists {
            let (claim, layer, hidden) = (l.away.take()).unwrap_or_else(|| (l.claim, l.layer, l.hidden.clone()));
            let (j, k) = m.layer(claim, layer);
            if j >= AWAY {
                // (another bus shown meanwhile, with all its columns)
                l.away = Some((j, k, hidden));
                (l.claim, l.layer) = (0, 0);
                l.hidden.clear();
            } else {
                (l.claim, l.layer, l.hidden) = (j, k, hidden);
            }
            l.invalidate();
        }
        for t in &mut self.terminals {
            match &mut t.source {
                Some(TermSource::Claim(i)) => *i = m.claim(*i),
                Some(TermSource::Relation(k)) => *k = m.pair(*k),
                None => {}
            }
        }
        if let Subject::Bus(i) = &mut self.chosen {
            *i = m.claim(*i);
        }
        if setup_new {
            m.new.find(&mut self.measures.setup);
        } else {
            m.setup(&mut self.measures.setup);
        }
        m.pattern(&mut self.pattern.pattern);
        self.pattern.stages.iter_mut().for_each(|s| m.pattern(&mut s.pattern));
        for e in self.edits.undo.iter_mut().chain(&mut self.edits.redo) {
            match &mut e.kept {
                Kept::Measures { setup, .. } => m.setup(setup),
                Kept::Pattern { pattern, stages, .. } => {
                    m.pattern(pattern);
                    stages.iter_mut().for_each(|s| m.pattern(&mut s.pattern));
                }
                _ => {}
            }
        }
        self.buses = m.new;
        let kept = self.setup_kept();
        if let Some(d) = self.doc.as_mut().filter(|d| d.view_measures.is_some()) {
            d.view_measures = kept;
        }
        self.sync_list_terminals();
    }

    /// The measurements' setup taken from a recording's file (`measure_setup_on_open`): its buses are found in the
    /// reading to come, not by the one before.
    pub(crate) fn setup_is_new(&mut self) {
        self.buses.setup_new = true;
    }

    /// A setup given as a file has it: its buses found in the reading in place, or in the one to come.
    pub(crate) fn find_measured(&mut self) {
        if self.measures.setup.claims.is_empty() {
            return;
        }
        if self.buses.now.is_empty() {
            self.setup_is_new();
        } else {
            self.buses.find(&mut self.measures.setup);
        }
    }

    /// The measurements' setup as a file keeps it: which bus each place is said beside it, the buses this reading
    /// has not at places past its last.
    pub(crate) fn setup_kept(&self) -> Option<serde_json::Value> {
        let mut s = self.measures.setup.clone();
        if !self.buses.setup_new {
            s.claims.clear();
            for b in &mut s.buses {
                let BusSource::Words { claim, .. } = b else { continue };
                let Some(bus) = self.buses.at(*claim).map(|b| b.id.clone()) else {
                    continue;
                };
                if let Some(k) = claim.checked_sub(AWAY) {
                    *claim = self.buses.now.len() + k;
                }
                let at = BusAt { claim: *claim, bus };
                if !s.claims.contains(&at) {
                    s.claims.push(at);
                }
            }
        }
        serde_json::to_value(&s).ok()
    }

    /// The buses of the reading before forgotten: a recording of other lines is opened.
    pub(crate) fn forget_buses(&mut self) {
        self.buses = Buses {
            setup_new: self.buses.setup_new,
            ..Default::default()
        };
        for l in &mut self.lists {
            l.away = None;
        }
    }

    /// The name of a layer of a bus the reading in place has not (`AWAY`), as `Session::bus_label` writes one.
    pub(crate) fn away_label(&self, claim: usize, layer: usize) -> Option<String> {
        let b = self.buses.away.get(claim.checked_sub(AWAY)?)?;
        Some(match b.layers.get(layer) {
            Some((name, Some(p))) => format!("{} {name} {p}", b.title),
            Some((name, None)) => format!("{} {name}", b.title),
            // (known from a file alone)
            None => b.title.clone(),
        })
    }
}
