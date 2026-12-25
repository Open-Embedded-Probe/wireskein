//! A bus's value as a number over time, for the pattern search's conditions and the measurements' limits: a
//! parallel bus of the channels (`Command::AddBus`: its lines read together, the first the most significant bit)
//! or the words of an analysis's layer (a UART's bytes, an I2C transfer's data, a SPI word: the value of a field of
//! each item, the first of `list::VALUE_COLUMNS` the layer has when none is named).
//!
//! A condition (`BusCond`) compares the value with a number (equal / not equal) or a range (inside / outside, both
//! ends included). On the pattern search: a hit is kept where the bus's value then holds (a parallel bus: its value
//! at that tick; words: the word that spans that tick); a stage asking for nothing but the value hits each stretch
//! (a parallel bus) or each word that holds. On the measurements table: the bus is a row of its own whose quantity
//! `value` is each stretch's or word's value, so a limit fails at each one outside it.

use crate::analysis::Analysis;
use crate::document::{DLine, Document};
use crate::{Session, Tick};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::Arc;

/// Where a bus's value comes from.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum BusSource {
    /// a bus of the channels by its name (`Command::AddBus`)
    Parallel(String),
    /// the words of an analysis's layer: a field of each item (None: the first of `list::VALUE_COLUMNS` it has)
    Words {
        claim: usize,
        layer: usize,
        #[serde(default)]
        field: Option<String>,
    },
}

/// How a bus's value compares.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ValueCmp {
    Eq(u64),
    Ne(u64),
    /// from a to b, both included
    In(u64, u64),
    /// below a or above b
    Out(u64, u64),
}

impl ValueCmp {
    pub fn holds(self, v: u64) -> bool {
        match self {
            ValueCmp::Eq(a) => v == a,
            ValueCmp::Ne(a) => v != a,
            ValueCmp::In(a, b) => v >= a.min(b) && v <= a.max(b),
            ValueCmp::Out(a, b) => v < a.min(b) || v > a.max(b),
        }
    }
    /// As typed: "0x50" or "=0x50" (equal), "!=5" / "!5" (not equal), "0x10..0x1f" (inside), "!0x10..0x1f"
    /// (outside). Numbers in decimal, 0x hex, 0b binary.
    pub fn parse(text: &str) -> Result<ValueCmp, String> {
        let t = text.trim();
        let bad = || format!("not a value or a range: {t}");
        let (not, rest) = match t.strip_prefix("!=").or_else(|| t.strip_prefix('!')) {
            Some(r) => (true, r.trim()),
            None => (
                false,
                t.strip_prefix("==").or_else(|| t.strip_prefix('=')).unwrap_or(t).trim(),
            ),
        };
        if let Some((a, b)) = rest.split_once("..") {
            let (a, b) = (parse_u64(a).ok_or_else(bad)?, parse_u64(b).ok_or_else(bad)?);
            return Ok(if not { ValueCmp::Out(a, b) } else { ValueCmp::In(a, b) });
        }
        let v = parse_u64(rest).ok_or_else(bad)?;
        Ok(if not { ValueCmp::Ne(v) } else { ValueCmp::Eq(v) })
    }
    /// As `parse` reads it back (hex).
    pub fn text(self) -> String {
        match self {
            ValueCmp::Eq(a) => format!("0x{a:x}"),
            ValueCmp::Ne(a) => format!("!=0x{a:x}"),
            ValueCmp::In(a, b) => format!("0x{a:x}..0x{b:x}"),
            ValueCmp::Out(a, b) => format!("!0x{a:x}..0x{b:x}"),
        }
    }
}

/// A number typed: decimal, 0x hex, 0b binary, 0o octal ("_" between digits allowed).
pub fn parse_u64(t: &str) -> Option<u64> {
    let t = t.trim().replace('_', "");
    let l = t.to_ascii_lowercase();
    if let Some(h) = l.strip_prefix("0x") {
        u64::from_str_radix(h, 16).ok()
    } else if let Some(b) = l.strip_prefix("0b") {
        u64::from_str_radix(b, 2).ok()
    } else if let Some(o) = l.strip_prefix("0o") {
        u64::from_str_radix(o, 8).ok()
    } else {
        l.parse().ok()
    }
}

