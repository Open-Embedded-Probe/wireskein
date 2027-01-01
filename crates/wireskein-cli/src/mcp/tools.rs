//! The MCP server's tools (Python's `Server.t_*`): each its arguments, as `shape::arguments` read them, to its answer.

use super::app::{self, No};
use super::server::Server;
use super::shape::{base64, cut, dict, of_keys, rows, seconds, summarize, with_fields};
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use wireskein_io::j::{J, py_str};
use wireskein_io::pyfmt::{g, py_float};

/// The request running was cancelled: the program it waits for is stopped.
pub static GONE: AtomicBool = AtomicBool::new(false);

/// The characters of an answer's text at most, unless `max_chars` says.
const MAX_CHARS: i64 = 200_000;

/// A tool's answer: a document, or a picture (its PNG and what to say with it).
pub enum Answer {
    Doc(J),
    Picture(Vec<u8>, J),
}

impl Answer {
    /// As tools/call gives it.
    pub fn result(self) -> J {
        match self {
            Answer::Doc(v) => {
                let v = match v {
                    J::Dict(_) => v,
                    v => dict([("result", v)]),
                };
                let text = dict([("type", "text".into()), ("text", v.dumps_py().into())]);
                result(vec![text], v, false)
            }
            Answer::Picture(png, meta) => {
                let picture = dict([
                    ("type", "image".into()),
                    ("data", base64(&png).into()),
                    ("mimeType", "image/png".into()),
                ]);
                let text = dict([("type", "text".into()), ("text", meta.dumps_py().into())]);
                result(vec![picture, text], meta, false)
            }
        }
    }
}

/// A tool's error, as tools/call gives it.
pub fn failed(why: &str) -> J {
    let text = dict([("type", "text".into()), ("text", why.into())]);
    result(vec![text], dict([("error", why.into())]), true)
}

fn result(content: Vec<J>, structured: J, error: bool) -> J {
    dict([
        ("content", J::List(content)),
        ("structuredContent", structured),
        ("isError", J::Bool(error)),
    ])
}

/// A path as another working directory needs it (Python's `abspath(expanduser(p))`).
pub fn absolute(p: &str) -> String {
    let home = || std::env::var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).ok();
    let p = match p.strip_prefix('~') {
        Some(rest) if rest.is_empty() || rest.starts_with(std::path::is_separator) => {
            home().map_or(p.to_string(), |h| h + rest)
        }
        _ => p.to_string(),
    };
    let mut out = PathBuf::new();
    for c in std::path::absolute(&p).unwrap_or_else(|_| p.into()).components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out.to_string_lossy().into_owned()
}

/// Where an answer is saved: not over a recording, which would be lost, nor over another file unless `overwrite` says so.
fn to_save(a: &J, k: &str) -> Result<Option<String>, String> {
    let Some(at) = a.get(k).s().filter(|p| !p.is_empty()).map(absolute) else {
        return Ok(None);
    };
    let kind = wireskein_io::sniff_path(Path::new(&at));
    if kind.is_some_and(|k| k != wireskein_io::Kind::Csv) {
        return Err(format!(
            "{at} is a recording: it is not written over, name another file"
        ));
    }
    if Path::new(&at).exists() && !a.get("overwrite").truthy() {
        return Err(format!("{at} is there already: another path, or overwrite true"));
    }
    Ok(Some(at))
}

fn write(at: &str, data: &[u8]) -> Result<(), String> {
    std::fs::write(at, data).map_err(|e| wireskein_io::attach::os_error(&e, Path::new(at)))
}

fn need<'a>(a: &'a J, k: &str) -> Result<&'a J, String> {
    Some(a.get(k))
        .filter(|v| !v.is_null())
        .ok_or_else(|| format!("{k} is needed"))
}

/// An argument, or what stands for it.
fn or(a: &J, k: &str, otherwise: impl Into<J>) -> J {
    match a.get(k) {
        J::Null => otherwise.into(),
        v => v.clone(),
    }
}

fn path_of(a: &J) -> String {
    absolute(a.get("path").s().unwrap_or(""))
}

/// The command line's `--KEY N` of a whole number given.
fn whole(a: &J, k: &str) -> Vec<String> {
    (a.get(k).i().map(|n| vec![format!("--{k}"), n.to_string()])).unwrap_or_default()
}

/// The texts of a list, with commas.
fn joined(v: &J) -> String {
    v.list().iter().map(py_str).collect::<Vec<_>>().join(",")
}

/// A command run to its end.
struct Done {
    code: i32,
    out: String,
    err: String,
}

impl Done {
    /// Why it failed, as it says it: a usage error without the usage before it.
    fn why(&self) -> String {
        let said = if self.err.is_empty() { &self.out } else { &self.err }.trim();
        let said = match self.code == 2 && said.starts_with("usage:") {
            true => said.lines().last().unwrap_or(""),
            false => said,
        };
        let more = said.chars().count().saturating_sub(4000);
        match said.chars().skip(more).collect::<String>() {
            s if s.is_empty() => format!("exit {}", self.code),
            s => s,
        }
    }

    /// What it says on stderr, a line each.
    fn notes(&self) -> Vec<J> {
        (self.err.lines().filter(|l| !l.trim().is_empty()))
            .map(J::from)
            .collect()
    }
}

/// `doc` with its notes, when there are any.
fn noted(mut doc: J, notes: Vec<J>) -> J {
    if !notes.is_empty() {
        doc.set("notes", notes);
    }
    doc
}

