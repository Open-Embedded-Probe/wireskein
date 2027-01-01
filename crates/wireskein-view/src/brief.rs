//! The measurements at a glance: a row a line, the lines of a kind (digital, analog, the rest) in a table of theirs,
//! above each line's own values (`Session::measure_view`).

use crate::limits::Quantity;
use crate::stats::MeasureLineView;
use crate::text::{Lang, tr};
use serde::Serialize;

/// The lines of a kind: what each column is, then a row a line.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Brief {
    pub heads: Vec<String>,
    pub rows: Vec<BriefRow>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct BriefRow {
    /// its place in `MeasureView::lines`
    pub line: usize,
    pub name: String,
    /// a column each (empty: the line has none)
    pub cells: Vec<String>,
    /// a limit of its is not kept
    pub fail: bool,
}

/// What a column takes of a line: a value of its, or one end of a row of its statistics.
#[derive(Clone, Copy)]
enum Take {
    Value(Quantity),
    Min(Quantity),
    Mean(Quantity),
    Max(Quantity),
}

use Take::{Max, Mean, Min, Value};

const DIGITAL: [Take; 8] = [
    Value(Quantity::Edges),
    Value(Quantity::Frequency),
    Mean(Quantity::Period),
    Mean(Quantity::Duty),
    Min(Quantity::High),
    Max(Quantity::High),
    Min(Quantity::Low),
    Max(Quantity::Low),
];
const ANALOG: [Take; 8] = [
    Value(Quantity::Min),
    Value(Quantity::Max),
    Value(Quantity::Mean),
    Value(Quantity::Rms),
    Value(Quantity::Pp),
    Value(Quantity::Frequency),
    Mean(Quantity::Rise),
    Mean(Quantity::Fall),
];
const BUS: [Take; 3] = [Min(Quantity::Value), Mean(Quantity::Value), Max(Quantity::Value)];
const CUSTOM: [Take; 4] = [
    Value(Quantity::Custom),
    Min(Quantity::Custom),
    Mean(Quantity::Custom),
    Max(Quantity::Custom),
];

impl Take {
    fn head(self, lang: Lang) -> String {
        let of =
            |q: Quantity, end: &'static str| format!("{} {}", tr(q.text_key(), lang), tr(end, lang).to_lowercase());
        match self {
            Value(q) => tr(q.text_key(), lang).to_string(),
            Min(q) => of(q, "stats.min"),
            Mean(q) => of(q, "stats.mean"),
            Max(q) => of(q, "stats.max"),
        }
    }

    fn cell(self, l: &MeasureLineView) -> String {
        let (Value(q) | Min(q) | Mean(q) | Max(q)) = self;
        if let Value(_) = self {
            let at = l.value_checks.iter().position(|c| c.quantity == Some(q));
            let text = at.and_then(|k| l.values.get(k)).map(|v| v.1.as_str()).unwrap_or("");
            // (the edges without how many of them rise and fall)
            return match q {
                Quantity::Edges => text.split(" (").next().unwrap_or(text).to_string(),
                _ => text.to_string(),
            };
        }
        let Some(r) = l.stats.iter().find(|r| r.check.quantity == Some(q)) else {
            return String::new();
        };
        match self {
            Min(_) => r.min.clone(),
            Max(_) => r.max.clone(),
            _ => r.mean.clone(),
        }
    }
}

/// The lines measured, those of a kind in a table of theirs; a column that none of them has is left out.
pub fn briefs(lines: &[MeasureLineView], lang: Lang) -> Vec<Brief> {
    let kind = |l: &MeasureLineView| match l {
        _ if l.custom.is_some() => 3,
        _ if l.bus => 2,
        _ if l.analog => 1,
        _ => 0,
    };
    let mut out = vec![];
    for (k, takes) in [&DIGITAL[..], &ANALOG[..], &BUS[..], &CUSTOM[..]]
        .into_iter()
        .enumerate()
    {
        let mut b = Brief {
            heads: takes.iter().map(|t| t.head(lang)).collect(),
            rows: vec![],
        };
        for (line, l) in lines.iter().enumerate().filter(|(_, l)| kind(l) == k) {
            let checks = l.stats.iter().map(|r| &r.check).chain(&l.value_checks);
            b.rows.push(BriefRow {
                line,
                name: l.name.clone(),
                cells: takes.iter().map(|t| t.cell(l)).collect(),
                fail: checks.into_iter().any(|c| c.fail == Some(true)),
            });
        }
        for c in (0..takes.len()).rev() {
            if b.rows.iter().all(|r| r.cells[c].is_empty()) {
                b.heads.remove(c);
                b.rows.iter_mut().for_each(|r| drop(r.cells.remove(c)));
            }
        }
        if !b.rows.is_empty() {
            out.push(b);
        }
    }
    out
}
