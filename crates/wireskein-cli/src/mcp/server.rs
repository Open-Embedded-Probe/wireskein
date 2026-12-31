//! The MCP server's messages: JSON-RPC on stdin / stdout, the resources and prompts, and what is told of itself: the
//! app's events and the files subscribed to (Python's `wireskein.mcp.Server`).

use super::app::No;
use super::shape::{arguments, base64, dict, shorten, summarize};
use super::tools::{GONE, absolute, failed, run_json};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};
use wireskein_io::j::{J, py_str};
use wireskein_io::meant;

/// What is served, written from Python's by tools/mcp_data.py.
pub static DATA: LazyLock<J> = LazyLock::new(|| J::parse(include_str!("data.json")).unwrap_or_default());

/// Seconds between looks at the files subscribed to.
const FILE_POLL: f64 = 2.0;

/// A file as last seen: when it was written, how large.
type Stamp = Option<(SystemTime, u64)>;

/// A file's document asked for: what (survey, analysis), the path, the mode.
type Asked = (String, String, String);

/// Why a resource (or a prompt) is not given.
enum Not {
    /// none of that name
    There,
    /// it could not be read
    Read(String),
}

impl From<String> for Not {
    fn from(e: String) -> Not {
        Not::Read(e)
    }
}

#[derive(Default)]
struct State {
    /// the app's events sent as notifications/message (the client's log level lets "info" through)
    log_events: bool,
    /// the client is initialized: the lists' changes are told
    initialized: bool,
    subscribed: BTreeSet<String>,
    stamps: BTreeMap<String, Stamp>,
    /// whether the app answers (None: not asked yet)
    app_up: Option<bool>,
    /// the threads that follow the app's events and the files, by what lets them go
    events: Option<Arc<AtomicBool>>,
    files: Option<Arc<AtomicBool>>,
}

pub struct Server {
    /// the app's token file (none: where the app keeps it)
    pub file: Option<PathBuf>,
    /// seconds a request to the app may take
    pub timeout: f64,
    state: Mutex<State>,
    /// the files' overviews and analyses read as resources, while the file stays as it was
    docs: Mutex<BTreeMap<Asked, (Stamp, J)>>,
    /// what is written on stdout, a message at a time: the answers and the threads' notifications
    out: Mutex<()>,
}

fn held<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

fn answer(id: &J, result: J) -> J {
    dict([("jsonrpc", "2.0".into()), ("id", id.clone()), ("result", result)])
}

fn error(id: &J, code: i64, message: &str) -> J {
    let e = dict([("code", code.into()), ("message", message.into())]);
    dict([("jsonrpc", "2.0".into()), ("id", id.clone()), ("error", e)])
}

fn no_resource(id: &J, uri: &str) -> J {
    let e = dict([
        ("code", J::Int(-32002)),
        ("message", "Resource not found".into()),
        ("data", dict([("uri", uri.into())])),
    ]);
    dict([("jsonrpc", "2.0".into()), ("id", id.clone()), ("error", e)])
}

fn stamp(path: &str) -> Stamp {
    let m = std::fs::metadata(path).ok()?;
    Some((m.modified().ok()?, m.len()))
}

/// The entry of a list of DATA with that name.
fn named(list: &str, name: &str) -> Option<&'static J> {
    (DATA.get(list).list().iter()).find(|x| x.get("name").s() == Some(name))
}

/// A `wireskein://` URI: where (app, file), the path's parts, the query's values.
struct Uri {
    at: String,
    parts: Vec<String>,
    query: Vec<(String, String)>,
}

impl Uri {
    fn of(uri: &str) -> Option<Uri> {
        let rest = uri.strip_prefix("wireskein://")?;
        let rest = rest.split('#').next().unwrap_or("");
        let (path, query) = rest.split_once('?').unwrap_or((rest, ""));
        let mut parts = path.split('/').map(String::from);
        let at = parts.next()?;
        let query = query.split('&').filter_map(|x| x.split_once('='));
        Some(Uri {
            at,
            parts: parts.filter(|p| !p.is_empty()).collect(),
            query: query.map(|(k, v)| (unquoted(k), unquoted(v))).collect(),
        })
    }

    fn query(&self, k: &str) -> Option<&str> {
        (self.query.iter())
            .find(|(a, v)| a == k && !v.is_empty())
            .map(|(_, v)| v.as_str())
    }