/// A command line as a shell splits it: words, quotes around some.
fn words(text: &str) -> Vec<String> {
    let (mut out, mut quote): (Vec<String>, _) = (vec![], None);
    let mut open = false;
    for c in text.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (None, '"' | '\'') => {
                quote = Some(c);
                if !open {
                    out.push(String::new());
                }
                open = true;
            }
            (None, c) if c.is_whitespace() => open = false,
            (_, c) => {
                if !open {
                    out.push(String::new());
                }
                open = true;
                if let Some(w) = out.last_mut() {
                    w.push(c)
                }
            }
        }
    }
    out
}

/// The command line run with `args`, for `timeout` seconds at most: this one again, or WIRESKEIN_MCP_CLI.
fn run(args: &[String], timeout: f64) -> Result<Done, String> {
    let not = |e: std::io::Error| format!("the command line could not run: {e}");
    let own = std::env::var("WIRESKEIN_MCP_CLI")
        .map(|t| words(&t))
        .unwrap_or_default();
    let mut c = match own.split_first() {
        Some((program, first)) => {
            let mut c = Command::new(program);
            c.args(first);
            c
        }
        None => Command::new(std::env::current_exe().map_err(not)?),
    };
    c.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = c.spawn().map_err(not)?;
    fn all(from: Option<impl Read + Send + 'static>) -> std::thread::JoinHandle<String> {
        std::thread::spawn(move || {
            let mut b = vec![];
            if let Some(mut f) = from {
                f.read_to_end(&mut b).ok();
            }
            String::from_utf8_lossy(&b).replace("\r\n", "\n")
        })
    }
    let (out, err) = (all(child.stdout.take()), all(child.stderr.take()));
    let end = Instant::now() + Duration::from_secs_f64(timeout.clamp(0.0, 1e8));
    let mut nap = Duration::from_millis(2);
    let status = loop {
        if let Some(s) = child.try_wait().map_err(not)? {
            break s;
        }
        if GONE.load(Ordering::Relaxed) {
            child.kill().ok();
            child.wait().ok();
            return Err("cancelled".into());
        }
        if Instant::now() >= end {
            child.kill().ok();
            child.wait().ok();
            return Err(format!("not done in {} s (timeout)", g(timeout, 6)));
        }
        std::thread::sleep(nap);
        nap = (nap * 2).min(Duration::from_millis(50));
    };
    Ok(Done {
        code: status.code().unwrap_or(-1),
        out: out.join().unwrap_or_default(),
        err: err.join().unwrap_or_default(),
    })
}

/// The command line run with `args`: its JSON document, its output as written and its notes (stderr). Exit 1 with a
/// document on stdout is an answer (a recording that lost data: its INCOMPLETE lines in the notes; a summary whose
/// verdict fails); without one, an error.
pub fn run_json(args: &[String], timeout: f64) -> Result<(J, String, Vec<J>), String> {
    let p = run(args, timeout)?;
    if matches!(p.code, 0 | 1) {
        match J::parse(&p.out) {
            Ok(doc) if !doc.is_null() => {
                let notes = p.notes();
                return Ok((doc, p.out, notes));
            }
            _ if p.code == 0 => {
                return Err(format!("the command line's output is not JSON: {}", cut(&p.out, 400).0));
            }
            _ => {}
        }
    }
    Err(p.why())
}

fn args_of<const N: usize>(words: [&str; N]) -> Vec<String> {
    words.into_iter().map(String::from).collect()
}

/// The command line's arguments for what narrows a reading: hints, part, window, pins, thresholds, segment.
fn narrow(a: &J, of: &[&str]) -> Result<Vec<String>, String> {
    let given = |k: &str| {
        of.contains(&k)
            .then(|| a.get(k))
            .filter(|v| !v.is_null())
            .unwrap_or(&J::Null)
    };
    let mut args = vec![];
    let h = given("hints");
    if h.truthy() {
        // (names, JSON or `saved` as --hint takes them)
        args.push(format!("--hint={}", h.s().map_or_else(|| h.dumps_py(), String::from)));
    }
    if !given("part").is_null() {
        args.extend(whole(a, "part"));
    }
    if given("window").truthy() {
        args.push("--window".into());
        for x in given("window").list() {
            args.push(py_float(seconds(x)?));
        }
    }
    if given("pins").truthy() {
        args.extend(["--pins".into(), joined(given("pins"))]);
    }
    for (name, v) in given("threshold").items() {
        let v = match v {
            J::List(_) => joined(v),
            v => py_str(v),
        };
        args.extend(["--threshold".into(), format!("{name}={v}")]);
    }
    if given("segment").truthy() {
        args.extend(["--segment".into(), py_str(given("segment"))]);
    }
    Ok(args)
}

const NARROWED: &[&str] = &["hints", "part", "window", "pins", "threshold", "segment"];

/// A document of the command line: whole or its summary, saved when asked.
fn document(args: &[String], a: &J) -> Result<J, String> {
    let to = to_save(a, "out")?;
    let (doc, text, notes) = run_json(args, a.f_or("timeout", 600.0))?;
    if let Some(to) = &to {
        write(to, text.as_bytes())?;
    }
    let (notes, saved) = (J::List(notes), J::from(to));
    if a.get("detail").s() != Some("full") {
        let most = a.get("max_items").i().unwrap_or(20).max(0) as usize;
        return Ok(dict([
            ("summary", summarize(&doc, most)),
            ("notes", notes),
            ("saved", saved),
        ]));
    }
    let most = or(a, "max_chars", MAX_CHARS).i().unwrap_or(MAX_CHARS).max(0) as usize;
    Ok(match cut(&text, most) {
        (_, false) => dict([("document", doc), ("notes", notes), ("saved", saved)]),
        (head, true) => dict([
            ("document_text", head.into()),
            (
                "truncated",
                format!(
                    "the first {most} of {} characters (`out` writes it all)",
                    text.chars().count()
                )
                .into(),
            ),
            ("notes", notes),
            ("saved", saved),
        ]),
    })
}

