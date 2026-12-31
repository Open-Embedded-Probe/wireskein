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
//!
//! A program that serves (`ProcessProvider::serve`: Python's `--serve`) is started once and kept: each request one
//! line of JSON on its standard input, each answer one line on its standard output, so moving the view does not start
//! it again. It is started again when it has ended (the next request), stopped when it does not answer in
//! `ProcessProvider::timeout`, and stopped when the provider goes or the app ends (`stop`, `custom::stop_every`;
//! its standard input closed, so it ends by itself too when the app is killed).

use crate::Tick;
use crate::custom::{Custom, Known, MeasureProvider, Prepared};
use crate::document::Document;
use serde_json::{Value, json};
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The most samples and changes, of all its lines, an item of a program reads at once.
pub const MAX_VALUES: usize = 4_000_000;
/// The request's and answer's format.
pub const FORMAT: &str = "wireskein-measure/1";

/// How long a program that serves has to answer a request by default (then it is stopped).
pub const TIMEOUT: Duration = Duration::from_secs(300);
/// The last lines of a program's standard error kept (the last one says why it ended).
const ERR_LINES: usize = 20;

/// A provider that runs a program for the items it works out (the module doc).
#[derive(Clone, Debug)]
pub struct ProcessProvider {
    /// its name as an item's `provider` gives it ("python")
    pub kind: String,
    /// the program and its arguments
    pub program: Vec<String>,
    /// the argument that makes it serve, kept running (None: started for each item)
    pub serve: Option<String>,
    /// how long a program that serves has to answer
    pub timeout: Duration,
    /// the program serving, when it is running (shared by the provider's clones)
    worker: Arc<Mutex<Option<Worker>>>,
}

impl ProcessProvider {
    /// A program started for each item (`serve` None) or once and kept (`serve`: the argument that makes it serve).
    pub fn new(kind: &str, program: Vec<String>, serve: Option<String>) -> ProcessProvider {
        ProcessProvider {
            kind: kind.into(),
            program,
            serve,
            timeout: TIMEOUT,
            worker: Default::default(),
        }
    }

    /// Python's: `PYTHON -m wireskein.measures FILE... --serve` (`python`: WIRESKEIN_PYTHON, else python3, python on
    /// Windows), the files defining the functions; kept running.
    pub fn python(python: Option<String>, files: &[String]) -> ProcessProvider {
        let py = python
            .or_else(|| std::env::var("WIRESKEIN_PYTHON").ok().filter(|x| !x.is_empty()))
            .unwrap_or_else(|| if cfg!(windows) { "python" } else { "python3" }.into());
        let mut program = vec![py, "-P".into(), "-m".into(), "wireskein.measures".into()];
        program.extend(files.iter().cloned());
        ProcessProvider::new("python", program, Some("--serve".into()))
    }

    /// The program serving stopped (started again by the next request).
    pub fn stop(&self) {
        self.worker.lock().unwrap_or_else(|e| e.into_inner()).take();
    }

    /// The process id of the program serving, while it runs.
    pub fn worker_pid(&self) -> Option<u32> {
        let mut g = self.worker.lock().unwrap_or_else(|e| e.into_inner());
        let w = g.as_mut()?;
        w.child.try_wait().ok().flatten().is_none().then(|| w.child.id())
    }
}

/// A program kept running: its standard input written by a thread of its own (a request that fills the pipe while
/// the program does not read does not hold the job past the timeout), its standard output read by one into lines,
/// its standard error's last lines kept by another.
pub(crate) struct Worker {
    child: Child,
    to: Option<Sender<Vec<u8>>>,
    lines: Receiver<std::io::Result<String>>,
    err: Arc<Mutex<VecDeque<String>>>,
}

impl std::fmt::Debug for Worker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Worker({})", self.child.id())
    }
}

impl Worker {
    fn start(program: &[String], serve: &str) -> Result<Worker, String> {
        let (prog, args) = program.split_first().ok_or("no program")?;
        let mut child = Command::new(prog)
            .args(args)
            .arg(serve)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("{prog}: {e}"))?;
        let mut stdin = child.stdin.take().ok_or("no standard input")?;
        let stdout = child.stdout.take().ok_or("no standard output")?;
        let stderr = child.stderr.take().ok_or("no standard error")?;
        let (to, from) = channel::<Vec<u8>>();
        std::thread::spawn(move || {
            for req in from {
                if stdin.write_all(&req).and_then(|_| stdin.flush()).is_err() {
                    break;
                }
            }
        });
        let (tx, lines) = channel();
        std::thread::spawn(move || {
            for l in BufReader::new(stdout).lines() {
                let end = l.is_err();
                if tx.send(l).is_err() || end {
                    break;
                }
            }
        });
        let err: Arc<Mutex<VecDeque<String>>> = Default::default();
        let keep = err.clone();
        std::thread::spawn(move || {
            let mut r = BufReader::new(stderr);
            let mut buf = vec![];
            while r.read_until(b'\n', &mut buf).is_ok_and(|n| n > 0) {
                let mut g = keep.lock().unwrap_or_else(|e| e.into_inner());
                g.push_back(String::from_utf8_lossy(&buf).trim_end().to_string());
                if g.len() > ERR_LINES {
                    g.pop_front();
                }
                buf.clear();
            }
        });
        Ok(Worker {
            child,
            to: Some(to),
            lines,
            err,
        })
    }

    /// Why it ended (or stopped answering): its status and its standard error's last line.
    fn why(&mut self, prog: &str) -> String {
        // its standard error read to its end a moment
        std::thread::sleep(Duration::from_millis(50));
        let status = match self.child.try_wait() {
            Ok(Some(s)) => format!("ended with {s}"),
            _ => "stopped answering".into(),
        };
        let g = self.err.lock().unwrap_or_else(|e| e.into_inner());
        let last = g
            .iter()
            .rev()
            .find(|l| !l.trim().is_empty())
            .cloned()
            .unwrap_or_default();
        format!("{prog} {status}{}{last}", if last.is_empty() { "" } else { ": " })
    }
}