    /// The tab and what of it, of `app/tab/N/WHAT`.
    fn tab(&self) -> Option<(i64, &str)> {
        match self.parts.as_slice() {
            [tab, n, what] if self.at == "app" && tab == "tab" && n.bytes().all(|b| b.is_ascii_digit()) => {
                Some((n.parse().ok()?, what))
            }
            _ => None,
        }
    }

    /// The file's resource (survey, analysis), of `file/WHAT`.
    fn file(&self) -> Option<&str> {
        match self.parts.as_slice() {
            [what] if self.at == "file" && DATA.get("file_resources").has(what) => Some(what),
            _ => None,
        }
    }

    fn tabs(&self) -> bool {
        self.at == "app" && self.parts == ["tabs"]
    }

    /// One of the resources (listed or by a template).
    fn known(&self) -> bool {
        self.tabs()
            || self
                .tab()
                .is_some_and(|(_, w)| ["state", "claims", "screenshot"].contains(&w))
            || (self.file().is_some() && self.query("path").is_some())
    }
}

/// A query's text read: `+` a space, `%XX` a byte.
fn unquoted(t: &str) -> String {
    let b = t.as_bytes();
    let (mut out, mut i) = (vec![], 0);
    while i < b.len() {
        let hex = |k: usize| b.get(k).and_then(|c| (*c as char).to_digit(16));
        match (b[i], hex(i + 1), hex(i + 2)) {
            (b'%', Some(h), Some(l)) => {
                out.push((h * 16 + l) as u8);
                i += 2;
            }
            (b'+', ..) => out.push(b' '),
            (c, ..) => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn file_uri(what: &str, path: &str) -> String {
    format!("wireskein://file/{what}?path={}", super::app::quoted(path))
}

/// The paths a path typed so far may go on to: the directories (with their separator) and recordings in its directory
/// whose names start as its last part does (hidden ones only when that starts with a dot).
fn complete_path(value: &str) -> Vec<String> {
    let cut = value.rfind(std::path::is_separator).map_or(0, |k| k + 1);
    let (dir, base) = value.split_at(cut);
    let here = if dir.is_empty() { ".".to_string() } else { absolute(dir) };
    let Ok(all) = std::fs::read_dir(here) else {
        return vec![];
    };
    let mut names: Vec<(String, bool)> = (all.flatten())
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path().is_dir()))
        .filter(|(n, _)| n.starts_with(base) && (!n.starts_with('.') || base.starts_with('.')))
        .filter(|(n, folder)| {
            *folder || (DATA.get("recordings").list().iter().filter_map(J::s)).any(|x| n.ends_with(x))
        })
        .collect();
    names.sort();
    names.truncate(200);
    let sep = std::path::MAIN_SEPARATOR;
    names
        .into_iter()
        .map(|(n, folder)| match folder {
            true => format!("{dir}{n}{sep}"),
            false => format!("{dir}{n}"),
        })
        .collect()
}

/// A prompt's text for its arguments: each `{slot}` filled once (Python's `prompt_text`).
fn prompt_text(text: &str, a: &J) -> String {
    let given = |k: &str| Some(a.get(k)).filter(|v| v.truthy()).map(py_str);
    let place = match (given("path"), a.get("tab")) {
        (Some(p), _) => format!(
            "the recording {p} (with the desktop app: gui_open it; without: analyze_file, or read the resource {})",
            file_uri("analysis", &p)
        ),
        (None, tab) if !tab.is_null() && tab.s() != Some("") => {
            let tab = py_str(tab);
            format!("tab {tab} of the desktop app (pass tab={tab} to the gui_ tools)")
        }
        _ => "the recording in the desktop app's front tab (gui_tabs shows what is open)".into(),
    };
    let (line, quantity) = (py_str(a.get("line")), given("quantity").unwrap_or("period".into()));
    let bounds: Vec<(&str, &str, String)> = [("min", "at least"), ("max", "at most")]
        .into_iter()
        .filter_map(|(k, words)| Some((k, words, given(k)?)))
        .collect();
    let (bound, limit) = if bounds.is_empty() {
        let look = "Say what range the values keep to and what falls outside it (gui_periods for each period).";
        (String::new(), look.to_string())
    } else {
        let said: Vec<String> = bounds.iter().map(|(_, words, v)| format!("{words} {v}")).collect();
        let set: String = bounds.iter().map(|(k, _, v)| format!(", {k}={v}")).collect();
        (
            format!(" should be {}", said.join(" and ")),
            format!(
                "Set the limit (gui_set_limit line={line}, quantity={quantity}{set}) and read the fails with their \
                 times (gui_measure)."
            ),
        )
    };
    let slots = [
        ("where", place),
        ("description", py_str(a.get("description"))),
        ("line", line),
        ("quantity", quantity),
        (
            "focus",
            given("focus").map_or(String::new(), |f| format!("\nWhat matters most here: {f}.")),
        ),
        (
            "lines",
            given("lines").map_or(String::new(), |l| format!(" Lines to look at: {l}.")),
        ),
        ("bound", bound),
        ("limit", limit),
    ];
    let (mut out, mut rest) = (String::new(), text);
    while let Some(k) = rest.find('{') {
        out.push_str(&rest[..k]);
        rest = &rest[k..];
        let slot = slots
            .iter()
            .find(|(n, _)| rest[1..].strip_prefix(n).is_some_and(|x| x.starts_with('}')));
        match slot {
            Some((n, v)) => {
                out.push_str(v);
                rest = &rest[n.len() + 2..];
            }
            None => {
                out.push('{');
                rest = &rest[1..];
            }
        }
    }
    out + rest
}

/// Waits so long, or until let go; whether it was let go.
fn waited(stop: &AtomicBool, seconds: f64) -> bool {
    let end = Instant::now() + Duration::from_secs_f64(seconds);
    while !stop.load(Ordering::Relaxed) {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return false;
        }
        std::thread::sleep(left.min(Duration::from_millis(50)));
    }
    true
}

