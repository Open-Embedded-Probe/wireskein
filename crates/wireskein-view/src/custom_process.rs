//! A provider of items of one's own that runs a program (`ProcessProvider`): Python's (`python -m
//! wireskein.measures FILE.py ...`, src/wireskein/measures.py) is the one it is made for. Not in the web app (no
//! processes there): an item of its provider keeps its definition and its row says it cannot be worked out.
//!
//! An item of it names a function and the lines it reads: `ripple(A0)`, `skew(D0, "CH 2")` (a name with other
//! characters between `"` or `` ` ``). Worked out, the program is started once for the item's windows, given a
//! request on its standard input and answering on its standard output, each one JSON document
//! (`wireskein-measure/1`):
//!
//! ```text
//! {"format": "wireskein-measure/1", "function": "ripple", "lines": ["A0"],
//!  "windows": [[START, END], ...],                      seconds from the recording's start, in time order
//!  "data": {"A0": {"kind": "analog", "unit": "V", "t0": S, "dt": S, "values": [...]},  over the range and a sample
//!                                                                                     past each end, as shown
//!           "D0": {"kind": "digital", "level": 0 | 1, "edges": [S, ...]}},           its level at the range's start
//!                                                                                     and its changes in it
//!  "table": {"A0.top": 1.0, "P": 0.25, ...}}            the table's values over the range so far (lines' and items')
//! -> {"values": [x | null, ...]}  a value a window, or {"error": "why"}
//! ```
//!
//! What it reads is capped (`MAX_VALUES` samples and changes in all): a longer range is refused with its reason.

use crate::Tick;
use crate::custom::{Custom, Known, MeasureProvider, Prepared};
use crate::document::Document;
use serde_json::{Value, json};
use std::io::Write;
use std::process::{Command, Stdio};

/// The most samples and changes, of all its lines, an item of a program reads at once.
pub const MAX_VALUES: usize = 4_000_000;
/// The request's and answer's format.
pub const FORMAT: &str = "wireskein-measure/1";

/// A provider that runs a program for each item worked out (the module doc).
#[derive(Clone, Debug)]
pub struct ProcessProvider {
    /// its name as an item's `provider` gives it ("python")
    pub kind: String,
    /// the program and its arguments
    pub program: Vec<String>,
}

impl ProcessProvider {
    /// Python's: `PYTHON -m wireskein.measures FILE...` (`python`: WIRESKEIN_PYTHON, else python3, python on
    /// Windows), the files defining the functions.
    pub fn python(python: Option<String>, files: &[String]) -> ProcessProvider {
        let py = python
            .or_else(|| std::env::var("WIRESKEIN_PYTHON").ok().filter(|x| !x.is_empty()))
            .unwrap_or_else(|| if cfg!(windows) { "python" } else { "python3" }.into());
        let mut program = vec![py, "-m".into(), "wireskein.measures".into()];
        program.extend(files.iter().cloned());
        ProcessProvider {
            kind: "python".into(),
            program,
        }
    }
}

/// An item's text read: its function and its lines.
pub fn parse_call(text: &str) -> Result<(String, Vec<String>), String> {
    let t = text.trim();
    let (f, rest) = t
        .split_once('(')
        .ok_or_else(|| format!("{t}: a function and its lines, as ripple(A0)"))?;
    let f = f.trim();
    if f.is_empty() || !f.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.') {
        return Err(format!("{f}: not a function's name"));
    }
    let inner = rest.strip_suffix(')').ok_or(") missing at the end")?;
    let mut lines = vec![];
    let cs: Vec<char> = inner.chars().collect();
    let mut i = 0;
    loop {
        while i < cs.len() && cs[i].is_whitespace() {
            i += 1;
        }
        if i >= cs.len() {
            break;
        }
        let name: String = if cs[i] == '"' || cs[i] == '`' {
            let q = cs[i];
            let end = cs[i + 1..]
                .iter()
                .position(|&c| c == q)
                .ok_or_else(|| format!("{q} not closed"))?;
            let n = cs[i + 1..i + 1 + end].iter().collect();
            i += end + 2;
            n
        } else {
            let s = i;
            while i < cs.len() && cs[i] != ',' && !cs[i].is_whitespace() {
                i += 1;
            }
            cs[s..i].iter().collect()
        };
        if name.is_empty() {
            return Err("a line's name missing".into());
        }
        lines.push(name);
        while i < cs.len() && cs[i].is_whitespace() {
            i += 1;
        }
        if i < cs.len() {
            if cs[i] != ',' {
                return Err(format!("{}: a comma between the lines", cs[i]));
            }
            i += 1;
        }
    }
    Ok((f.to_string(), lines))
}