/// The texts and files an answer of /api/command carries (outcomes, then what its jobs delivered).
fn texts(answer: &J, most: usize) -> Vec<J> {
    let mut out = vec![];
    let all = answer
        .get("outcomes")
        .list()
        .iter()
        .chain(answer.get("deliveries").list());
    for o in all {
        let of = |k: &str| o.get(k).clone();
        match o.get("kind").s() {
            Some("text") => {
                let text = o.get("text").s().unwrap_or("");
                let n = text.chars().count();
                let mut e = dict([
                    ("name", of("name")),
                    ("mime", of("mime")),
                    ("saved", of("saved")),
                    ("chars", n.into()),
                ]);
                if !o.get("saved").truthy() {
                    let (head, more) = cut(text, most);
                    e.set("text", head);
                    if more {
                        e.set(
                            "truncated",
                            format!("the first {most} of {n} characters (save_to writes it all)"),
                        );
                    }
                }
                out.push(e);
            }
            Some("file") => out.push(dict([
                ("name", of("name")),
                ("mime", of("mime")),
                ("size", of("size")),
                ("saved", of("saved")),
            ])),
            Some("failed" | "notice") => out.push(o.clone()),
            _ => {}
        }
    }
    out
}

impl Server {
    /// A tool's answer; Err: why it could not do what it was asked.
    pub fn call(&self, name: &str, a: &J) -> Result<Answer, String> {
        let doc = match name {
            "gui_tabs" => self.tabs(),
            "gui_open" => self.post(
                "/api/open",
                &[],
                dict([("path", path_of(a).into()), ("wait", or(a, "wait", true))]),
                Some(a.f_or("timeout", 600.0) + 10.0),
            ),
            "gui_tab" => self.tab(a),
            "gui_state" => {
                let st = self.get("/api/state", &[("tab", a.get("tab").clone())])?;
                let fields: Vec<&str> = a.get("fields").list().iter().filter_map(J::s).collect();
                if fields.is_empty() || !matches!(st, J::Dict(_)) {
                    return Ok(Answer::Doc(st));
                }
                let of = fields.iter().map(|k| (k.to_string(), st.get(k).clone()));
                Ok(J::Dict(of.collect()))
            }
            "gui_claims" => self.of_tab("/api/claims", a, &[]),
            "gui_rows" => self.rows(a),
            "gui_measure" => self.of_tab("/api/measure", a, &["scope", "t0", "t1", "from", "to", "lines"]),
            "gui_set_limit" => self.set_limit(a),
            "gui_periods" => self.panel("Periods", a, vec![], "periods", "/api/periods", &[]),
            "gui_delays" => {
                let page = [("first", or(a, "first", 0)), ("count", or(a, "count", 200))];
                self.panel("Delays", a, vec![], "delays", "/api/delays", &page)
            }
            "gui_pattern" => {
                let run = if a.get("run").truthy() {
                    vec![dict([("Pattern", "Run".into())])]
                } else {
                    vec![]
                };
                self.panel("Pattern", a, run, "pattern", "/api/pattern", &[])
            }
            "gui_command" => self.commanded(a),
            "gui_commands" => {
                let mut all = self.get("/api/commands", &[])?;
                let q = a.get("query").s().unwrap_or("").to_lowercase();
                if let J::List(v) = &mut all {
                    v.retain(|c| q.is_empty() || c.dumps_py().to_lowercase().contains(&q));
                }
                Ok(dict([("commands", all)]))
            }
            "gui_analyze" => self.analyze(a),
            "gui_marker" => self.marker(a),
            "gui_note" => {
                let text = dict([("text", a.get("text").clone())]);
                self.command(vec![dict([("AddNote", text)])], a.get("tab"), None, None)
            }
            "gui_export" => self.export(a),
            "gui_screenshot" => {
                let (png, meta) = self.screenshot(a)?;
                return Ok(Answer::Picture(png, meta));
            }
            "gui_wait_event" => {
                let t = a.f_or("timeout", 30.0).clamp(0.0, 300.0);
                let kinds = Some(a.get("kinds")).filter(|k| k.truthy()).unwrap_or(&J::Null);
                let q = [
                    ("since", a.get("since").clone()),
                    ("kinds", kinds.clone()),
                    ("timeout", t.into()),
                ];
                let r = self.req("GET", "/api/events", &q, None, Some(t + 15.0))?;
                let events = r.get("events").list().to_vec();
                let none = events.is_empty();
                Ok(dict([
                    ("events", events.into()),
                    ("next", r.get("next").clone()),
                    ("timeout", none.into()),
                ]))
            }
            "gui_summary" => self.of_tab("/api/summary", a, &[]),
            "summarize_file" => summarize_file(a),
            "analyze_file" => {
                let select = a.get("select").list();
                let mode = match select.is_empty() {
                    true => a.get("mode").s().unwrap_or("final"),
                    false => "select",
                };
                let mut args = args_of(["analyze", &path_of(a), "--mode", mode]);
                args.extend(narrow(a, NARROWED)?);
                if !select.is_empty() {
                    if let Some(bad) = select.iter().map(py_str).find(|x| x.starts_with('-')) {
                        return Err(format!("select: {bad} is no PROTOCOL.LAYER"));
                    }
                    args.push("--select".into());
                    args.extend(select.iter().map(py_str));
                }
                if let Some(d) = a.get("depth").s() {
                    args.extend(args_of(["--depth", d]));
                }
                document(&args, a)
            }
            "decode_file" => decode_file(a),
            "read_items" => read_items(a),
            "survey_file" => {
                let n = |k: &str, d: i64| a.get(k).i().unwrap_or(d).to_string();
                let mut args = args_of([
                    "survey",
                    &path_of(a),
                    "--json",
                    "--bins",
                    &n("bins", 20),
                    "--top",
                    &n("top", 5),
                ]);
                args.extend(narrow(a, &["pins"])?);
                args.extend(whole(a, "part"));
                let (doc, _, notes) = run_json(&args, a.f_or("timeout", 600.0))?;
                Ok(noted(doc, notes))
            }
            "measure_file" => measure_file(a),
            "verify_run" => verify_run(a),
            "list_devices" => list_devices(a),
            "capture" => capture(a),
            _ => Err(format!("no tool {name}")),
        };
        doc.map(Answer::Doc)
    }