impl Server {
    fn send(&self, msg: &J) {
        let _one = held(&self.out);
        let mut out = std::io::stdout().lock();
        // (the client gone: stdin ends too)
        let _ = writeln!(out, "{}", msg.dumps_py()).and_then(|()| out.flush());
    }

    fn tell(&self, method: &str, params: Option<J>) {
        let mut m = dict([("jsonrpc", "2.0".into()), ("method", method.into())]);
        if let Some(p) = params {
            m.set("params", p);
        }
        self.send(&m);
    }

    fn updated(&self, uri: &str) {
        self.tell("notifications/resources/updated", Some(dict([("uri", uri.into())])));
    }

    /// The app's events followed while the log, a subscription to the app's resources or the lists' changes need them,
    /// and the files subscribed to looked at while there are any; no more once nothing does.
    fn follow(self: &Arc<Server>) {
        let mut st = held(&self.state);
        let any = |st: &State, of: &str| st.subscribed.iter().any(|u| u.starts_with(of));
        let events = st.log_events || st.initialized || any(&st, "wireskein://app/");
        let files = any(&st, "wireskein://file/");
        let switch = |on: bool, held: &mut Option<Arc<AtomicBool>>, run: fn(&Server, &AtomicBool)| {
            if on == held.is_some() {
                return;
            }
            match held.take() {
                Some(stop) => stop.store(true, Ordering::Relaxed),
                None => {
                    let stop = Arc::new(AtomicBool::new(false));
                    *held = Some(stop.clone());
                    let me = self.clone();
                    std::thread::spawn(move || run(&me, &stop));
                }
            }
        };
        switch(events, &mut st.events, Server::follow_events);
        switch(files, &mut st.files, Server::follow_files);
    }

    fn follow_events(&self, stop: &AtomicBool) {
        let retry = std::env::var("WIRESKEIN_MCP_APP_RETRY").ok();
        let retry = retry.and_then(|x| x.parse().ok()).unwrap_or(5.0f64).max(0.05);
        let mut since = J::Null;
        while !stop.load(Ordering::Relaxed) {
            let q = [("since", since.clone()), ("timeout", J::Int(20))];
            let Ok(r) = self.asked("GET", "/api/events", &q, None, Some(35.0)) else {
                // the app not serving (yet): asked again in a while
                self.app_seen(false);
                if waited(stop, retry) {
                    return;
                }
                continue;
            };
            self.app_seen(true);
            if r.has("next") {
                since = r.get("next").clone();
            }
            for e in r.get("events").list() {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                self.on_event(e);
            }
        }
    }

    /// Whether the app answers, as last seen: the client told that the tools and prompts listed changed when it starts
    /// or stops answering (once initialized).
    fn app_seen(&self, up: bool) {
        let mut st = held(&self.state);
        let was = st.app_up.replace(up);
        let tell = was.is_some_and(|was| was != up) && st.initialized;
        drop(st);
        if tell {
            self.tell("notifications/tools/list_changed", None);
            self.tell("notifications/prompts/list_changed", None);
        }
    }

