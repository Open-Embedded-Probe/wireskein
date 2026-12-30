//! The measurements table's items of one's own worked out for the command lines (`wireskein-rs measure`, Python's
//! `wireskein measure` through wireskein._core): a recording opened as the apps open it (its `view/measures.json`
//! read: the items, the quantities and the limits), its jobs run, the table worked out over the part or a window of
//! it, and the items given as JSON (`wireskein-measures/1`) or as text. Both command lines call this, so they give
//! the same values to the bit.
//!
//! A run's directory (its run.json), or a recording with `sections` (the verdicts it keeps, `verify --mark`), is
//! worked out over each section: the section's capture and part, its window, its status as verify gave it; only the
//! sections whose path matches a glob (`section`, as `states --section`: it asks by section by itself); within each
//! a window of its own (`from`, `to`: seconds from the section's start, cut at its end). A limit that fails
//! anywhere is told (`Report::failed`: the command lines exit 1 with it).
//!
//! ```text
//! {"format": "wireskein-measures/1", "part": K, "range": [START, END],     seconds from the part's start
//!  "items": [{"name", "provider", "expr", "unit", "each": LINE | null,
//!             "value": X | null,                                         over the range, or the cycles' mean
//!             "n", "min", "mean", "max", "sd", "windows", "nan",          the values (one, or one a cycle)
//!             "error": WHY | null,
//!             "limit": {"min", "max"} | null, "checked", "failed", "pass": true | false | null}, ...],
//!  "table": {...}}                                                        with `all`: the whole table as the core has it
//! {"format": "wireskein-measures/1", "sections": [{"path", "status", "file", "part", "range", "items", "table"?}]}
//!                                                                         a run's or the verdicts' sections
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

/// What is asked: the recording's part, a window of it (seconds from its start, or from each section's start when
/// by section; None: its start, its end), the providers besides the expressions' (Python's), and whether the whole
/// table is given too.
pub struct Request<'a> {
    pub path: &'a std::path::Path,
    pub part: usize,
    pub from: Option<f64>,
    pub to: Option<f64>,
    pub providers: Vec<Arc<dyn MeasureProvider>>,
    pub all: bool,
    /// each section the recording keeps (its verdicts) as a window (a run's directory: always its sections)
    pub sections: bool,
    /// only the sections whose path matches this glob (`pwm*/value=*`; given: by section)
    pub section: Option<&'a str>,
    /// the items, quantities and limits to work out in place of the recording's `view/measures.json` (the
    /// `measures` object of a `wireskein-view-measures/1` file: `read_setup`; None: the recording's own)
    pub setup: Option<Value>,
}

/// A `wireskein-view-measures/1` file's setup (`measure --setup FILE`: the recording's `view/measures.json` as
/// `unzip -p` gives it), its `measures` object.
pub fn read_setup(path: &std::path::Path) -> Result<Value, String> {
    let data = std::fs::read(path).map_err(|e| {
        let why = wireskein_io::not_read_at(path).map_or(e.to_string(), |w| w.to_string());
        format!("{}: {why}", path.display())
    })?;
    let j = wireskein_io::markers::view_measures_of(&data).ok_or_else(|| {
        format!(
            "{}: not a {} file",
            path.display(),
            wireskein_io::markers::VIEW_MEASURES_FORMAT
        )
    })?;
    serde_json::from_str(&j.dumps()).map_err(|e| format!("{}: {e}", path.display()))
}

/// The setup written into a WireSkein recording as its `view/measures.json` (`measure --setup FILE --save`).
pub fn save_setup(path: &std::path::Path, setup: &Value) -> Result<(), String> {
    if wireskein_io::sniff_path(path) != Some(wireskein_io::Kind::WireSkein) {
        return Err(format!(
            "{}: the setup is kept in a WireSkein file only",
            path.display()
        ));
    }
    let j = wireskein_io::j::J::parse(&setup.to_string())?;
    let entry = wireskein_io::markers::view_measures_entry(&j);
    wireskein_io::markers::put_all(path, &[(wireskein_io::markers::VIEW_MEASURES, entry.as_bytes())])
}