    /// A request to the app: its answer's JSON.
    pub fn req(
        &self,
        method: &str,
        path: &str,
        query: &[(&str, J)],
        body: Option<J>,
        timeout: Option<f64>,
    ) -> Result<J, String> {
        self.asked(method, path, query, body, timeout).map_err(No::said)
    }

    /// The same, why it has no answer told apart.
    pub fn asked(
        &self,
        method: &str,
        path: &str,
        query: &[(&str, J)],
        body: Option<J>,
        timeout: Option<f64>,
    ) -> Result<J, No> {
        let t = timeout.unwrap_or(self.timeout);
        let (data, _) = app::raw(self.file.as_deref(), method, path, query, body.as_ref(), t)?;
        if data.is_empty() {
            return Ok(J::Null);
        }
        J::parse(&String::from_utf8_lossy(&data)).map_err(|e| No::Gone(format!("its answer is no JSON: {e}")))
    }

    fn get(&self, path: &str, query: &[(&str, J)]) -> Result<J, String> {
        self.req("GET", path, query, None, None)
    }

    fn post(&self, path: &str, query: &[(&str, J)], body: J, timeout: Option<f64>) -> Result<J, String> {
        self.req("POST", path, query, Some(body), timeout)
    }

    /// What the app answers of a tab, with these of the arguments.
    fn of_tab(&self, path: &str, a: &J, keys: &[&str]) -> Result<J, String> {
        let q: Vec<(&str, J)> = (keys.iter().chain(&["tab"])).map(|k| (*k, a.get(k).clone())).collect();
        self.get(path, &q)
    }

    /// Commands applied in turn; `wait`: until the jobs they start are done, for so many seconds.
    fn command(&self, cmds: Vec<J>, tab: &J, wait: Option<f64>, save_to: Option<String>) -> Result<J, String> {
        let mut cmds = cmds;
        let one = if cmds.len() == 1 { cmds.remove(0) } else { J::List(cmds) };
        let mut body = dict([("command", one), ("wait", wait.is_some().into())]);
        if let Some(t) = wait {
            body.set("timeout", t);
        }
        if let Some(to) = save_to {
            body.set("save_to", to);
        }
        self.post("/api/command", &[("tab", tab.clone())], body, wait.map(|t| t + 10.0))
    }

    /// The app and its tabs.
    pub fn tabs(&self) -> Result<J, String> {
        let info = self.get("/api/info", &[])?;
        Ok(dict([("info", info), ("tabs", self.get("/api/tabs", &[])?)]))
    }

    fn tab(&self, a: &J) -> Result<J, String> {
        let act = a.get("action").s().unwrap_or("");
        let index = || need(a, "index").cloned();
        let body = match act {
            "new" => dict([("new", true.into())]),
            "switch" | "close" | "detach" | "attach" => dict([(act, index()?)]),
            "rename" => dict([("rename", index()?), ("name", or(a, "name", ""))]),
            "move" => dict([("move", index()?), ("to", need(a, "to")?.clone())]),
            _ => {
                return Err(format!(
                    "action: new, switch, close, rename, move, detach or attach, not {act}"
                ));
            }
        };
        self.post("/api/tab", &[], body, None)
    }

    fn rows(&self, a: &J) -> Result<J, String> {
        let mut q = vec![
            ("first", or(a, "first", 0)),
            ("count", or(a, "count", 200)),
            ("tab", a.get("tab").clone()),
        ];
        if !a.get("list_id").is_null() {
            q.push(("list", a.get("list_id").clone()));
        } else if a.get("claim").is_null() {
            return Err("claim (an index of gui_claims) or list_id is needed".into());
        } else {
            q.push(("layer", or(a, "layer", 0)));
            q.extend(["claim", "t0", "t1", "from", "to"].map(|k| (k, a.get(k).clone())));
        }
        self.get("/api/rows", &q)
    }