    /// Whether the app answers: as last seen, else asked now (its `/api/info`, briefly).
    fn app_up(&self) -> bool {
        let seen = held(&self.state).app_up;
        seen.unwrap_or_else(|| {
            let up = self.asked("GET", "/api/info", &[], None, Some(2.0)).is_ok();
            self.app_seen(up);
            up
        })
    }

    /// An event of the app told the client: as a log message, the resources it changed that were subscribed to, the
    /// resources' list when it changed what is listed.
    fn on_event(&self, e: &J) {
        let kind = e.get("kind").s().unwrap_or("");
        let st = held(&self.state);
        let (log, initialized) = (st.log_events, st.initialized);
        let subscribed: Vec<String> = st.subscribed.iter().cloned().collect();
        drop(st);
        if log {
            let p = dict([
                ("level", "info".into()),
                ("logger", "wireskein.events".into()),
                ("data", e.clone()),
            ]);
            self.tell("notifications/message", Some(p));
        }
        let listed = DATA.get("list_events").list().iter().any(|k| k.s() == Some(kind));
        let whats: Vec<&str> = DATA
            .get("event_resources")
            .get(kind)
            .list()
            .iter()
            .filter_map(J::s)
            .collect();
        let of_tab = |n: i64| !matches!(e.get("tab"), J::Int(t) if *t != n);
        for uri in &subscribed {
            let hit = Uri::of(uri).is_some_and(|u| match u.tab() {
                Some((n, what)) => whats.contains(&what) && of_tab(n),
                None => u.tabs() && (listed || kind == "capture_end"),
            });
            if hit {
                self.updated(uri);
            }
        }
        if initialized && listed {
            self.tell("notifications/resources/list_changed", None);
        }
    }

    /// The files subscribed to that changed since last looked at, told the client.
    fn follow_files(&self, stop: &AtomicBool) {
        while !waited(stop, FILE_POLL) {
            let mut st = held(&self.state);
            let changed: Vec<String> = (st.subscribed.iter())
                .filter(|u| u.starts_with("wireskein://file/"))
                .filter(|u| st.stamps.get(*u) != Some(&stamp_of(u)))
                .cloned()
                .collect();
            for u in &changed {
                st.stamps.insert(u.clone(), stamp_of(u));
            }
            drop(st);
            changed.iter().for_each(|u| self.updated(u));
        }
    }

    /// A resource subscribed to (or no more): the app's told by its events, a file's by its stamp on the disk.
    fn subscribe(self: &Arc<Server>, uri: &str, on: bool) -> bool {
        if !Uri::of(uri).is_some_and(|u| u.known()) {
            return false;
        }
        let mut st = held(&self.state);
        if on {
            st.subscribed.insert(uri.into());
            if uri.starts_with("wireskein://file/") {
                st.stamps.insert(uri.into(), stamp_of(uri));
            }
        } else {
            st.subscribed.remove(uri);
            st.stamps.remove(uri);
        }
        drop(st);
        self.follow();
        true
    }

    /// The app's tabs, or none when it does not answer.
    fn some_tabs(&self) -> Vec<J> {
        let got = self.asked("GET", "/api/tabs", &[], None, Some(self.timeout.min(3.0)));
        match got {
            Ok(J::List(all)) => all.into_iter().filter(|t| matches!(t, J::Dict(_))).collect(),
            _ => vec![],
        }
    }