/// Whether a section's path matches a glob as `states --section` matches it (`[` taken as itself).
pub fn section_matches(path: &str, pattern: &str) -> bool {
    wireskein_analysis::fnmatch(path, &pattern.replace('[', "[[]"))
}

/// The items worked out over a window (`json`, `text`).
pub struct Report {
    pub part: usize,
    pub range: (f64, f64),
    pub items: Vec<Value>,
    pub table: MeasureTable,
    all: bool,
    /// asked by section (a run's directory, or the verdicts): `sections` holds each one's
    pub by_section: bool,
    /// each section's (a run's or the verdicts'), when asked by section: its path, status and capture
    pub sections: Vec<(Section, Report)>,
}

/// A section measured: its path, its status as verify gave it, its capture's file.
pub struct Section {
    pub path: String,
    pub status: crate::run::RunStatus,
    pub file: String,
}

/// The recording opened and its table worked out (the module doc); a run's directory or the verdicts by section.
pub fn measure(r: &Request) -> Result<Report, String> {
    let out = measure_inner(r);
    // Python's worker stopped once all is worked out
    for p in &r.providers {
        p.stop();
    }
    out
}

fn measure_inner(r: &Request) -> Result<Report, String> {
    let run_dir = r.path.is_dir() || r.path.file_name().is_some_and(|n| n == "run.json");
    if !(run_dir || r.sections || r.section.is_some()) {
        let doc = crate::document::Document::open_path(r.path, r.part)?;
        let ticks = window_ticks(&doc, r.from, r.to)?;
        return over(r, doc, ticks);
    }
    let (dir, sections) = if run_dir {
        let run = crate::run::RunView::open(r.path)?;
        (std::path::PathBuf::from(&run.dir), run.sections)
    } else {
        let doc = crate::document::Document::open_path(r.path, r.part)?;
        let dir = r.path.parent().map(|p| p.to_path_buf()).unwrap_or_default();
        (dir, doc.verdicts)
    };
    let mut out = vec![];
    for sec in sections {
        if r.section.is_some_and(|g| !section_matches(&sec.path, g)) {
            continue;
        }
        // a run's section on its capture (none: no capture holds it), a verdict on the recording itself
        let (file, p) = if run_dir {
            let Some(file) = sec.file.clone() else { continue };
            let p = dir.join(&file);
            (file, p)
        } else {
            let name = r
                .path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            (name, r.path.to_path_buf())
        };
        let doc = crate::document::Document::open_path(&p, sec.part)?;
        let (a, b) = sec.window.unwrap_or((0, doc.n_ticks));
        // a window of its own within it: seconds from its start, cut at its end
        let hz = doc.tick_hz;
        let at = |x: f64| (a + (x * hz).round() as crate::Tick).clamp(a, b);
        let ticks = (r.from.map_or(a, at), r.to.map_or(b, at));
        if ticks.1 <= ticks.0 {
            return Err(format!(
                "{}: an empty window: {} .. {} s of a section {} s long",
                sec.path,
                r.from.unwrap_or(0.0),
                r.to.unwrap_or((b - a) as f64 / hz),
                (b - a) as f64 / hz
            ));
        }
        let rep = over(r, doc, ticks)?;
        out.push((
            Section {
                path: sec.path,
                status: sec.status,
                file,
            },
            rep,
        ));
    }
    if let Some(g) = r.section
        && out.is_empty()
    {
        return Err(format!("no section with a capture matches {g}"));
    }
    Ok(Report {
        part: r.part,
        range: (0.0, 0.0),
        items: vec![],
        table: MeasureTable::default(),
        all: r.all,
        by_section: true,
        sections: out,
    })
}