/// A condition on a bus's value.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BusCond {
    pub source: BusSource,
    pub cmp: ValueCmp,
}

/// A word: its ticks and value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Word {
    pub s: Tick,
    pub e: Tick,
    pub v: u64,
}

/// A bus resolved in a recording: its lines (indices of the document's lines, the most significant first), or its
/// words (in time).
#[derive(Clone, Debug)]
pub enum Resolved {
    Lines(Vec<usize>),
    Words(Arc<Vec<Word>>),
}

/// An item's value: a number, or a string of one ("0x50", "80"); a field named, else the first of
/// `list::VALUE_COLUMNS` it has.
pub fn item_value(it: &Value, field: Option<&str>) -> Option<u64> {
    let num = |v: &Value| match v {
        Value::Number(n) => n
            .as_u64()
            .or_else(|| n.as_f64().filter(|x| *x >= 0.0).map(|x| x as u64)),
        Value::String(s) => parse_u64(s),
        Value::Bool(b) => Some(*b as u64),
        _ => None,
    };
    match field {
        Some(f) => it.get(f).and_then(num),
        None => crate::list::VALUE_COLUMNS.iter().find_map(|k| it.get(*k).and_then(num)),
    }
}

/// The field a layer's values are read from: the one named (it must be a column), else the first of
/// `list::VALUE_COLUMNS` among its columns.
pub fn value_field(a: &Analysis, claim: usize, layer: usize, field: Option<&str>) -> Result<String, String> {
    let l = a
        .layer(claim, layer)
        .ok_or(format!("no layer {layer} of claim {claim}"))?;
    match field {
        Some(f) if l.columns.iter().any(|c| c == f) => Ok(f.to_string()),
        Some(f) => Err(format!("{}: no field {f}", l.name)),
        None => crate::list::VALUE_COLUMNS
            .iter()
            .find(|k| l.columns.iter().any(|c| c == *k))
            .map(|k| k.to_string())
            .ok_or(format!(
                "{}: no values (none of {:?})",
                l.name,
                crate::list::VALUE_COLUMNS
            )),
    }
}

/// A layer's words with a value, in time.
pub fn words_of(a: &Analysis, claim: usize, layer: usize, field: Option<&str>) -> Result<Vec<Word>, String> {
    let f = value_field(a, claim, layer, field)?;
    let l = a.layer(claim, layer).ok_or("no layer")?;
    let mut out: Vec<Word> = (0..l.track.len())
        .filter_map(|i| {
            let it = l.track.item(i);
            let v = item_value(&l.value(i), Some(&f))?;
            Some(Word {
                s: it.s,
                e: it.e.max(it.s),
                v,
            })
        })
        .collect();
    out.sort_by_key(|w| (w.s, w.e));
    Ok(out)
}

/// The word that spans tick t (s <= t <= e), if any.
pub fn word_at(words: &[Word], t: Tick) -> Option<&Word> {
    let k = words.partition_point(|w| w.s <= t);
    let w = words.get(k.checked_sub(1)?)?;
    (t <= w.e).then_some(w)
}

/// A bus's lines (MSB first) by its name in a layout.
pub fn parallel_lines(doc: &Document, layout: &crate::layout::Layout, name: &str) -> Result<Vec<usize>, String> {
    let b = layout
        .buses
        .iter()
        .find(|b| b.name == name)
        .ok_or(format!("no bus {name}"))?;
    let idx: Vec<usize> = b.lines.iter().filter_map(|n| doc.line_index(n)).collect();
    if idx.is_empty() || idx.len() > 64 {
        return Err(format!("bus {name}: 1 to 64 lines of this recording"));
    }
    Ok(idx)
}

/// The lines' value from their levels (MSB first).
pub fn value_of(levels: impl Iterator<Item = u8>) -> u64 {
    levels.fold(0u64, |v, l| (v << 1) | (l & 1) as u64)
}