    /// The values an argument of a resource template or a prompt may take that start as typed; Err: no such argument.
    fn complete(&self, of: &J, name: &str, value: &str) -> Result<Vec<String>, String> {
        let known =
            |list: &str, key: &str, v: &J| (DATA.get(list).list().iter()).find(|x| !v.is_null() && x.get(key) == v);
        match of.get("type").s() {
            Some("ref/resource") => {
                known("templates", "uriTemplate", of.get("uri")).ok_or_else(|| py_str(of.get("uri")))?;
            }
            Some("ref/prompt") => {
                (known("prompts", "name", of.get("name")))
                    .filter(|p| {
                        p.get("arguments")
                            .list()
                            .iter()
                            .any(|x| x.get("name").s() == Some(name))
                    })
                    .ok_or_else(|| py_str(of.get("name")))?;
            }
            _ => return Err("ref: ref/resource or ref/prompt".into()),
        }
        let texts = |all: &[&str]| all.iter().map(|x| x.to_string()).collect();
        let mut out: Vec<String> = match name {
            "tab" => (self.some_tabs().iter())
                .filter_map(|t| t.get("index").i())
                .map(|i| i.to_string())
                .collect(),
            "path" => {
                let tabs = self.some_tabs();
                let files = tabs.iter().filter_map(|t| t.get("file").s());
                let mut all: Vec<String> = files.filter(|f| !f.is_empty()).map(String::from).collect();
                for p in complete_path(value) {
                    if !all.contains(&p) {
                        all.push(p);
                    }
                }
                all
            }
            "mode" => texts(&["final", "all"]),
            "quantity" => texts(&["period", "high", "low", "duty", "frequency"]),
            "lines" => (self.some_tabs().iter())
                .filter(|t| t.get("front").truthy())
                .filter_map(|t| {
                    let q = [("tab", t.get("index").clone())];
                    let t = Some(self.timeout.min(3.0));
                    self.asked("GET", "/api/state", &q, None, t).ok()
                })
                .flat_map(|st| st.get("recording").get("lines").list().to_vec())
                .map(|l| py_str(&l))
                .collect(),
            _ => vec![],
        };
        out.retain(|v| v.starts_with(value));
        Ok(out)
    }

    /// The resources there are now: the app's tabs and, while the app answers, each tab's state, claims and picture and
    /// its file's overview and analysis.
    fn resources(&self) -> J {
        let one = |uri: String, name: String, title: String, description: String, mime: &str| {
            dict([
                ("uri", uri.into()),
                ("name", name.into()),
                ("title", title.into()),
                ("description", description.into()),
                ("mimeType", mime.into()),
            ])
        };
        let mut out = vec![one(
            "wireskein://app/tabs".into(),
            "tabs".into(),
            "The app's tabs".into(),
            "The desktop app's tabs and the app (gui_tabs as a resource).".into(),
            "application/json",
        )];
        let mut files: Vec<String> = vec![];
        for t in self.some_tabs() {
            let J::Int(i) = *t.get("index") else { continue };
            let title = ["title", "name"]
                .into_iter()
                .find_map(|k| t.get(k).s().filter(|x| !x.is_empty()));
            let title = title.map_or_else(|| format!("tab {i}"), String::from);
            for (what, mime, desc) in [
                (
                    "state",
                    "application/json",
                    "what the tab shows: view, cursors, selection, markers, the recording",
                ),
                ("claims", "application/json", "the analysis's claims (the buses found)"),
                ("screenshot", "image/png", "a picture of the waveform as shown"),
            ] {
                out.push(one(
                    format!("wireskein://app/tab/{i}/{what}"),
                    format!("tab-{i}-{what}"),
                    format!("{title}: {what}"),
                    format!("Tab {i} ({title}): {desc}."),
                    mime,
                ));
            }
            if let Some(f) = t
                .get("file")
                .s()
                .filter(|f| !f.is_empty() && !files.iter().any(|x| x == f))
            {
                files.push(f.into());
                let name = Path::new(f)
                    .file_name()
                    .map_or(String::new(), |n| n.to_string_lossy().into_owned());
                for (what, desc) in DATA.get("file_resources").items() {
                    out.push(one(
                        file_uri(what, f),
                        format!("{what}-{name}"),
                        format!("{name}: {what}"),
                        format!("{f}: {}.", py_str(desc)),
                        "application/json",
                    ));
                }
            }
        }
        J::List(out)
    }

    /// A resource's contents ([{uri, mimeType, text | blob}]).
    fn read_resource(&self, uri: &str) -> Result<J, Not> {
        let u = Uri::of(uri).ok_or(Not::There)?;
        let document = |v: J| {
            J::List(vec![dict([
                ("uri", uri.into()),
                ("mimeType", "application/json".into()),
                ("text", v.dumps_py().into()),
            ])])
        };
        if u.tabs() {
            return Ok(document(self.tabs()?));
        }
        if let Some((n, what)) = u.tab() {
            let q = [("tab", J::Int(n))];
            return match what {
                "state" | "claims" => {
                    let path = format!("/api/{what}");
                    Ok(document(self.req("GET", &path, &q, None, None)?))
                }
                "screenshot" => {
                    let (png, _) = self.screenshot(&dict(q))?;
                    Ok(J::List(vec![dict([
                        ("uri", uri.into()),
                        ("mimeType", "image/png".into()),
                        ("blob", base64(&png).into()),
                    ])]))
                }
                _ => Err(Not::There),
            };
        }
        let what = u.file().ok_or(Not::There)?;
        let path = u
            .query("path")
            .ok_or_else(|| Not::Read(format!("{uri}: ?path= is needed (the recording's file)")))?;
        let mode = u.query("mode").unwrap_or("final");
        Ok(document(self.file_doc(what, &absolute(path), mode)?))
    }