/// A line taken out of the document for a program.
enum Taken {
    Analog {
        unit: String,
        t0: f64,
        dt: f64,
        values: Vec<f64>,
    },
    Digital {
        level: u8,
        edges: Vec<Tick>,
    },
}

struct ProcessRun {
    program: Vec<String>,
    function: String,
    lines: Vec<(String, Taken)>,
}

impl MeasureProvider for ProcessProvider {
    fn kind(&self) -> &str {
        &self.kind
    }
    fn prepare(&self, item: &Custom, doc: &Document, (a, b): (Tick, Tick)) -> Result<Box<dyn Prepared>, String> {
        let (function, names) = parse_call(&item.expr)?;
        let mut lines: Vec<(String, Taken)> = vec![];
        let mut count = 0usize;
        for n in names {
            if lines.iter().any(|x| x.0 == n) {
                continue;
            }
            let t = if let Some(l) = doc.analog.iter().find(|l| l.name == n) {
                let len = l.values.len();
                let s0 = (((a as f64 - l.t0) / l.dt).floor() - 1.0).max(0.0) as usize;
                let s1 = ((((b as f64 - l.t0) / l.dt).ceil() + 1.0).max(0.0) as usize).min(len);
                let s0 = s0.min(s1);
                count += s1 - s0;
                if count > MAX_VALUES {
                    return Err(format!(
                        "more than {MAX_VALUES} samples and changes in the range: narrow it"
                    ));
                }
                Taken::Analog {
                    unit: l.unit.clone(),
                    t0: l.t0 + s0 as f64 * l.dt,
                    dt: l.dt,
                    values: l.values[s0..s1].iter().map(|&v| l.map(v) as f64).collect(),
                }
            } else if let Some(i) = doc.line_index(&n) {
                let l = &doc.lines[i];
                let mut edges = vec![];
                let mut pos = a;
                while pos < b {
                    let cap = MAX_VALUES + 1 - count.min(MAX_VALUES);
                    let start = edges.len();
                    let whole = l.src.edges_in(pos, b, cap, &mut edges);
                    count += edges.len() - start;
                    if count > MAX_VALUES {
                        return Err(format!(
                            "more than {MAX_VALUES} samples and changes in the range: narrow it"
                        ));
                    }
                    pos = if whole {
                        b
                    } else {
                        edges.last().map(|&e| e + 1).unwrap_or(b)
                    };
                }
                Taken::Digital {
                    level: crate::measure::level_before(l, a),
                    edges,
                }
            } else {
                return Err(format!("{n} is not a line"));
            };
            lines.push((n, t));
        }
        Ok(Box::new(ProcessRun {
            program: self.program.clone(),
            function,
            lines,
        }))
    }
    fn lines(&self, item: &Custom) -> Vec<String> {
        parse_call(&item.expr).map(|x| x.1).unwrap_or_default()
    }
    fn check(&self, item: &Custom, doc: &Document) -> Result<(), String> {
        let (_, lines) = parse_call(&item.expr)?;
        for n in lines {
            if doc.line_index(&n).is_none() && !doc.analog.iter().any(|l| l.name == n) {
                return Err(format!("no line {n}"));
            }
        }
        Ok(())
    }
}