    fn set_limit(&self, a: &J) -> Result<J, String> {
        let bound = |k: &str| match a.get(k) {
            v if v.truthy() => J::from(py_str(v)),
            _ => J::from(""),
        };
        let limit = dict([
            ("line", a.get("line").clone()),
            ("quantity", a.get("quantity").clone()),
            ("min", bound("min")),
            ("max", bound("max")),
        ]);
        let cmd = dict([("Measure", dict([("LimitText", limit)]))]);
        let mut r = self.command(vec![cmd], a.get("tab"), None, None)?;
        if or(a, "measure", true).truthy() {
            let of = dict([
                ("scope", or(a, "scope", "whole")),
                ("lines", J::List(vec![a.get("line").clone()])),
                ("tab", a.get("tab").clone()),
            ]);
            r.set("measure", self.of_tab("/api/measure", &of, &["scope", "lines"])?);
        }
        Ok(r)
    }

    /// A panel's answer, its `setup` commands (and `more`) applied first.
    fn panel(&self, kind: &str, a: &J, more: Vec<J>, name: &str, path: &str, page: &[(&str, J)]) -> Result<J, String> {
        let setup = a.get("setup").list().iter().map(|x| dict([(kind, x.clone())]));
        let cmds: Vec<J> = setup.chain(more).collect();
        let done = match cmds.is_empty() {
            true => None,
            false => Some(self.command(cmds, a.get("tab"), Some(a.f_or("timeout", 600.0)), None)?),
        };
        let mut q = page.to_vec();
        q.push(("tab", a.get("tab").clone()));
        let got = self.get(path, &q)?;
        Ok(match done {
            Some(done) => dict([("setup", done), (name, got)]),
            None => got,
        })
    }

    fn commanded(&self, a: &J) -> Result<J, String> {
        let cmds = match a.get("command") {
            J::List(all) => all.clone(),
            one => vec![one.clone()],
        };
        let wait = a.get("wait").truthy().then(|| a.f_or("timeout", 600.0));
        let mut r = self.command(cmds, a.get("tab"), wait, to_save(a, "save_to")?)?;
        if r.get("outcomes").truthy() || r.get("deliveries").truthy() {
            let most = or(a, "max_chars", MAX_CHARS).i().unwrap_or(MAX_CHARS).max(0);
            let made = texts(&r, most as usize);
            r.remove("outcomes");
            r.remove("deliveries");
            r.set("results", made);
        }
        Ok(r)
    }

    /// A waveform view, or a panel, as PNG.
    pub fn screenshot(&self, a: &J) -> Result<(Vec<u8>, J), String> {
        let to = to_save(a, "save_to")?;
        let q = [
            "view", "t0", "t1", "from", "to", "width", "height", "scale", "tab", "panel",
        ]
        .map(|k| (k, a.get(k).clone()));
        let t = self.timeout.max(60.0);
        let got = app::raw(self.file.as_deref(), "GET", "/api/screenshot", &q, None, t);
        let (png, kind) = got.map_err(No::said)?;
        if !kind.starts_with("image/png") {
            return Err(format!("the app gave {kind}, not a PNG"));
        }
        let size = |at: usize| match png.get(at..at + 4) {
            Some(b) if png.len() > 24 => J::from(b.iter().fold(0i64, |n, x| n << 8 | i64::from(*x))),
            _ => J::Null,
        };
        let mut meta = dict([("width", size(16)), ("height", size(20)), ("bytes", png.len().into())]);
        if let Some(to) = to {
            write(&to, &png)?;
            meta.set("saved", to);
        }
        Ok((png, meta))
    }

    fn analyze(&self, a: &J) -> Result<J, String> {
        let h = a.get("hints");
        let text = match h {
            J::Str(t) => t.clone(),
            h if h.truthy() => h.dumps_py(),
            _ => "{}".into(),
        };
        // (a protocol there is not: no bus found would be said of it)
        let read = crate::hint(Some(&text)).map_err(|e| e.trim_start_matches("--hint: ").to_string())?;
        let hints = dict([("hints", crate::hint_j(Some(&text), &read))]);
        let t = a.f_or("timeout", 600.0);
        let r = self.command(vec![dict([("Analyze", hints)])], a.get("tab"), Some(t), None)?;
        let mut out = of_keys(&r, &["ok", "busy", "error", "jobs_failed"]);
        out.set("claims", self.of_tab("/api/claims", a, &[])?);
        Ok(out)
    }

    /// A place in ticks: given so (`tick`), or a time from the part's start (`at`).
    fn ticks(&self, a: &J, tick: &str, at: &str) -> Result<Option<i64>, String> {
        if let Some(t) = a.get(tick).i() {
            return Ok(Some(t));
        }
        if a.get(at).is_null() {
            return Ok(None);
        }
        let st = self.of_tab("/api/state", a, &[])?;
        let hz = st.get("recording").get("tick_hz").f().filter(|x| *x > 0.0);
        let hz = hz.ok_or("no recording open")?;
        Ok(Some((seconds(a.get(at))? * hz).round_ties_even() as i64))
    }