/// A copy of a document's line to read in a job.
pub(crate) fn line_copy(doc: &Document, i: usize) -> DLine {
    let l = &doc.lines[i];
    DLine {
        name: l.name.clone(),
        src: l.src.clone(),
        lod: l.lod.clone(),
    }
}

/// The changes of some lines over [a, b) read in blocks of time, merged in order (the block shrinks when it holds
/// too many changes and grows when it holds few).
pub(crate) struct Merged {
    pub lines: Vec<DLine>,
    pub pos: Tick,
    pub b: Tick,
    span: Tick,
    buf: Vec<Tick>,
}

impl Merged {
    pub fn new(lines: Vec<DLine>, a: Tick, b: Tick) -> Merged {
        Merged {
            lines,
            pos: a,
            b,
            span: ((b - a) / 64).max(1),
            buf: vec![],
        }
    }
    pub fn done(&self) -> bool {
        self.pos >= self.b
    }
    /// The next block's changes into `out` (tick, line), in order; about `budget` of them at most.
    pub fn next_block(&mut self, budget: usize, out: &mut Vec<(Tick, usize)>) {
        out.clear();
        while !self.done() {
            let end = self.pos.saturating_add(self.span).min(self.b);
            out.clear();
            let mut capped = false;
            for (k, l) in self.lines.iter().enumerate() {
                self.buf.clear();
                if !l.src.edges_in(self.pos, end, budget, &mut self.buf) {
                    capped = true;
                    break;
                }
                out.extend(self.buf.iter().map(|&e| (e, k)));
            }
            if capped && self.span > 1 {
                self.span = (self.span / 4).max(1);
                continue;
            }
            out.sort_unstable();
            if out.len() < budget / 8 {
                self.span = self.span.saturating_mul(2);
            }
            self.pos = end;
            return;
        }
    }
}

/// A parallel bus's stretches of one value over [a, b), read a block at a time: each (t0, t1, value).
pub(crate) struct StretchScan {
    m: Merged,
    value: u64,
    from: Tick,
    nb: usize,
    block: Vec<(Tick, usize)>,
}

impl StretchScan {
    pub fn new(doc: &Document, lines: &[usize], a: Tick, b: Tick) -> StretchScan {
        let ls: Vec<DLine> = lines.iter().map(|&i| line_copy(doc, i)).collect();
        let value = value_of(ls.iter().map(|l| crate::measure::level_before(l, a)));
        StretchScan {
            nb: ls.len(),
            m: Merged::new(ls, a, b),
            value,
            from: a,
            block: vec![],
        }
    }
    pub fn done(&self) -> bool {
        self.m.done() && self.from >= self.m.b
    }
    pub fn fraction(&self, a: Tick) -> f64 {
        (self.m.pos - a) as f64 / (self.m.b - a).max(1) as f64
    }
    /// The next stretches (each ended by a change, the last by b) to `f`; about `budget` changes read.
    pub fn step(&mut self, budget: usize, f: &mut dyn FnMut(Tick, Tick, u64)) -> usize {
        if self.m.done() {
            if self.from < self.m.b {
                f(self.from, self.m.b, self.value);
                self.from = self.m.b;
            }
            return 0;
        }
        let mut block = std::mem::take(&mut self.block);
        self.m.next_block(budget, &mut block);
        let mut i = 0;
        while i < block.len() {
            let t = block[i].0;
            if t > self.from {
                f(self.from, t, self.value);
                self.from = t;
            }
            while i < block.len() && block[i].0 == t {
                self.value ^= 1 << (self.nb - 1 - block[i].1);
                i += 1;
            }
        }
        let n = block.len();
        self.block = block;
        if self.m.done() && self.from < self.m.b {
            f(self.from, self.m.b, self.value);
            self.from = self.m.b;
        }
        n
    }
}