impl Drop for Worker {
    /// Its standard input closed (it ends by itself), then stopped and waited for.
    fn drop(&mut self) {
        self.to.take();
        let _ = self.child.kill();
        let _ = self.child.wait();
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
    serve: Option<String>,
    timeout: Duration,
    worker: Arc<Mutex<Option<Worker>>>,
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
            serve: self.serve.clone(),
            timeout: self.timeout,
            worker: self.worker.clone(),
            function,
            lines,
        }))
    }
    fn lines(&self, item: &Custom) -> Vec<String> {
        parse_call(&item.expr).map(|x| x.1).unwrap_or_default()
    }
    fn stop(&self) {
        ProcessProvider::stop(self);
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

impl ProcessRun {
    fn ask(&self, serve: &str, req: Vec<u8>) -> Result<Value, String> {
        ask_served(&self.program, serve, self.timeout, &self.worker, req)
    }
}

/// A request asked of a program serving, kept in `worker` (started when none runs or the one there has ended; once
/// again when one that was running ends without an answer: it may have ended on its own before), its answer: one
/// line of JSON each way. Stopped when it does not answer in `timeout`.
pub(crate) fn ask_served(
    program: &[String],
    serve: &str,
    timeout: Duration,
    worker: &Mutex<Option<Worker>>,
    mut req: Vec<u8>,
) -> Result<Value, String> {
    {
        let prog = program.first().cloned().unwrap_or_default();
        req.push(b'\n');
        let mut g = worker.lock().unwrap_or_else(|e| e.into_inner());
        for again in [true, false] {
            if g.as_mut().is_some_and(|w| w.child.try_wait().ok().flatten().is_some()) {
                *g = None;
            }
            let fresh = g.is_none();
            if fresh {
                *g = Some(Worker::start(program, serve)?);
            }
            let w = g.as_mut().expect("started");
            let sent = w.to.as_ref().is_some_and(|t| t.send(req.clone()).is_ok());
            let got = if sent {
                w.lines.recv_timeout(timeout)
            } else {
                Err(RecvTimeoutError::Disconnected)
            };
            match got {
                Ok(Ok(line)) => {
                    return serde_json::from_str(&line).map_err(|e| format!("{prog}: not an answer: {e}"));
                }
                Err(RecvTimeoutError::Timeout) => {
                    *g = None;
                    return Err(format!("{prog}: no answer in {} s: stopped", timeout.as_secs_f64()));
                }
                Ok(Err(_)) | Err(RecvTimeoutError::Disconnected) => {
                    let why = w.why(&prog);
                    *g = None;
                    if fresh || !again {
                        return Err(why);
                    }
                }
            }
        }
        Err(format!("{prog}: no answer"))
    }
}

/// The process id of the program serving in `worker`, while it runs.
pub(crate) fn served_pid(worker: &Mutex<Option<Worker>>) -> Option<u32> {
    let mut g = worker.lock().unwrap_or_else(|e| e.into_inner());
    let w = g.as_mut()?;
    w.child.try_wait().ok().flatten().is_none().then(|| w.child.id())
}

impl ProcessRun {
    /// The request run by a program started for it alone, its answer.
    fn once(&self, req: Vec<u8>) -> Result<Value, String> {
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
        match answer {
            Ok(v) => Ok(v),
            Err(_) if !out.status.success() => Err(why()),
            Err(e) => Err(format!("{prog}: not an answer: {e}")),
        }
    }
}

impl Prepared for ProcessRun {
    fn values(&mut self, windows: &[(Tick, Tick)], tick_hz: f64, known: &Known) -> Result<Vec<f64>, String> {
        let req = serde_json::to_vec(&self.request(windows, tick_hz.max(f64::MIN_POSITIVE), known))
            .map_err(|e| e.to_string())?;
        let prog = self.program.first().cloned().unwrap_or_default();
        let v = match &self.serve {
            Some(serve) => self.ask(serve, req)?,
            None => self.once(req)?,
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
