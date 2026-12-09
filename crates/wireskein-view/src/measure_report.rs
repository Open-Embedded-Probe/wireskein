//! The measurements table's items of one's own worked out for the command lines (`wireskein-rs measure`, Python's
//! `wireskein measure` through wireskein._core): a recording opened as the apps open it (its `view/measures.json`
//! read: the items, the quantities and the limits), its jobs run, the table worked out over the part or a window of
//! it, and the items given as JSON (`wireskein-measures/1`) or as text. Both command lines call this, so they give
//! the same values to the bit.
//!
//! ```text
//! {"format": "wireskein-measures/1", "part": K, "range": [START, END],     seconds from the part's start
//!  "items": [{"name", "provider", "expr", "unit", "each": LINE | null,
//!             "value": X | null,                                         over the range, or the cycles' mean
//!             "n", "min", "mean", "max", "sd", "windows", "nan",          the values (one, or one a cycle)
//!             "error": WHY | null,
//!             "limit": {"min", "max"} | null, "checked", "failed", "pass": true | false | null}, ...],
//!  "table": {...}}                                                        with `all`: the whole table as the core has it
//! ```

use crate::Session;
use crate::command::Command;
use crate::custom::MeasureProvider;
use crate::limits::Quantity;
use crate::stats::{LineStats, MeasureCmd, MeasureTable, Scope};
use serde_json::{Value, json};
use std::sync::Arc;

/// The format of the JSON given.
pub const FORMAT: &str = "wireskein-measures/1";

/// What is asked: the recording's part, a window of it (seconds from its start; None: its start, its end), the
/// providers besides the expressions' (Python's), and whether the whole table is given too.
pub struct Request<'a> {
    pub path: &'a std::path::Path,
    pub part: usize,
    pub from: Option<f64>,
    pub to: Option<f64>,
    pub providers: Vec<Arc<dyn MeasureProvider>>,
    pub all: bool,
}

/// The items worked out (`json`, `text`).
pub struct Report {
    pub part: usize,
    pub range: (f64, f64),
    pub items: Vec<Value>,
    pub table: MeasureTable,
    all: bool,
}

/// The recording opened and its table worked out (the module doc).
pub fn measure(r: &Request) -> Result<Report, String> {
    let doc = crate::document::Document::open_path(r.path, r.part)?;
    let hz = doc.tick_hz;
    let n = doc.n_ticks;
    let mut s = Session::new();
    for p in &r.providers {
        s.measures.providers.add(p.clone());
    }
    s.open(doc);
    while s.step_jobs(1 << 14) {}
    let tick = |x: f64| ((x * hz).round() as crate::Tick).clamp(0, n);
    let (a, b) = (r.from.map_or(0, tick), r.to.map_or(n, tick));
    if b <= a {
        return Err(format!("an empty window: {} .. {} s", a as f64 / hz, b as f64 / hz));
    }
    if r.from.is_some() || r.to.is_some() {
        s.apply(Command::SelectRange { t0: a, t1: b })?;
        s.apply(Command::Measure(MeasureCmd::Scope(Scope::Selection)))?;
    } else {
        s.apply(Command::Measure(MeasureCmd::Scope(Scope::Whole)))?;
    }
    s.apply(Command::Measure(MeasureCmd::On(true)))?;
    // worked out again while a job (the analysis) changes what it reads
    for _ in 0..16 {
        while s.step_jobs(1 << 14) {}
        s.apply(Command::Measure(MeasureCmd::On(true)))?;
        if s.measures.job.is_none() {
            break;
        }
    }
    let table = s.measures.table.clone().ok_or("nothing measured")?;
    let setup = &s.measures.setup;
    let num = |x: f64| if x.is_finite() { json!(x) } else { Value::Null };
    let mut items = vec![];
    for c in &setup.custom {
        let Some((_, unit, LineStats::Custom(st))) = table.lines.iter().find(|l| l.0 == c.name) else {
            continue;
        };
        let v = st.value;
        let limit = setup.limit(&c.name, Quantity::Custom);
        let check = table.check(&c.name, Quantity::Custom);
        items.push(json!({
            "name": c.name,
            "provider": c.provider,
            "expr": c.expr,
            "unit": unit,
            "each": c.each,
            "value": if v.n > 0 { num(v.mean) } else { Value::Null },
            "n": v.n,
            "min": if v.n > 0 { num(v.min) } else { Value::Null },
            "mean": if v.n > 0 { num(v.mean) } else { Value::Null },
            "max": if v.n > 0 { num(v.max) } else { Value::Null },
            "sd": if v.n > 0 { num(v.sd) } else { Value::Null },
            "windows": st.windows,
            "nan": st.nan,
            "error": st.error,
            "limit": limit,
            "checked": check.map_or(0, |c| c.checked),
            "failed": check.map_or(0, |c| c.failed),
            "pass": check.map(|c| c.pass()),
        }));
    }
    for p in &r.providers {
        p.stop();
    }
    Ok(Report {
        part: r.part,
        range: (a as f64 / hz, b as f64 / hz),
        items,
        table,
        all: r.all,
    })
}

impl Report {
    /// As JSON (the module doc).
    pub fn json(&self) -> Value {
        let mut v = json!({
            "format": FORMAT,
            "part": self.part,
            "range": [self.range.0, self.range.1],
            "items": self.items,
        });
        if self.all {
            v["table"] = serde_json::to_value(&self.table).unwrap_or(Value::Null);
        }
        v
    }

    /// As text: a line an item, its value (an item on each cycle: their mean, and n, min, max, σ), its limit and
    /// whether it held, or why it was not worked out.
    pub fn text(&self) -> String {
        let t = crate::time::fmt_time;
        let mut out = format!("part {}, {} .. {}\n", self.part, t(self.range.0), t(self.range.1));
        if self.items.is_empty() {
            out.push_str("no items of one's own (view/measures.json)\n");
        }
        let w = self
            .items
            .iter()
            .map(|i| i["name"].as_str().unwrap_or("").chars().count())
            .max()
            .unwrap_or(0);
        for i in &self.items {
            let unit = i["unit"].as_str().unwrap_or("");
            let f = |k: &str| {
                i[k].as_f64()
                    .map_or("–".to_string(), |x| crate::stats::fmt_custom(x, unit))
            };
            let name = i["name"].as_str().unwrap_or("");
            let mut line = format!("{name:<w$}  {}", f("value"));
            if let Some(e) = i["error"].as_str() {
                line.push_str(&format!("  ({e})"));
            } else if let Some(each) = i["each"].as_str() {
                line.push_str(&format!(
                    "  (each cycle of {each}: n {}, min {}, max {}, σ {})",
                    i["n"],
                    f("min"),
                    f("max"),
                    f("sd")
                ));
            }
            if let Some(l) = i["limit"].as_object() {
                let b = |k: &str| {
                    l.get(k)
                        .and_then(Value::as_f64)
                        .map_or(String::new(), |x| crate::stats::fmt_custom(x, unit))
                };
                let verdict = match i["pass"].as_bool() {
                    Some(true) => "pass".to_string(),
                    Some(false) => format!("FAIL {}/{}", i["failed"], i["checked"]),
                    None => "not checked".to_string(),
                };
                line.push_str(&format!("  limit {} .. {}: {verdict}", b("min"), b("max")));
            }
            out.push_str(line.trim_end());
            out.push('\n');
        }
        out
    }
}