impl Session {
    /// What a bus is called on the screen: a parallel bus's name; a layer's claim, layer and field.
    pub fn bus_label(&self, src: &BusSource) -> String {
        match src {
            BusSource::Parallel(n) => n.clone(),
            BusSource::Words { claim, layer, field } => {
                let a = self.analysis();
                let c = a.and_then(|a| a.claims.get(*claim));
                let l = a.and_then(|a| a.layer(*claim, *layer));
                let f = a
                    .and_then(|a| value_field(a, *claim, *layer, field.as_deref()).ok())
                    .or(field.clone())
                    .unwrap_or_default();
                match (c, l) {
                    (Some(c), Some(l)) => match &l.pin {
                        Some(p) => format!("{} {} {p} {f}", c.title(), l.name),
                        None => format!("{} {} {f}", c.title(), l.name),
                    },
                    _ => match self.away_label(*claim, *layer) {
                        Some(l) => format!("{l} {f}").trim_end().to_string(),
                        None => format!("claim {claim} layer {layer} {f}"),
                    },
                }
            }
        }
    }

    /// A bus resolved in the recording open.
    pub fn resolve_bus(&self, src: &BusSource) -> Result<Resolved, String> {
        let d = self.doc.as_ref().ok_or("no recording open")?;
        match src {
            BusSource::Parallel(n) => Ok(Resolved::Lines(parallel_lines(d, &self.layout, n)?)),
            BusSource::Words { claim, layer, field } => {
                let a = d.analysis.as_ref().ok_or("no analysis yet")?;
                Ok(Resolved::Words(Arc::new(words_of(
                    a,
                    *claim,
                    *layer,
                    field.as_deref(),
                )?)))
            }
        }
    }

    /// The buses whose value a condition or a limit can read: the parallel buses of the channels, then each layer
    /// of the analysis that has values (with what the screen calls them).
    pub fn bus_sources(&self) -> Vec<(BusSource, String)> {
        let mut out: Vec<(BusSource, String)> = self
            .layout
            .buses
            .iter()
            .map(|b| (BusSource::Parallel(b.name.clone()), b.name.clone()))
            .collect();
        if let Some(a) = self.analysis() {
            for (ci, c) in a.claims.iter().enumerate() {
                for (li, _) in c.layers.iter().enumerate() {
                    if value_field(a, ci, li, None).is_ok() {
                        let src = BusSource::Words {
                            claim: ci,
                            layer: li,
                            field: None,
                        };
                        let label = self.bus_label(&src);
                        out.push((src, label));
                    }
                }
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compares_typed() {
        assert_eq!(ValueCmp::parse("0x50").unwrap(), ValueCmp::Eq(0x50));
        assert_eq!(ValueCmp::parse("= 80").unwrap(), ValueCmp::Eq(80));
        assert_eq!(ValueCmp::parse("!=5").unwrap(), ValueCmp::Ne(5));
        assert_eq!(ValueCmp::parse("!0b101").unwrap(), ValueCmp::Ne(5));
        assert_eq!(ValueCmp::parse("0x10..0x1f").unwrap(), ValueCmp::In(16, 31));
        assert_eq!(ValueCmp::parse("!16..31").unwrap(), ValueCmp::Out(16, 31));
        assert!(ValueCmp::parse("x").is_err() && ValueCmp::parse("1..").is_err());
        for c in [
            ValueCmp::Eq(3),
            ValueCmp::Ne(3),
            ValueCmp::In(1, 9),
            ValueCmp::Out(1, 9),
        ] {
            assert_eq!(ValueCmp::parse(&c.text()).unwrap(), c);
        }
        assert!(ValueCmp::In(9, 1).holds(5) && !ValueCmp::Out(1, 9).holds(9) && ValueCmp::Out(1, 9).holds(10));
        assert_eq!(value_of([1u8, 0, 1].into_iter()), 5);
        assert_eq!(item_value(&serde_json::json!({"byte": "0x41"}), None), Some(0x41));
        assert_eq!(item_value(&serde_json::json!({"data": 7, "addr": 80}), None), Some(80));
        let w = [Word { s: 10, e: 20, v: 1 }, Word { s: 30, e: 40, v: 2 }];
        assert_eq!(word_at(&w, 15).map(|w| w.v), Some(1));
        assert_eq!(word_at(&w, 25), None);
        assert_eq!(word_at(&w, 40).map(|w| w.v), Some(2));
        assert_eq!(word_at(&w, 5), None);
    }
}