    fn marker(&self, a: &J) -> Result<J, String> {
        let tab = a.get("tab");
        let (t, t1) = (self.ticks(a, "t", "at")?, self.ticks(a, "t1", "end")?);
        let markers = || Ok::<_, String>(self.of_tab("/api/state", a, &[])?.get("markers").list().to_vec());
        let before = markers()?;
        let name = ("name", a.get("name").clone());
        let cmd = match (t, t1) {
            (Some(t), Some(t1)) => {
                let span = [("t0", t.min(t1).into()), ("t1", t.max(t1).into()), name];
                dict([("AddSpanMarker", dict(span))])
            }
            (None, Some(_)) => return Err("a span needs its start: t or at".into()),
            (t, None) => dict([("AddMarker", dict([("t", t.into()), name]))]),
        };
        let r = self.command(vec![cmd], tab, None, None)?;
        let mut marker = markers()?
            .into_iter()
            .rfind(|m| !before.iter().any(|b| b.get("id") == m.get("id")))
            .unwrap_or_default();
        for (key, cmd) in [("note", "SetMarkerNote"), ("line", "SetMarkerLine")] {
            if a.get(key).truthy() && !marker.is_null() {
                let of = dict([("id", marker.get("id").clone()), (key, a.get(key).clone())]);
                self.command(vec![dict([(cmd, of)])], tab, None, None)?;
                marker.set(key, a.get(key));
            }
        }
        let save = a.get("save").truthy();
        if save {
            self.command(vec!["SaveMarkers".into()], tab, None, None)?;
        }
        Ok(dict([
            ("ok", or(&r, "ok", true)),
            ("marker", marker),
            ("saved", save.into()),
        ]))
    }

    fn export(&self, a: &J) -> Result<J, String> {
        let what = a.get("what").s().unwrap_or("");
        let json = a.get("format").s().is_some_and(|f| f.eq_ignore_ascii_case("json"));
        let format = ("format", J::from(if json { "Json" } else { "Csv" }));
        let tool = |table: J| dict([("ExportTool", dict([("table", table), format.clone()]))]);
        let cmd = match what {
            "analysis" => "ExportAnalysis".into(),
            "list" => dict([("ExportTable", dict([("list", need(a, "list_id")?.clone()), format]))]),
            "measures" => tool("Measures".into()),
            "limit_fails" => tool("LimitFails".into()),
            "periods" => tool("Periods".into()),
            "delays" => tool("Delays".into()),
            "pattern" => tool("PatternHits".into()),
            "terminal" => tool(dict([("Terminal", need(a, "term")?.clone())])),
            "png" => return Err("a picture of the view: gui_screenshot".into()),
            _ => {
                return Err(format!(
                    "what: analysis, list, measures, limit_fails, periods, delays, pattern or terminal, not {what}"
                ));
            }
        };
        let wait = (what == "analysis").then(|| a.f_or("timeout", 600.0));
        let r = self.command(vec![cmd], a.get("tab"), wait, to_save(a, "save_to")?)?;
        let most = or(a, "max_chars", MAX_CHARS).i().unwrap_or(MAX_CHARS).max(0);
        let out = texts(&r, most as usize);
        let made = out.iter().any(|o| o.has("chars") || o.has("size"));
        if let (Some(bad), false) = (out.iter().find(|o| o.get("kind").s() == Some("failed")), made) {
            return Err(format!("the export failed: {}", py_str(bad.get("error"))));
        }
        Ok(dict([("ok", true.into()), ("exports", out.into())]))
    }
}

/// `summary --json`: the recording's (or a run's) wireskein-summary/1.
fn summarize_file(a: &J) -> Result<J, String> {
    let mut args = args_of(["summary", &path_of(a), "--json"]);
    if a.get("allow_unchecked").truthy() {
        args.push("--allow-unchecked".into());
    }
    args.extend(narrow(a, &["hints", "part", "window", "pins", "threshold"])?);
    let (doc, _, mut notes) = run_json(&args, a.f_or("timeout", 600.0))?;
    notes.retain(|n| {
        let n = n.s().unwrap_or("");
        !["INCOMPLETE", "  after part", "  ..."].iter().any(|x| n.starts_with(x))
    });
    Ok(noted(doc, notes))
}

/// A file of this process's own, removed when let go.
struct Temp(PathBuf);

impl Temp {
    fn new(what: &str) -> Temp {
        use std::sync::atomic::{AtomicU32, Ordering};
        static N: AtomicU32 = AtomicU32::new(0);
        let (id, n) = (std::process::id(), N.fetch_add(1, Ordering::Relaxed));
        Temp(std::env::temp_dir().join(format!("wireskein-mcp-{id}-{n}-{what}.json")))
    }
    fn path(&self) -> String {
        self.0.to_string_lossy().into_owned()
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        std::fs::remove_file(&self.0).ok();
    }
}

fn decode_file(a: &J) -> Result<J, String> {
    if let Some(short) = a.get("spec").s() {
        // (as --spec takes it: `i2c(SCL,SDA)`)
        return document(&args_of(["decode", &path_of(a), &format!("--spec={short}")]), a);
    }
    let spec = Temp::new("spec");
    write(&spec.path(), a.get("spec").dumps().as_bytes())?;
    document(
        &args_of(["decode", &path_of(a), "--spec", &format!("@{}", spec.path())]),
        a,
    )
}

