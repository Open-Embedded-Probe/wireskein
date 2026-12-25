//! The waveform tools' tables written out (`Command::ExportTool`): the measurements (each line's quantities with
//! their limits and verdicts), the limits' failures, every period, the delays, the pattern's hits and a terminal's
//! lines, as CSV or JSON, handed back as `Outcome::Text` (a frontend saves it; the automation API answers it or
//! writes it to `save_to`). Times are seconds on the time base chosen (as the screen shows them) beside the ticks
//! of the part; values in SI units (seconds, hertz, shares 0 to 1, the channel's unit).

use crate::command::TableFormat;
use crate::limits::Quantity;
use crate::session::Outcome;
use crate::stats::{LineStats, Scope, scope_range};
use crate::terminal::TermId;
use crate::{Session, Tick};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// A tool's table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ToolTable {
    /// the measurements table (worked out now over its scope when the panel is not open)
    Measures,
    /// the failures of the measurements' limits, in time
    LimitFails,
    /// every period of the line chosen
    Periods,
    /// the delays between the two lines chosen
    Delays,
    /// the pattern search's hits
    PatternHits,
    /// a terminal's lines (as filtered)
    Terminal(TermId),
}

impl ToolTable {
    fn stem(self) -> &'static str {
        match self {
            ToolTable::Measures => "measurements",
            ToolTable::LimitFails => "limit-failures",
            ToolTable::Periods => "periods",
            ToolTable::Delays => "delays",
            ToolTable::PatternHits => "pattern-hits",
            ToolTable::Terminal(_) => "terminal",
        }
    }
}

/// A table: its columns and rows of values.
pub struct Table {
    pub columns: Vec<&'static str>,
    pub rows: Vec<Vec<Value>>,
}

fn csv_cell(v: &Value) -> String {
    let s = match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Number(n) => match n.as_f64() {
            Some(x) if n.is_f64() => format!("{x:.12}")
                .trim_end_matches('0')
                .trim_end_matches('.')
                .to_string(),
            _ => n.to_string(),
        },
        Value::Bool(b) => b.to_string(),
        v => v.to_string(),
    };
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s
    }
}

impl Table {
    pub fn csv(&self) -> String {
        let mut out = self.columns.join(",");
        out.push('\n');
        for r in &self.rows {
            out += &r.iter().map(csv_cell).collect::<Vec<_>>().join(",");
            out.push('\n');
        }
        out
    }
    /// `{"table", "tick_hz", "time_base", "rows": [{column: value}]}`.
    pub fn json(&self, what: &str, tick_hz: f64, time_base: &Value) -> String {
        let rows: Vec<Value> = self
            .rows
            .iter()
            .map(|r| {
                let mut o = Map::new();
                for (c, v) in self.columns.iter().zip(r) {
                    o.insert(c.to_string(), v.clone());
                }
                Value::Object(o)
            })
            .collect();
        serde_json::to_string_pretty(&json!({"table": what, "tick_hz": tick_hz, "time_base": time_base, "rows": rows}))
            .unwrap_or_default()
    }
}

fn num(x: f64) -> Value {
    if x.is_finite() { json!(x) } else { Value::Null }
}