    /// A file's overview (survey) or its analysis's summary, kept while the file stays as it was.
    fn file_doc(&self, what: &str, path: &str, mode: &str) -> Result<J, String> {
        let now = stamp(path);
        if now.is_none() {
            return Err(format!("{path}: No such file or directory"));
        }
        let key: Asked = (what.into(), path.into(), mode.into());
        if let Some((seen, doc)) = held(&self.docs).get(&key)
            && *seen == now
        {
            return Ok(doc.clone());
        }
        let args = |of: &[&str]| of.iter().map(|x| x.to_string()).collect::<Vec<_>>();
        let v = if what == "survey" {
            let (doc, _, _) = run_json(&args(&["survey", "--json", "--bins", "20", "--top", "5", path]), 600.0)?;
            shorten(&doc, 20, 0)
        } else {
            if !["final", "all"].contains(&mode) {
                return Err("mode: final or all".into());
            }
            let (doc, _, notes) = run_json(&args(&["analyze", "--mode", mode, path]), 600.0)?;
            dict([("summary", summarize(&doc, 20)), ("notes", notes.into())])
        };
        held(&self.docs).insert(key, (now, v.clone()));
        Ok(v)
    }

    /// One message: its answer (None for a notification).
    fn handle(self: &Arc<Server>, msg: &J) -> Option<J> {
        let id = msg.get("id");
        let Some(method) = msg.get("method").s().filter(|_| msg.get("jsonrpc").s() == Some("2.0")) else {
            return Some(error(id, -32600, "not a JSON-RPC 2.0 request"));
        };
        if !msg.has("id") {
            if method == "notifications/initialized" {
                // the lists' changes told from now on
                held(&self.state).initialized = true;
                self.follow();
            }
            return None;
        }
        let p = msg.get("params");
        let bad = |m: &str| error(id, -32602, m);
        let listed = |name: &str, app: &dyn Fn(&J) -> bool, keys: &[&str]| {
            let up = self.app_up();
            let all = DATA.get(name).list().iter().filter(|x| up || !app(x));
            let all: Vec<J> = all.map(|x| super::shape::of_keys(x, keys)).collect();
            answer(id, J::Dict(vec![(name.to_string(), all.into())]))
        };
        Some(match method {
            "initialize" => {
                let v = p.get("protocolVersion");
                let known = DATA.get("protocols").list().contains(v);
                let v = if known { v } else { DATA.get("default_protocol") };
                let changes = || dict([("listChanged", true.into())]);
                let resources = dict([("subscribe", true.into()), ("listChanged", true.into())]);
                let capabilities = dict([
                    ("tools", changes()),
                    ("logging", J::dict()),
                    ("completions", J::dict()),
                    ("resources", resources),
                    ("prompts", changes()),
                ]);
                let info = dict([
                    ("name", "wireskein".into()),
                    ("title", "WireSkein".into()),
                    ("version", crate::VERSION.into()),
                ]);
                let r = dict([
                    ("protocolVersion", v.clone()),
                    ("capabilities", capabilities),
                    ("serverInfo", info),
                    ("instructions", DATA.get("instructions").clone()),
                ]);
                answer(id, r)
            }
            "ping" => answer(id, J::dict()),
            "logging/setLevel" => {
                let levels: Vec<&str> = DATA.get("log_levels").list().iter().filter_map(J::s).collect();
                let place = |l: &str| levels.iter().position(|x| *x == l);
                let Some(k) = p.get("level").s().and_then(place) else {
                    return Some(bad(&format!("level: one of {}", levels.join(", "))));
                };
                // the app's events go as "info": sent while the level lets it through
                held(&self.state).log_events = Some(k) <= place("info");
                self.follow();
                answer(id, J::dict())
            }
            "tools/list" => {
                // (the app's tools while it answers; the files' always - a call is taken whatever was listed)
                let app = |t: &J| t.get("name").s().is_some_and(|n| n.starts_with("gui_"));
                let keys = ["name", "title", "description", "inputSchema", "annotations"];
                listed("tools", &app, &keys)
            }
            "prompts/list" => {
                let keys = ["name", "title", "description", "arguments"];
                listed("prompts", &|p| p.get("app").truthy(), &keys)
            }
            "tools/call" => {
                let Some(name) = p.get("name").s() else {
                    return Some(bad("tools/call needs name"));
                };
                let none = J::dict();
                let args = match p.get("arguments") {
                    a @ J::Dict(_) => a,
                    a if !a.truthy() => &none,
                    _ => return Some(bad("arguments: an object")),
                };
                answer(id, self.called(name, args))
            }
            "resources/list" => answer(id, dict([("resources", self.resources())])),
            "resources/templates/list" => answer(id, dict([("resourceTemplates", DATA.get("templates").clone())])),
            "resources/read" => match p.get("uri").s() {
                None => bad("resources/read needs uri"),
                Some(uri) => match self.read_resource(uri) {
                    Ok(v) => answer(id, dict([("contents", v)])),
                    Err(Not::There) => no_resource(id, uri),
                    Err(Not::Read(e)) => error(id, -32603, &e),
                },
            },
            "resources/subscribe" | "resources/unsubscribe" => match p.get("uri").s() {
                None => bad(&format!("{method} needs uri")),
                Some(uri) if self.subscribe(uri, method == "resources/subscribe") => answer(id, J::dict()),
                Some(uri) => no_resource(id, uri),
            },
            "completion/complete" => {
                let (of, arg) = (p.get("ref"), p.get("argument"));
                let (J::Dict(_), Some(name)) = (of, arg.get("name").s()) else {
                    return Some(bad("completion/complete needs ref and argument {name, value}"));
                };
                let value = Some(arg.get("value")).filter(|v| v.truthy()).map(py_str);
                match self.complete(of, name, &value.unwrap_or_default()) {
                    Err(e) => bad(&format!("nothing to complete: {e}")),
                    Ok(all) => {
                        let first: Vec<&str> = all.iter().take(100).map(String::as_str).collect();
                        let c = dict([
                            ("values", first.into()),
                            ("total", all.len().into()),
                            ("hasMore", (all.len() > 100).into()),
                        ]);
                        answer(id, dict([("completion", c)]))
                    }
                }
            }
            "prompts/get" => {
                let none = J::dict();
                let args = Some(p.get("arguments")).filter(|a| a.truthy()).unwrap_or(&none);
                let (Some(name), J::Dict(_)) = (p.get("name").s(), args) else {
                    return Some(bad("prompts/get needs name (and arguments: an object)"));
                };
                let Some(of) = named("prompts", name) else {
                    return Some(bad(&format!("no prompt {name}")));
                };
                let needed = of.get("arguments").list().iter().filter(|x| x.get("required").truthy());
                let missing: Vec<&str> = (needed.filter_map(|x| x.get("name").s()))
                    .filter(|k| !args.get(k).truthy())
                    .collect();
                if !missing.is_empty() {
                    return Some(bad(&format!("missing: {}", missing.join(", "))));
                }
                let text = prompt_text(of.get("text").s().unwrap_or(""), args);
                let content = dict([("type", "text".into()), ("text", text.into())]);
                let message = dict([("role", "user".into()), ("content", content)]);
                let r = dict([
                    ("description", of.get("description").clone()),
                    ("messages", J::List(vec![message])),
                ]);
                answer(id, r)
            }
            _ => error(id, -32601, &format!("no method {method}")),
        })
    }