/// A window of seconds as ticks of the part (refused when empty).
fn window_ticks(
    doc: &crate::document::Document,
    from: Option<f64>,
    to: Option<f64>,
) -> Result<(crate::Tick, crate::Tick), String> {
    let (hz, n) = (doc.tick_hz, doc.n_ticks);
    let tick = |x: f64| ((x * hz).round() as crate::Tick).clamp(0, n);
    let (a, b) = (from.map_or(0, tick), to.map_or(n, tick));
    if b <= a {
        return Err(format!("an empty window: {} .. {} s", a as f64 / hz, b as f64 / hz));
    }
    Ok((a, b))
}

/// The table worked out over ticks `a..b` of the part open.
fn over(r: &Request, mut doc: crate::document::Document, (a, b): (crate::Tick, crate::Tick)) -> Result<Report, String> {
    if let Some(m) = &r.setup {
        doc.view_measures = Some(m.clone());
    }
    let hz = doc.tick_hz;
    let n = doc.n_ticks;
    let part = doc.part;
    let mut s = Session::new();
    for p in &r.providers {
        s.measures.providers.add(p.clone());
    }
    s.with_beside = false;
    s.open(doc);
    while s.step_jobs(1 << 14) {}
    if b <= a {
        return Err(format!("an empty window: {} .. {} s", a as f64 / hz, b as f64 / hz));
    }
    if (a, b) != (0, n) {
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
    Ok(Report {
        part,
        range: (a as f64 / hz, b as f64 / hz),
        items,
        table,
        all: r.all,
        by_section: false,
        sections: vec![],
    })
}

impl Report {
    /// As JSON (the module doc).
    pub fn json(&self) -> Value {
        if self.is_by_section() {
            return json!({
                "format": FORMAT,
                "sections": self.sections.iter().map(|(s, r)| {
                    let mut v = r.json();
                    let o = v.as_object_mut().expect("an object");
                    o.remove("format");
                    let mut out = serde_json::Map::new();
                    out.insert("path".into(), json!(s.path));
                    out.insert("status".into(), json!(status_name(s.status)));
                    out.insert("file".into(), json!(s.file));
                    out.extend(std::mem::take(o));
                    Value::Object(out)
                }).collect::<Vec<_>>(),
            });
        }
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
        if self.is_by_section() {
            if self.sections.is_empty() {
                return "no sections\n".into();
            }
            let mut out = String::new();
            for (s, r) in &self.sections {
                out.push_str(&format!("section {} ({}): {}, ", s.path, status_name(s.status), s.file));
                out.push_str(&r.text());
            }
            return out;
        }
        let t = crate::time::fmt_time;
        let mut out = format!("part {}, {} .. {}\n", self.part, t(self.range.0), t(self.range.1));
        if self.items.is_empty() {
            out.push_str(
                "nothing to measure: the recording keeps no items (add them in the app, or give --setup FILE.json or --measures FILE.py)\n",
            );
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

impl Report {
    /// Whether it was asked by section (a run's directory, or the verdicts).
    pub fn is_by_section(&self) -> bool {
        self.by_section
    }

    /// The limits that failed, said in a line ("limits failed: hi 37/40, D0 period 3/120"; a section's path
    /// before them), or None when every limit held (or none is set).
    pub fn failed(&self) -> Option<String> {
        let mut said = vec![];
        let mut one = |prefix: &str, t: &MeasureTable| {
            for c in t.checks.iter().filter(|c| !c.pass()) {
                let what = if c.quantity == Quantity::Custom {
                    c.line.clone()
                } else {
                    format!("{} {}", c.line, c.quantity.key())
                };
                said.push(format!("{prefix}{what} {}/{}", c.failed, c.checked));
            }
        };
        if self.sections.is_empty() {
            one("", &self.table);
        }
        for (s, r) in &self.sections {
            one(&format!("{}: ", s.path), &r.table);
        }
        (!said.is_empty()).then(|| format!("limits failed: {}", said.join(", ")))
    }
}

fn status_name(s: crate::run::RunStatus) -> &'static str {
    use crate::run::RunStatus as S;
    match s {
        S::None => "none",
        S::Measured => "measured",
        S::Ok => "ok",
        S::Unchecked => "unchecked",
        S::Ng => "ng",
    }
}