impl ProcessRun {
    fn request(&self, windows: &[(Tick, Tick)], hz: f64, known: &Known) -> Value {
        let s = |t: f64| t / hz;
        let mut data = serde_json::Map::new();
        for (n, t) in &self.lines {
            let v = match t {
                Taken::Analog { unit, t0, dt, values } => json!({
                    "kind": "analog", "unit": unit, "t0": s(*t0), "dt": s(*dt),
                    // not a number as null
                    "values": values.iter().map(|&x| x.is_finite().then_some(x)).collect::<Vec<_>>(),
                }),
                Taken::Digital { level, edges } => json!({
                    "kind": "digital", "level": level,
                    "edges": edges.iter().map(|&e| s(e as f64)).collect::<Vec<_>>(),
                }),
            };
            data.insert(n.clone(), v);
        }
        let mut table = serde_json::Map::new();
        for (l, q, x) in &known.lines {
            table.insert(format!("{l}.{}", q.key()), json!(x));
        }
        for it in &known.items {
            if let Some(x) = it.value {
                table.insert(it.name.clone(), json!(x));
            }
        }
        json!({
            "format": FORMAT,
            "function": self.function,
            "lines": self.lines.iter().map(|x| x.0.clone()).collect::<Vec<_>>(),
            "windows": windows.iter().map(|&(a, b)| [s(a as f64), s(b as f64)]).collect::<Vec<_>>(),
            "data": data,
            "table": table,
        })
    }
}

impl Prepared for ProcessRun {
    fn values(&mut self, windows: &[(Tick, Tick)], tick_hz: f64, known: &Known) -> Result<Vec<f64>, String> {
        let req = serde_json::to_vec(&self.request(windows, tick_hz.max(f64::MIN_POSITIVE), known))
            .map_err(|e| e.to_string())?;
        let (prog, args) = self.program.split_first().ok_or("no program")?;
        let mut child = Command::new(prog)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("{prog}: {e}"))?;
        // written from another thread, so a program answering before it has read it all does not stop both
        let mut stdin = child.stdin.take().ok_or("no standard input")?;
        let writer = std::thread::spawn(move || stdin.write_all(&req));
        let out = child.wait_with_output().map_err(|e| format!("{prog}: {e}"))?;
        let _ = writer.join();
        let answer: Result<Value, _> = serde_json::from_slice(&out.stdout);
        let why = || {
            let err = String::from_utf8_lossy(&out.stderr);
            let last = err.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("");
            format!(
                "{prog} ended with {}{}{last}",
                out.status,
                if last.is_empty() { "" } else { ": " }
            )
        };
        let v = match answer {
            Ok(v) => v,
            Err(_) if !out.status.success() => return Err(why()),
            Err(e) => return Err(format!("{prog}: not an answer: {e}")),
        };
        if let Some(e) = v.get("error").and_then(Value::as_str) {
            return Err(e.to_string());
        }
        let vs = v
            .get("values")
            .and_then(Value::as_array)
            .ok_or_else(|| format!("{prog}: an answer without values"))?;
        if vs.len() != windows.len() {
            return Err(format!("{prog}: {} values for {} windows", vs.len(), windows.len()));
        }
        Ok(vs.iter().map(|x| x.as_f64().unwrap_or(f64::NAN)).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calls_read() {
        assert_eq!(parse_call("ripple(A0)").unwrap(), ("ripple".into(), vec!["A0".into()]));
        assert_eq!(
            parse_call(" skew ( D0 , \"CH 2\" ) ").unwrap(),
            ("skew".into(), vec!["D0".into(), "CH 2".into()])
        );
        assert_eq!(parse_call("n()").unwrap(), ("n".into(), vec![]));
        for bad in ["ripple", "(A0)", "r(A0", "r(A0 A1)", "r(\"A0)", "a b(A0)", "r(A0,,A1)"] {
            assert!(parse_call(bad).is_err(), "{bad}");
        }
    }
}