    /// A tool called: its result, or what was wrong as one.
    fn called(&self, name: &str, args: &J) -> J {
        let Some(tool) = named("tools", name) else {
            let all: Vec<&str> = (DATA.get("tools").list().iter())
                .filter_map(|t| t.get("name").s())
                .collect();
            return failed(&format!(
                "no tool {name}{} (those there are: {})",
                meant(name, &all),
                all.join(", ")
            ));
        };
        let got = arguments(tool.get("inputSchema"), args).and_then(|a| self.call(name, &a));
        match got {
            Ok(v) => v.result(),
            Err(e) => failed(&e),
        }
    }
}

/// The stamp of the file a resource is of.
fn stamp_of(uri: &str) -> Stamp {
    stamp(&absolute(Uri::of(uri)?.query("path")?))
}

/// The requests waiting for their turn, the one running, and those the client gave up.
#[derive(Default)]
struct Turns {
    waiting: BTreeSet<String>,
    running: Option<String>,
    dropped: BTreeSet<String>,
}

/// The messages answered one after another, on a thread of its own: a ping is answered and a cancelled request is let go
/// while a long one runs.
fn answered(server: &Arc<Server>, turns: &Mutex<Turns>, messages: std::sync::mpsc::Receiver<J>) {
    for m in messages {
        let out = match &m {
            J::List(all) => {
                let all: Vec<J> = all.iter().filter_map(|m| server.handle(m)).collect();
                (!all.is_empty()).then_some(J::List(all))
            }
            m if !m.has("id") => server.handle(m),
            m => {
                let k = m.get("id").dumps_py();
                {
                    let mut t = held(turns);
                    t.waiting.remove(&k);
                    if t.dropped.remove(&k) {
                        continue;
                    }
                    t.running = Some(k.clone());
                    GONE.store(false, Ordering::Relaxed);
                }
                let out = server.handle(m);
                let mut t = held(turns);
                t.running = None;
                out.filter(|_| !t.dropped.remove(&k))
            }
        };
        if let Some(out) = out {
            server.send(&out);
        }
    }
}