/// A claim's layer's items, a page at a time: {"total", "first", "items"}.
fn read_items(a: &J) -> Result<J, String> {
    // (no layer named: the claim's final one, what the summary counts)
    let named = a.get("layer").s();
    let mode = if named.is_none() { "final" } else { "all" };
    let mut args = args_of(["analyze", &path_of(a), "--mode", mode]);
    args.extend(narrow(a, &["hints", "part", "pins", "threshold"])?);
    let (lo, hi) = (a.get("from"), a.get("to"));
    if !lo.is_null() || !hi.is_null() {
        let lo = if lo.is_null() { 0.0 } else { seconds(lo)? };
        let hi = if hi.is_null() { 1e9 } else { seconds(hi)? };
        args.extend(["--window".into(), py_float(lo), py_float(hi)]);
    }
    let (doc, _, _) = run_json(&args, a.f_or("timeout", 600.0))?;
    let want = a.get("part");
    let mut parts = doc.get("parts").list().iter();
    let part = parts.find(|p| want.is_null() || p.get("part") == want);
    let claims = part.map_or(&[][..], |p| p.get("claims").list());
    let k = a.get("claim").i().unwrap_or(0);
    let Some(c) = usize::try_from(k).ok().and_then(|k| claims.get(k)) else {
        let there = claims.iter().enumerate().map(|(i, c)| {
            let of: Vec<String> = c.get("roles").items().iter().map(|(_, v)| py_str(v)).collect();
            format!("{i} {}({})", py_str(c.get("protocol")), of.join(", "))
        });
        let there = there.collect::<Vec<_>>().join(", ");
        return Err(match there.is_empty() {
            true => format!("claim {k}: no bus was found in the part"),
            false => format!("claim {k}: the part's are {there}"),
        });
    };
    let mut layers = c.get("layers").clone();
    if !matches!(layers, J::Dict(_)) {
        layers = J::dict();
    }
    for (name, v) in c.get("result").items() {
        layers.set(name, v);
    }
    let names: Vec<&str> = (layers.items().iter())
        .filter(|(_, v)| matches!(v, J::List(_) | J::Dict(_)))
        .map(|(n, _)| n.as_str())
        .collect();
    let name = match named {
        Some(n) if layers.has(n) => n,
        Some(n) => {
            return Err(format!(
                "layer {}{}: the claim's layers are {}",
                wireskein_io::j::py_str_repr(n),
                wireskein_io::meant(n, &names),
                names.join(", ")
            ));
        }
        None => match names.iter().find(|n| **n != "errors").or(names.first()) {
            Some(n) => n,
            None => {
                return Err(format!(
                    "claim {k}: nothing was read of it at its last layer: name a layer, bits or frames"
                ));
            }
        },
    };
    let items = rows(layers.get(name));
    let first = a.get("first").i().unwrap_or(0).max(0) as usize;
    let count = a.get("count").i().unwrap_or(50).max(0) as usize;
    let page: Vec<J> = items.iter().skip(first).take(count).cloned().collect();
    Ok(dict([
        ("claim", k.into()),
        ("protocol", c.get("protocol").clone()),
        ("layer", name.into()),
        ("total", items.len().into()),
        ("first", first.into()),
        ("items", with_fields(a.get("fields"), &page)?.into()),
    ]))
}

/// `measure --json`: the measurements a recording keeps, worked out, with their limits.
fn measure_file(a: &J) -> Result<J, String> {
    let mut args = args_of(["measure", &path_of(a), "--json"]);
    args.extend(whole(a, "part"));
    for k in ["from", "to"] {
        if !a.get(k).is_null() {
            args.extend([format!("--{k}"), py_float(seconds(a.get(k))?)]);
        }
    }
    if a.get("sections").truthy() {
        args.push("--sections".into());
    }
    if let Some(s) = a.get("section").s().filter(|s| !s.is_empty()) {
        args.extend(args_of(["--section", s]));
    }
    let setup = a.get("setup").s().filter(|s| !s.is_empty()).map(absolute);
    if let Some(s) = &setup {
        if !Path::new(s).is_file() {
            return Err(format!("setup: {s}: no such file"));
        }
        args.extend(args_of(["--setup", s]));
    }
    let (doc, _, mut notes) = run_json(&args, a.f_or("timeout", 600.0))?;
    if !doc.get("items").truthy() && !doc.get("sections").truthy() && setup.is_none() {
        notes.push(
            "the recording keeps no measurements: setup names a file of them (wireskein-view-measures/1), or the \
             desktop app sets them up"
                .into(),
        );
    }
    Ok(noted(doc, notes))
}

/// `verify --json`: the report, only what is not OK by default.
fn verify_run(a: &J) -> Result<J, String> {
    let out = Temp::new("report");
    let mut args = args_of(["verify", &path_of(a), "--json", &out.path()]);
    if !a.get("checks").is_null() {
        // one capture against a list of checks
        args.push(format!("--checks={}", a.get("checks").dumps_py()));
    }
    let p = run(&args, a.f_or("timeout", 600.0))?;
    let Ok(text) = std::fs::read_to_string(&out.0) else {
        return Err(p.why());
    };
    let rep = J::parse(&text)?;
    let s = rep.get("summary");
    let full = a.get("detail").s() == Some("full");
    let all = rep.get("results").list().iter();
    let results: Vec<J> = all
        .filter(|r| full || r.get("status").s() != Some("ok"))
        .cloned()
        .collect();
    let allow = a.get("allow_unchecked").truthy();
    let passed = !(s.get("ng").truthy() || (s.get("unchecked").truthy() && !allow));
    let mut notes = p.notes();
    notes.retain(|n| n.s().is_some_and(|n| n.starts_with("note:")));
    let doc = dict([
        ("run", rep.get("run").clone()),
        ("summary", s.clone()),
        ("passed", passed.into()),
        ("results", with_fields(a.get("fields"), &results)?.into()),
    ]);
    Ok(noted(doc, notes))
}

/// `capture --list`: the devices seen now.
fn list_devices(a: &J) -> Result<J, String> {
    let mut args = args_of(["capture", "--list"]);
    if let Some(s) = a.get("source").s().filter(|s| !s.is_empty()) {
        args.push(format!("--source={s}"));
    }
    let p = run(&args, a.f_or("timeout", 60.0))?;
    if p.code != 0 {
        return Err(p.why());
    }
    let seen = p.out.lines().filter(|l| !l.trim().is_empty()).map(|l| {
        let (source, label) = l.split_once('\t').unwrap_or((l, ""));
        dict([("source", source.into()), ("label", label.into())])
    });
    let doc = dict([("devices", J::List(seen.collect()))]);
    Ok(noted(doc, p.notes()))
}