impl Session {
    /// A tool's table as it is now (`Command::ExportTool`).
    pub fn tool_table(&mut self, t: ToolTable) -> Result<Table, String> {
        let ax = self.axis();
        let hz = ax.tick_hz;
        let sec = |t: Tick| num(ax.secs(t as f64));
        let dur = |t: Tick| num(t as f64 / hz);
        Ok(match t {
            ToolTable::Measures => {
                let table = match &self.measures.table {
                    Some(t) => t.clone(),
                    None => {
                        let r = scope_range(self, self.measures.scope)
                            .or_else(|| scope_range(self, Scope::Whole))
                            .ok_or("no recording open")?;
                        self.measure_once(r, self.measures.lines.clone())?
                    }
                };
                let mut rows = vec![];
                for (name, unit, st) in &table.lines {
                    let (kind, qs): (&str, &[Quantity]) = match st {
                        LineStats::Digital(_) => ("digital", &Quantity::DIGITAL),
                        LineStats::Analog(_) => ("analog", &Quantity::ANALOG),
                        LineStats::Bus(_) => ("bus", &Quantity::BUS),
                        LineStats::Custom(_) => ("custom", &Quantity::CUSTOM),
                    };
                    let values = crate::remote::quantities(st, hz);
                    for &q in qs {
                        let v = &values[q.key()];
                        let (n, min, mean, max, sd, value) = match v {
                            Value::Object(o) => (
                                o.get("n").cloned().unwrap_or(Value::Null),
                                o.get("min").cloned().unwrap_or(Value::Null),
                                o.get("mean").cloned().unwrap_or(Value::Null),
                                o.get("max").cloned().unwrap_or(Value::Null),
                                o.get("sd").cloned().unwrap_or(Value::Null),
                                Value::Null,
                            ),
                            x => (
                                Value::Null,
                                Value::Null,
                                Value::Null,
                                Value::Null,
                                Value::Null,
                                x.clone(),
                            ),
                        };
                        let limit = self.measures.setup.limit(name, q);
                        let c = table.check(name, q);
                        rows.push(vec![
                            json!(name),
                            json!(kind),
                            json!(q.key()),
                            json!(
                                if matches!(kind, "analog" | "custom") && q.unit() == crate::limits::Unit::Value {
                                    unit.as_str()
                                } else {
                                    q.unit_symbol()
                                }
                            ),
                            value,
                            n,
                            min,
                            mean,
                            max,
                            sd,
                            limit.and_then(|l| l.min).map(num).unwrap_or(Value::Null),
                            limit.and_then(|l| l.max).map(num).unwrap_or(Value::Null),
                            c.map(|c| json!(c.checked)).unwrap_or(Value::Null),
                            c.map(|c| json!(c.failed)).unwrap_or(Value::Null),
                            json!(match c {
                                Some(c) if c.pass() => "pass",
                                Some(_) => "fail",
                                None => "",
                            }),
                        ]);
                    }
                }
                Table {
                    columns: vec![
                        "line",
                        "kind",
                        "quantity",
                        "unit",
                        "value",
                        "n",
                        "min",
                        "mean",
                        "max",
                        "sd",
                        "limit_min",
                        "limit_max",
                        "checked",
                        "failed",
                        "verdict",
                    ],
                    rows,
                }
            }
            ToolTable::LimitFails => {
                let t = self.measures.table.as_ref().ok_or("nothing measured")?;
                Table {
                    columns: vec![
                        "index", "line", "quantity", "value", "at_s", "from_s", "to_s", "at", "t0", "t1",
                    ],
                    rows: t
                        .fails
                        .iter()
                        .enumerate()
                        .map(|(i, f)| {
                            vec![
                                json!(i),
                                json!(f.line),
                                json!(f.quantity.key()),
                                num(f.value),
                                sec(f.at),
                                sec(f.t0),
                                sec(f.t1),
                                json!(f.at),
                                json!(f.t0),
                                json!(f.t1),
                            ]
                        })
                        .collect(),
                }
            }
            ToolTable::Periods => {
                let t = self.periods.table.as_ref().ok_or("no periods (choose a line)")?;
                Table {
                    columns: vec![
                        "index", "start_s", "period_s", "high_s", "low_s", "duty", "outlier", "start", "period",
                        "high", "low",
                    ],
                    rows: t
                        .rows
                        .iter()
                        .enumerate()
                        .map(|(i, c)| {
                            vec![
                                json!(i),
                                sec(c.start),
                                dur(c.period),
                                dur(c.high),
                                dur(c.low),
                                num(c.high as f64 / c.period.max(1) as f64),
                                json!(t.outlier(c)),
                                json!(c.start),
                                json!(c.period),
                                json!(c.high),
                                json!(c.low),
                            ]
                        })
                        .collect(),
                }
            }
            ToolTable::Delays => {
                let t = self.delays.table.as_ref().ok_or("no delays (choose two lines)")?;
                Table {
                    columns: vec!["index", "from_s", "to_s", "delay_s", "outlier", "fail", "from", "to"],
                    rows: t
                        .rows
                        .iter()
                        .enumerate()
                        .map(|(i, r)| {
                            vec![
                                json!(i),
                                sec(r.from),
                                sec(r.to),
                                dur(r.delay()),
                                json!(t.stat.outlier(r.delay() as f64)),
                                json!(t.fails_limit(r.delay(), hz)),
                                json!(r.from),
                                json!(r.to),
                            ]
                        })
                        .collect(),
                }
            }
            ToolTable::PatternHits => {
                let f = self.pattern.found.as_ref().ok_or("not searched")?;
                Table {
                    columns: vec!["index", "at_s", "from_s", "to_s", "end_s", "at", "t0", "t1", "end"],
                    rows: f
                        .hits
                        .iter()
                        .enumerate()
                        .map(|(i, h)| {
                            let end = f.ends.get(i).copied();
                            vec![
                                json!(i),
                                sec(h.at),
                                sec(h.t0),
                                sec(h.t1),
                                end.map(sec).unwrap_or(Value::Null),
                                json!(h.at),
                                json!(h.t0),
                                json!(h.t1),
                                json!(end),
                            ]
                        })
                        .collect(),
                }
            }
            ToolTable::Terminal(id) => {
                let a = self
                    .doc
                    .as_ref()
                    .and_then(|d| d.analysis.as_ref())
                    .ok_or(crate::text::tr("msg.no_analysis", self.lang))?;
                let term = self
                    .terminals
                    .iter_mut()
                    .find(|t| t.id == id)
                    .ok_or(format!("no terminal {}", id.0))?;
                let (lines, hex) = term.lines(a);
                let shown = term.rows(a);
                Table {
                    columns: vec![
                        "index", "start_s", "end_s", "side", "error", "complete", "text", "start", "end",
                    ],
                    rows: shown
                        .iter()
                        .enumerate()
                        .map(|(i, &k)| {
                            let l = &lines[k];
                            vec![
                                json!(i),
                                sec(l.s),
                                sec(l.e),
                                json!(l.side),
                                json!(l.error),
                                json!(l.complete),
                                json!(l.text(hex)),
                                json!(l.s),
                                json!(l.e),
                            ]
                        })
                        .collect(),
                }
            }
        })
    }

    /// A tool's table written as CSV or JSON (`Command::ExportTool`).
    pub(crate) fn export_tool(&mut self, t: ToolTable, format: TableFormat) -> Result<Outcome, String> {
        let table = self.tool_table(t)?;
        let title = self.doc.as_ref().map(|d| d.title.clone()).unwrap_or_default();
        let (text, ext, mime) = match format {
            TableFormat::Csv => (table.csv(), "csv", "text/csv"),
            TableFormat::Json => {
                let tb = serde_json::to_value(self.time_base).unwrap_or(Value::Null);
                (
                    table.json(t.stem(), self.axis().tick_hz, &tb),
                    "json",
                    "application/json",
                )
            }
        };
        let name = format!("{title}-{}.{ext}", t.stem()).replace(['/', '\\', ' '], "_");
        Ok(Outcome::Text { name, mime, text })
    }
}