/// Messages read a line each until stdin ends; answers written a line each.
pub fn serve(file: Option<PathBuf>, timeout: f64) {
    let server = Arc::new(Server {
        file,
        timeout,
        state: Mutex::default(),
        docs: Mutex::default(),
        out: Mutex::default(),
    });
    let turns = Arc::new(Mutex::new(Turns::default()));
    let (put, messages) = std::sync::mpsc::channel();
    let worker = std::thread::spawn({
        let (server, turns) = (server.clone(), turns.clone());
        move || answered(&server, &turns, messages)
    });
    for line in std::io::stdin().lock().split(b'\n') {
        let Ok(line) = line else { break };
        let line = String::from_utf8_lossy(&line);
        if line.trim().is_empty() {
            continue;
        }
        let m = match J::parse(line.trim()) {
            Err(e) => {
                server.send(&error(&J::Null, -32700, &format!("not JSON: {e}")));
                continue;
            }
            Ok(m) => m,
        };
        match m.get("method").s() {
            Some("ping") => {
                if let Some(out) = server.handle(&m) {
                    server.send(&out);
                }
            }
            // (not begun, or its program stopped; no answer is sent)
            Some("notifications/cancelled") => {
                let k = m.get("params").get("requestId").dumps_py();
                let mut t = held(&turns);
                let running = t.running.as_ref() == Some(&k);
                if running {
                    GONE.store(true, Ordering::Relaxed);
                }
                if running || t.waiting.contains(&k) {
                    t.dropped.insert(k);
                }
            }
            _ => {
                if m.has("id") {
                    held(&turns).waiting.insert(m.get("id").dumps_py());
                }
                if put.send(m).is_err() {
                    break;
                }
            }
        }
    }
    // (every message answered)
    drop(put);
    worker.join().ok();
}

impl From<No> for Not {
    fn from(e: No) -> Not {
        Not::Read(e.said())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_served_is_there() {
        assert_eq!(DATA.get("prompts").list().len(), 3);
        assert!(DATA.get("tools").list().len() > 25);
        for t in DATA.get("tools").list() {
            assert_eq!(t.get("inputSchema").get("type").s(), Some("object"));
        }
    }

    #[test]
    fn uris_and_paths() {
        let known = |u: &str| Uri::of(u).is_some_and(|u| u.known());
        assert!(known("wireskein://app/tabs") && known("wireskein://app/tab/12/claims"));
        assert!(known("wireskein://file/survey?path=%2Fa%20b"));
        for no in [
            "wireskein://app/tab/x/claims",
            "wireskein://app/tab/0/x",
            "wireskein://file/survey",
            "http://app/tabs",
        ] {
            assert!(!known(no), "{no}");
        }
        assert_eq!(unquoted("a%20b+c%2"), "a b c%2");
        assert_eq!(
            file_uri("survey", "/a b/é"),
            "wireskein://file/survey?path=%2Fa%20b%2F%C3%A9"
        );
    }

    #[test]
    fn a_slot_is_filled_once() {
        let a = J::parse(r#"{"description": "x {lines} {", "lines": "cs", "tab": 0}"#).unwrap();
        let text = r#"{description}|{lines}|{"Term": {"line": 1}}|{where}"#;
        assert_eq!(
            prompt_text(text, &a),
            r#"x {lines} {| Lines to look at: cs.|{"Term": {"line": 1}}|tab 0 of the desktop app (pass tab=0 to the gui_ tools)"#
        );
    }
}