/// `capture`: a recording taken into a new file, then its summary.
fn capture(a: &J) -> Result<J, String> {
    let out = path_of(a);
    let at = Path::new(&out);
    if at.exists() && !a.get("overwrite").truthy() {
        return Err(format!("{out} is there already: another path, or overwrite true"));
    }
    if let Some(dir) = at.parent().filter(|d| !d.is_dir()) {
        return Err(format!("no directory {}", dir.display()));
    }
    let mut args = args_of(["capture"]);
    args.extend(capture_args(a, &out)?);
    // the devices taken at the same time
    let mut beside: Vec<String> = vec![];
    let mut taken = 0.0f64;
    let together = a.get("together").list();
    for d in together {
        if !(d.get("source").truthy() && d.get("path").truthy()) {
            return Err("together: each device's source and path, with its own channels, rate and so on".into());
        }
        let options = super::server::DATA.get("capture_options").list();
        let known: Vec<&str> = (["source", "path"].into_iter())
            .chain(options.iter().filter_map(J::s))
            .collect();
        if let Some((k, _)) = d.items().iter().find(|(k, _)| !known.contains(&k.as_str())) {
            let near = wireskein_io::meant(k, &known);
            return Err(format!(
                "together: no {k}{near} (those there are: {})",
                known.join(", ")
            ));
        }
        let to = path_of(d);
        if Path::new(&to).exists() && !a.get("overwrite").truthy() {
            return Err(format!("{to} is there already: another path, or overwrite true"));
        }
        args.push("--and".into());
        args.extend(capture_args(d, &to)?);
        beside.push(to);
    }
    for d in std::iter::once(a).chain(together) {
        if let d @ (J::Str(_) | J::Int(_) | J::Float(_)) = d.get("duration") {
            taken = taken.max(crate::capture::length(&py_str(d)).or_else(|_| seconds(d))?);
        }
    }
    // (the command line ends by itself, at its own timeout: this one is for a command that hangs)
    let p = run(&args, a.f_truthy_or("timeout", 10.0) + taken + 120.0)?;
    let said: Vec<&str> = (p.out.lines().chain(p.err.lines()))
        .filter(|l| !l.trim().is_empty())
        .collect();
    let lost = said.iter().any(|l| l.starts_with("INCOMPLETE"));
    if p.code != 0 && !(lost && at.exists()) {
        return Err(p.why());
    }
    let mut r = dict([
        ("path", out.as_str().into()),
        ("complete", (!lost).into()),
        ("said", said.into()),
    ]);
    if or(a, "summary", true).truthy() {
        // (the recording is there all the same)
        match summarize_file(&dict([("path", out.into())])) {
            Ok(s) => r.set("summary", s),
            Err(e) => r.set("summary_error", e),
        }
    }
    if !beside.is_empty() {
        r.set("together", J::List(beside.into_iter().map(J::from).collect()));
    }
    Ok(r)
}

/// One device's options of `wireskein-rs capture`.
fn capture_args(a: &J, out: &str) -> Result<Vec<String>, String> {
    let source = a.get("source").s().unwrap_or("");
    // (those that say themselves what they take when not told)
    let own = ["demo", "scope", "meter", "readings"].contains(&source.split(':').next().unwrap_or(""));
    if !(a.get("channels").truthy() || a.get("analog").truthy() || own) {
        return Err("channels (or analog): which of the device's lines to take, e.g. {\"SCL\": \"D0\"}".into());
    }
    let (kind, query) = source.split_once('?').unwrap_or((source, ""));
    let mut tools = query.split('&').filter_map(|x| x.strip_prefix("cli="));
    if kind.starts_with("sigrok:") && tools.any(|p| p.contains(['/', '\\'])) {
        return Err(format!(
            "{source}: a program is not run by its path from here; cli= the name of one the user has set up (the app's \
             settings, or the tools file)"
        ));
    }
    let mut args = args_of([&format!("--source={source}"), &format!("--output={out}")]);
    for k in super::server::DATA
        .get("capture_options")
        .list()
        .iter()
        .filter_map(J::s)
    {
        let v = match a.get(k) {
            J::Null => continue,
            J::Str(t) if t.is_empty() => continue,
            J::List(all) if all.is_empty() => continue,
            J::Dict(all) if all.is_empty() => continue,
            // {name: line}
            J::Dict(all) => (all.iter().map(|(n, i)| format!("{n}={}", py_str(i))))
                .collect::<Vec<_>>()
                .join(","),
            v @ J::List(_) => joined(v),
            v => py_str(v),
        };
        args.push(format!("--{}={v}", k.replace('_', "-")));
    }
    Ok(args)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_line_in_words() {
        assert_eq!(
            words(r#"python3 "/a b/c.py"  -m 'x y'"#),
            ["python3", "/a b/c.py", "-m", "x y"]
        );
        assert_eq!(words(r#" a"b c"d "" "#), ["ab cd", ""]);
        assert!(words("  ").is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_path_from_anywhere() {
        assert_eq!(absolute("/a/b/../c/./d"), "/a/c/d");
        assert!(absolute("x").starts_with('/') && absolute("x").ends_with("/x"));
        assert!(!absolute("~/x").contains('~') || std::env::var("HOME").is_err());
    }
}
