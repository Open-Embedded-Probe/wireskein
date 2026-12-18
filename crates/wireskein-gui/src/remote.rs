//! The automation API (provisional, docs/interface.md §7): the app's state read and its commands given by another
//! program or an AI agent on this computer, over HTTP on 127.0.0.1.
//!
//! `wireskein-gui --listen` (or the File menu, kept in gui.json) serves it on a port of its own (`--port N`; any
//! free one by default). Each start makes a token and writes `{"url", "port", "token", "pid", "api"}` to a file
//! only the user can read (`gui-remote.json` beside gui.json; `--listen-file PATH` or `WIRESKEIN_GUI_REMOTE` for
//! another), taken away when the app stops serving. A request is let in only:
//!
//! - on 127.0.0.1 (the socket is bound there), with a Host of `127.0.0.1:PORT` or `localhost:PORT` (a page of
//!   another site cannot reach it through a name of its own: DNS rebinding);
//! - with the token (`Authorization: Bearer TOKEN`, or `X-WireSkein-Token: TOKEN`);
//! - with no `Origin` and no `Sec-Fetch-Site` other than `none`: a browser's page is refused (the API is for
//!   programs; it answers no CORS).
//!
//! The requests go to the app's frame, which answers them from the session of the tab asked (`?tab=I`, the tab in
//! front by default) with the core's `remote::handle`; the app's own: `GET /api/info`, `GET /api/tabs`,
//! `POST /api/tab`, `POST /api/open`, `GET /api/screenshot` (a waveform view drawn on its own as PNG: `shot`;
//! `pointer=X,Y` with the pointer held there; or a panel, `panel=persist`: `App::panel_image`).
//! A command with `"wait": true` is answered once its tab's jobs are done.
//!
//! `GET /api/events` is answered by the connection's own thread from the events the frame tells (`Events`: what
//! changed in each tab, the core's `events::Watch`, and the tabs): server-sent events (`Accept:
//! text/event-stream` or `?stream=1`) or a long poll (`?since=N&timeout=S`, JSON).

use crate::App;
use eframe::egui;
use serde_json::json;
use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;
use wireskein_view::Session;
use wireskein_view::text::tr;

/// The largest body taken (a recording's bytes as JSON fit; a path is the usual way).
pub const MAX_BODY: usize = 64 << 20;
/// How long a connection may take to send its request.
const READ_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a request waits for its answer (a command waiting for its jobs, at most `MAX_WAIT`).
pub const MAX_WAIT: Duration = Duration::from_secs(600);

/// A request let in, for the frame to answer through `reply`.
pub struct Incoming {
    pub method: String,
    pub path: String,
    pub query: String,
    pub body: Vec<u8>,
    pub reply: Sender<Answer>,
}

/// An answer: its status, its body and the body's type.
pub type Answer = (u16, Vec<u8>, &'static str);

/// The JSON type.
pub const JSON: &str = "application/json";
/// The events kept for a client that asks from an earlier one.
pub const EVENTS_KEPT: usize = 2000;
/// The longest a long poll waits.
pub const MAX_POLL: Duration = Duration::from_secs(300);
/// A comment sent on an event stream when nothing happened for this long (the connection kept).
const KEEPALIVE: Duration = Duration::from_secs(15);

/// The events told so far (the last `EVENTS_KEPT`), numbered from 1; the connections waiting for them woken.
#[derive(Default)]
pub struct Events {
    inner: Mutex<EventsIn>,
    cv: Condvar,
}

#[derive(Default)]
struct EventsIn {
    last: u64,
    kept: VecDeque<serde_json::Value>,
    stopped: bool,
}

impl Events {
    /// An event told (its `id` and `time` added).
    pub fn push(&self, mut e: serde_json::Value) {
        let Ok(mut g) = self.inner.lock() else { return };
        g.last += 1;
        e["id"] = json!(g.last);
        e["time"] = json!(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs_f64())
                .unwrap_or(0.0)
        );
        g.kept.push_back(e);
        while g.kept.len() > EVENTS_KEPT {
            g.kept.pop_front();
        }
        drop(g);
        self.cv.notify_all();
    }

    /// The number of the last event told.
    pub fn last(&self) -> u64 {
        self.inner.lock().map(|g| g.last).unwrap_or(0)
    }

    fn stop(&self) {
        if let Ok(mut g) = self.inner.lock() {
            g.stopped = true;
        }
        self.cv.notify_all();
    }

    /// The events after `since` of the kinds asked (all when empty), waited for up to `timeout`: (events, the
    /// number to ask from next, stopped).
    pub fn wait(&self, since: u64, kinds: &[String], timeout: Duration) -> (Vec<serde_json::Value>, u64, bool) {
        let until = std::time::Instant::now() + timeout;
        let Ok(mut g) = self.inner.lock() else {
            return (vec![], since, true);
        };
        loop {
            let found: Vec<serde_json::Value> = g
                .kept
                .iter()
                .filter(|e| e["id"].as_u64().is_some_and(|i| i > since))
                .filter(|e| kinds.is_empty() || e["kind"].as_str().is_some_and(|k| kinds.iter().any(|x| x == k)))
                .cloned()
                .collect();
            let now = std::time::Instant::now();
            if !found.is_empty() || g.stopped || now >= until {
                return (found, g.last.max(since), g.stopped);
            }
            g = match self.cv.wait_timeout(g, until - now) {
                Ok((g, _)) => g,
                Err(_) => return (vec![], since, true),
            };
        }
    }
}

/// The server: its port, its token and the file that tells them, the requests let in.
pub struct Server {
    pub port: u16,
    pub token: String,
    pub file: Option<PathBuf>,
    pub rx: Receiver<Incoming>,
    /// what changed, told to the connections that listen (`GET /api/events`)
    pub events: Arc<Events>,
    stop: Arc<AtomicBool>,
}

/// Where the token file goes by default: beside gui.json (None where the OS gives no place).
pub fn default_file() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("WIRESKEIN_GUI_REMOTE").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(p));
    }
    Some(crate::config::path()?.with_file_name("gui-remote.json"))
}

/// A new token: 32 random bytes as hex.
pub(crate) fn token() -> Result<String, String> {
    let mut b = [0u8; 32];
    getrandom::fill(&mut b).map_err(|e| format!("no random bytes for a token: {e}"))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

/// A file only its owner can read and write, written whole.
pub(crate) fn write_private(p: &std::path::Path, text: &str) -> Result<(), String> {
    if let Some(d) = p.parent() {
        std::fs::create_dir_all(d).map_err(|e| format!("{}: {e}", d.display()))?;
    }
    let tmp = p.with_extension("json.tmp");
    let _ = std::fs::remove_file(&tmp);
    let mut o = std::fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        o.mode(0o600);
    }
    let mut f = o.open(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
    f.write_all(text.as_bytes())
        .map_err(|e| format!("{}: {e}", tmp.display()))?;
    drop(f);
    std::fs::rename(&tmp, p).map_err(|e| format!("{}: {e}", p.display()))
}

impl Server {
    /// Listening on 127.0.0.1:`port` (0: any free port), the token written to `file`; `wake` called when a request
    /// comes (the frame drawn to answer it).
    pub fn start(port: u16, file: Option<PathBuf>, wake: Arc<dyn Fn() + Send + Sync>) -> Result<Server, String> {
        let listener = TcpListener::bind(("127.0.0.1", port)).map_err(|e| format!("127.0.0.1:{port}: {e}"))?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let token = token()?;
        if let Some(f) = &file {
            let doc = serde_json::json!({
                "app": "wireskein-gui",
                "api": wireskein_view::remote::API,
                "url": format!("http://127.0.0.1:{port}"),
                "port": port,
                "token": token,
                "pid": std::process::id(),
            });
            write_private(f, &serde_json::to_string_pretty(&doc).unwrap_or_default())?;
        }
        let (tx, rx) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let st = stop.clone();
        let tok = token.clone();
        let tx = Arc::new(Mutex::new(tx));
        let events = Arc::new(Events::default());
        let ev = events.clone();
        std::thread::Builder::new()
            .name("wireskein-remote".into())
            .spawn(move || {
                for conn in listener.incoming() {
                    if st.load(Ordering::Relaxed) {
                        break;
                    }
                    let Ok(conn) = conn else { continue };
                    let (tok, tx, wake, ev) = (tok.clone(), tx.clone(), wake.clone(), ev.clone());
                    let _ = std::thread::Builder::new()
                        .name("wireskein-remote-conn".into())
                        .spawn(move || serve(conn, port, &tok, &tx, &*wake, &ev));
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Server {
            port,
            token,
            file,
            rx,
            events,
            stop,
        })
    }

    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    /// Serving stopped: no request let in any more; the token file taken away (when it is still this one's).
    pub fn stop(&mut self) {
        if self.stop.swap(true, Ordering::Relaxed) {
            return;
        }
        self.events.stop();
        // the accepting thread woken to see it
        let _ = TcpStream::connect_timeout(&([127, 0, 0, 1], self.port).into(), Duration::from_millis(200));
        if let Some(f) = &self.file
            && std::fs::read_to_string(f).is_ok_and(|t| t.contains(&self.token))
        {
            let _ = std::fs::remove_file(f);
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop();
    }
}

/// An answer written and the connection closed.
fn respond(mut conn: TcpStream, code: u16, body: &[u8], mime: &str) {
    let reason = match code {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        413 => "Payload Too Large",
        422 => "Unprocessable Entity",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "Error",
    };
    let head = format!(
        "HTTP/1.1 {code} {reason}\r\nContent-Type: {mime}\r\nContent-Length: {}\r\nCache-Control: no-store\r\n\
         X-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = conn.write_all(head.as_bytes());
    let _ = conn.write_all(body);
    let _ = conn.flush();
}

fn error(conn: TcpStream, code: u16, e: &str) {
    respond(
        conn,
        code,
        serde_json::json!({"ok": false, "error": e}).to_string().as_bytes(),
        JSON,
    );
}

/// Whether a Host header names this server on the loopback.
pub fn host_ok(host: &str, port: u16) -> bool {
    let host = host.trim().to_ascii_lowercase();
    host == format!("127.0.0.1:{port}") || host == format!("localhost:{port}")
}

/// Whether two tokens are the same (in a time that does not tell how much of them is).
pub(crate) fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// One connection: its request read and checked, handed to the frame, its answer written.
fn serve(
    conn: TcpStream,
    port: u16,
    token: &str,
    tx: &Mutex<Sender<Incoming>>,
    wake: &(dyn Fn() + Send + Sync),
    events: &Events,
) {
    let _ = conn.set_read_timeout(Some(READ_TIMEOUT));
    let Ok(read_half) = conn.try_clone() else { return };
    let mut r = BufReader::new(read_half);
    let mut line = String::new();
    if r.read_line(&mut line).is_err() || line.len() > 8192 {
        return error(conn, 400, "no request line");
    }
    let mut parts = line.split_whitespace();
    let (Some(method), Some(target)) = (parts.next(), parts.next()) else {
        return error(conn, 400, "no request line");
    };
    let (method, target) = (method.to_string(), target.to_string());
    let mut headers: Vec<(String, String)> = vec![];
    let mut size = 0;
    loop {
        let mut h = String::new();
        match r.read_line(&mut h) {
            Ok(0) => break,
            Ok(n) => size += n,
            Err(_) => return error(conn, 400, "headers not read"),
        }
        if size > 65536 {
            return error(conn, 400, "headers too long");
        }
        let h = h.trim_end();
        if h.is_empty() {
            break;
        }
        if let Some((k, v)) = h.split_once(':') {
            headers.push((k.trim().to_ascii_lowercase(), v.trim().to_string()));
        }
    }
    let header = |k: &str| headers.iter().find(|(x, _)| x == k).map(|(_, v)| v.as_str());
    // the checks: the loopback's own name, no browser's page, the token
    if !header("host").is_some_and(|h| host_ok(h, port)) {
        return error(
            conn,
            403,
            "the Host is not this server's (127.0.0.1 or localhost with its port)",
        );
    }
    if header("origin").is_some() || header("sec-fetch-site").is_some_and(|v| v != "none") {
        return error(conn, 403, "a page in a browser is not let in (the API is for programs)");
    }
    let given = header("authorization")
        .and_then(|v| v.strip_prefix("Bearer ").or_else(|| v.strip_prefix("bearer ")))
        .or(header("x-wireskein-token"))
        .map(str::trim);
    if !given.is_some_and(|g| same(g, token)) {
        return error(
            conn,
            401,
            "the token is needed (Authorization: Bearer TOKEN, from the token file)",
        );
    }
    let len: usize = header("content-length").and_then(|v| v.parse().ok()).unwrap_or(0);
    if len > MAX_BODY {
        return error(conn, 413, "the body is too large");
    }
    let mut body = vec![0u8; len];
    if r.read_exact(&mut body).is_err() {
        return error(conn, 400, "the body was not read whole");
    }
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p.to_string(), q.to_string()),
        None => (target.clone(), String::new()),
    };
    if method == "GET" && path == "/api/events" {
        let stream = header("accept").is_some_and(|a| a.contains("text/event-stream"))
            || wireskein_view::remote::query_value(&query, "stream").is_some_and(|v| v == "1" || v == "true");
        let last_id = header("last-event-id").and_then(|v| v.trim().parse::<u64>().ok());
        return serve_events(conn, events, &query, stream, last_id);
    }
    let (reply, answer) = channel();
    let sent = tx.lock().is_ok_and(|t| {
        t.send(Incoming {
            method,
            path,
            query,
            body,
            reply,
        })
        .is_ok()
    });
    if !sent {
        return error(conn, 503, "the app is not serving any more");
    }
    wake();
    match answer.recv_timeout(MAX_WAIT + Duration::from_secs(5)) {
        Ok((code, body, mime)) => respond(conn, code, &body, mime),
        Err(_) => error(conn, 504, "the app did not answer in time"),
    }
}

/// `GET /api/events`: a stream of server-sent events (each `id`, `event` = its kind, `data` = its JSON; a comment
/// every `KEEPALIVE` while nothing happens) until the client goes or the app stops serving; or one long poll's
/// answer `{"events": [...], "next": N}` (`since`: after which, the events from now when not given; `timeout`
/// seconds, 30 by default; `kinds=a,b`).
fn serve_events(mut conn: TcpStream, events: &Events, query: &str, stream: bool, last_id: Option<u64>) {
    use wireskein_view::remote::query_value;
    let kinds: Vec<String> = query_value(query, "kinds")
        .map(|k| {
            k.split(',')
                .map(|x| x.trim().to_string())
                .filter(|x| !x.is_empty())
                .collect()
        })
        .unwrap_or_default();
    if let Some(bad) = kinds
        .iter()
        .find(|k| !wireskein_view::events::KINDS.contains(&k.as_str()))
    {
        return error(
            conn,
            400,
            &format!(
                "kinds: no kind {bad} (one of {})",
                wireskein_view::events::KINDS.join(", ")
            ),
        );
    }
    let since = match query_value(query, "since").map(|v| v.parse::<u64>()) {
        Some(Ok(n)) => n,
        Some(Err(_)) => return error(conn, 400, "since: an event's number"),
        None => last_id.unwrap_or_else(|| events.last()),
    };
    if !stream {
        let t = query_value(query, "timeout")
            .and_then(|v| v.parse::<f64>().ok())
            .filter(|t| t.is_finite() && *t >= 0.0)
            .map(|t| Duration::from_secs_f64(t).min(MAX_POLL))
            .unwrap_or(Duration::from_secs(30));
        let (found, next, _) = events.wait(since, &kinds, t);
        let body = json!({"ok": true, "events": found, "next": next});
        return respond(conn, 200, body.to_string().as_bytes(), JSON);
    }
    let _ = conn.set_write_timeout(Some(Duration::from_secs(10)));
    let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-store\r\n\
                X-Content-Type-Options: nosniff\r\nConnection: close\r\n\r\n: wireskein events\n\n";
    if conn.write_all(head.as_bytes()).and_then(|_| conn.flush()).is_err() {
        return;
    }
    let mut since = since;
    loop {
        let (found, next, stopped) = events.wait(since, &kinds, KEEPALIVE);
        since = next;
        let mut out = String::new();
        for e in &found {
            let kind = e["kind"].as_str().unwrap_or("event");
            out.push_str(&format!("id: {}\nevent: {kind}\ndata: {e}\n\n", e["id"]));
        }
        if found.is_empty() {
            out.push_str(": keepalive\n\n");
        }
        if conn.write_all(out.as_bytes()).and_then(|_| conn.flush()).is_err() || stopped {
            return;
        }
    }
}

/// A command waiting for its tab's jobs (`"wait": true`): answered once they are done, or at its time.
pub struct Waiting {
    pub key: u64,
    pub reply: wireskein_view::remote::Reply,
    pub tx: Sender<Answer>,
    pub until: std::time::Instant,
    pub deliveries: Vec<wireskein_view::session::Delivery>,
}

fn send(tx: &Sender<Answer>, code: u16, body: &serde_json::Value) {
    let _ = tx.send((code, body.to_string().into_bytes(), JSON));
}

impl App {
    /// The automation API served or not; said in the status line (its URL and token file, or why it could not be).
    pub fn set_remote(&mut self, ctx: &egui::Context, on: bool) {
        if !on {
            if let Some(mut r) = self.remote.take() {
                r.stop();
            }
            for w in std::mem::take(&mut self.remote_waits) {
                send(&w.tx, 503, &json!({"ok": false, "error": "the app stopped serving"}));
            }
            return;
        }
        if self.remote.is_some() {
            return;
        }
        let file = self
            .args
            .listen_file
            .clone()
            .or_else(|| if self.args.no_config { None } else { default_file() });
        let c = ctx.clone();
        match Server::start(self.args.port, file, Arc::new(move || c.request_repaint())) {
            Ok(r) => {
                let lang = self.s.lang;
                let mut m = format!("{} {}", tr("remote.serving", lang), r.url());
                if let Some(f) = &r.file {
                    m.push_str(&format!(" · {} {}", tr("remote.token_file", lang), f.display()));
                }
                // (the command line's user sees it too; with no file to hold the token - `--no-config` without
                // `--listen-file` - the token itself, on the terminal of whoever started the app)
                eprintln!("wireskein-gui: {m}");
                if r.file.is_none() {
                    eprintln!("wireskein-gui: token {}", r.token);
                }
                self.u.message(m, false);
                self.remote = Some(r);
            }
            Err(e) => self.u.message(format!("{}: {e}", tr("remote.menu", self.s.lang)), true),
        }
    }

    /// The session of the tab with this key (the one in front or a parked one).
    fn session_by_key(&mut self, key: u64) -> Option<&mut Session> {
        let front = self.active_key();
        if key == front {
            return Some(&mut self.s);
        }
        self.tabs
            .iter_mut()
            .find(|t| t.key == key)
            .and_then(|t| t.parked.as_mut())
            .map(|p| &mut p.s)
    }

    /// The requests come in answered, and the commands waiting for their jobs once these are done.
    pub(crate) fn pump_remote(&mut self, ctx: &egui::Context) {
        let mut incoming = vec![];
        if let Some(r) = &self.remote {
            while let Ok(i) = r.rx.try_recv() {
                incoming.push(i);
            }
        }
        for i in incoming {
            self.answer(i);
        }
        let now = std::time::Instant::now();
        let mut left = vec![];
        for mut w in std::mem::take(&mut self.remote_waits) {
            let Some(s) = self.session_by_key(w.key) else {
                send(&w.tx, 410, &json!({"ok": false, "error": "the tab was closed"}));
                continue;
            };
            while let Some(d) = s.take_delivery() {
                w.deliveries.push(d);
            }
            let late = now >= w.until;
            if s.busy() && !late {
                left.push(w);
                continue;
            }
            let mut reply = w.reply;
            wireskein_view::remote::finish_wait(s, &mut reply, std::mem::take(&mut w.deliveries));
            if late {
                reply.body["timeout"] = json!(true);
            }
            send(&w.tx, reply.status, &reply.body);
        }
        self.remote_waits = left;
        if !self.remote_waits.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(30));
        }
    }

    /// The tabs as the API gives them.
    fn tabs_json(&self) -> serde_json::Value {
        let a = self.active_tab();
        json!(
            (0..self.tabs.len())
                .map(|i| {
                    let s = self.tab_session(i);
                    json!({
                        "index": i,
                        "key": self.tabs[i].key,
                        "title": self.tab_title(i),
                        "name": self.tabs[i].name,
                        "recording": s.and_then(|s| s.doc.as_ref().map(|d| d.title.clone())),
                        "file": s.and_then(|s| s.doc.as_ref()).and_then(|d| match &d.source {
                            wireskein_view::document::Source::Path(p) => Some(p.to_string_lossy().to_string()),
                            _ => None,
                        }),
                        "front": i == a,
                        "window": self.tabs[i].window.is_some(),
                        "window_id": self.tabs[i].window,
                        "busy": s.is_some_and(|s| s.busy()),
                        "unsaved": s.is_some_and(|s| s.unsaved().is_some()),
                    })
                })
                .collect::<Vec<_>>()
        )
    }

    /// A request answered: the app's own (info, tabs, opening a file as the app does), else the core's on the tab
    /// asked (`?tab=I`; the one in front by default).
    fn answer(&mut self, inc: Incoming) {
        use wireskein_view::remote::{Request, handle, query_value};
        let tx = inc.reply.clone();
        let body: serde_json::Value = serde_json::from_slice(&inc.body).unwrap_or(serde_json::Value::Null);
        match (inc.method.as_str(), inc.path.as_str()) {
            ("GET", "/api/info") => {
                return send(
                    &tx,
                    200,
                    &json!({
                        "app": "wireskein-gui",
                        "wireskein": env!("CARGO_PKG_VERSION"),
                        "api": wireskein_view::remote::API,
                        "tabs": self.tabs.len(),
                        "front": self.active_tab(),
                        "lang": self.s.lang,
                    }),
                );
            }
            ("GET", "/api/tabs") => return send(&tx, 200, &self.tabs_json()),
            ("POST", "/api/tab") => {
                let n = self.tabs.len();
                let idx = |k: &str| body.get(k).and_then(|v| v.as_u64()).map(|v| v as usize);
                let bad = |k: &str| json!({"ok": false, "error": format!("{k}: a tab's index below {n}")});
                if body.get("new").and_then(|v| v.as_bool()) == Some(true) {
                    self.new_tab();
                } else if let Some(i) = idx("switch") {
                    if i >= n {
                        return send(&tx, 400, &bad("switch"));
                    }
                    self.switch_tab(i);
                } else if let Some(i) = idx("close") {
                    if i >= n {
                        return send(&tx, 400, &bad("close"));
                    }
                    // (something unsaved: the core's question waits in the tab, as a click on its × does)
                    self.close_tab(i);
                } else if let Some(i) = idx("rename") {
                    if i >= n {
                        return send(&tx, 400, &bad("rename"));
                    }
                    let name = body.get("name").and_then(|v| v.as_str()).map(str::to_string);
                    self.rename_tab(i, name);
                } else if let Some(i) = idx("detach") {
                    if i >= n {
                        return send(&tx, 400, &bad("detach"));
                    }
                    // into a window of tabs already open (its `window_id`), else one of its own
                    match body.get("window").and_then(|v| v.as_u64()) {
                        Some(w) => {
                            if self.tabs[i].window == Some(w) {
                                self.place_tab(self.tabs[i].key, Some(w), None);
                            } else if self.move_to_window(i, Some(w), None).is_none() {
                                return send(&tx, 400, &json!({"ok": false, "error": format!("no window {w}")}));
                            }
                        }
                        None => self.detach_tab(i),
                    }
                } else if let Some(i) = idx("attach") {
                    if i >= n {
                        return send(&tx, 400, &bad("attach"));
                    }
                    self.attach_tab(i);
                } else if let (Some(i), Some(j)) = (idx("move"), idx("to")) {
                    if i >= n || j >= n {
                        return send(&tx, 400, &bad("move / to"));
                    }
                    self.move_tab(i, j);
                } else {
                    return send(
                        &tx,
                        400,
                        &json!({"ok": false, "error": "one of {\"new\": true}, {\"switch\": I}, {\"close\": I}, {\"rename\": I, \"name\": S}, {\"move\": I, \"to\": J}, {\"detach\": I}, {\"attach\": I}"}),
                    );
                }
                return send(&tx, 200, &json!({"ok": true, "tabs": self.tabs_json()}));
            }
            ("POST", "/api/open") => {
                // a recording or a run opened as the app opens one (a tab of its own unless the one in front is
                // empty), answered at once or once read and analysed ("wait": true)
                let Some(p) = body.get("path").and_then(|v| v.as_str()) else {
                    return send(&tx, 400, &json!({"ok": false, "error": "{\"path\": FILE}"}));
                };
                self.open_path(p);
                let key = self.active_key();
                let r =
                    json!({"ok": self.s.last_error.is_none(), "error": self.s.last_error, "tab": self.active_tab()});
                if body.get("wait").and_then(|v| v.as_bool()) == Some(true) {
                    let mut reply = wireskein_view::remote::Reply::ok(r);
                    reply.wait = true;
                    return self.remote_waits.push(Waiting {
                        key,
                        reply,
                        tx,
                        until: std::time::Instant::now() + MAX_WAIT,
                        deliveries: vec![],
                    });
                }
                return send(&tx, 200, &r);
            }
            _ => {}
        }
        let i = match query_value(&inc.query, "tab") {
            None => self.active_tab(),
            Some(v) => match v.parse::<usize>() {
                Ok(i) if i < self.tabs.len() => i,
                _ => return send(&tx, 404, &json!({"ok": false, "error": format!("no tab {v}")})),
            },
        };
        if (inc.method.as_str(), inc.path.as_str()) == ("GET", "/api/screenshot") {
            // drawn from the tab's own parts, in front or not (none brought to the front)
            return match self.screenshot(i, &inc.query) {
                Ok(png) => {
                    let _ = tx.send((200, png, "image/png"));
                }
                Err((code, e)) => send(&tx, code, &json!({"ok": false, "error": e})),
            };
        }
        let key = self.tabs[i].key;
        let front = i == self.active_tab();
        let req = Request {
            method: &inc.method,
            path: &inc.path,
            query: &inc.query,
            body: &inc.body,
        };
        let Some(s) = self.session_by_key(key) else { return };
        let reply = handle(s, &req);
        // what only the frontend does: done for the tab in front
        if front {
            self.u.actions.extend(reply.ui.iter().copied());
        }
        if reply.wait {
            let until = std::time::Instant::now()
                + body
                    .get("timeout")
                    .and_then(|v| v.as_f64())
                    .filter(|t| *t > 0.0)
                    .map(|t| Duration::from_secs_f64(t).min(MAX_WAIT))
                    .unwrap_or(MAX_WAIT);
            self.remote_waits.push(Waiting {
                key,
                reply,
                tx,
                until,
                deliveries: vec![],
            });
        } else {
            send(&tx, reply.status, &reply.body);
        }
    }
}

impl App {
    /// `GET /api/screenshot` of tab i, from its parts (`view_image_at`, `panel_image_at`): `view=ID` (the focused one), `t0` / `t1` ticks or `from` / `to`
    /// times (as the view shows now), `width` / `height` in points (as drawn now), `scale` pixels a point (the
    /// window's): the PNG. `panel=NAME` (`Tab::api_name`): that panel instead (`App::panel_image`).
    fn screenshot(&mut self, i: usize, q: &str) -> Result<Vec<u8>, (u16, String)> {
        use wireskein_view::remote::{query_range, query_value};
        let num = |k: &str| -> Result<Option<f64>, (u16, String)> {
            match query_value(q, k) {
                None => Ok(None),
                Some(v) => v
                    .parse::<f64>()
                    .ok()
                    .filter(|x| x.is_finite() && *x > 0.0)
                    .map(Some)
                    .ok_or((400, format!("{k}: a positive number"))),
            }
        };
        // a panel (`panel=persist`, ...): drawn on its own as the window would, at the size asked (800 × 600 points
        // unless one is given); one with no recording draws what it shows then
        if let Some(name) = query_value(q, "panel") {
            let tab = crate::app::Tab::from_api_name(&name).ok_or_else(|| {
                let names: Vec<String> = crate::app::Tab::SINGLE.iter().filter_map(|t| t.api_name()).collect();
                (
                    400,
                    format!("panel: one of {}, terminal-ID (not {name})", names.join(", ")),
                )
            })?;
            let (w, h) = (num("width")?.unwrap_or(800.0), num("height")?.unwrap_or(600.0));
            let ppp = num("scale")?.map_or(self.ppp, |x| x as f32);
            let (px, w, h) = self.panel_image_at(i, &tab, (w as f32, h as f32), ppp);
            return Ok(crate::png::encode(w, h, &px));
        }
        let (cx, _) = self.tab_parts(i).ok_or((404, format!("no tab {i}")))?;
        if cx.s.doc.is_none() {
            return Err((409, "no recording open in this tab".into()));
        }
        let range = query_range(cx.s, q).map_err(|e| (400, e))?;
        let size = match (num("width")?, num("height")?) {
            (None, None) => None,
            (w, h) => {
                let shown =
                    cx.t.wave_rects
                        .get(
                            &query_value(q, "view")
                                .and_then(|v| v.parse().ok())
                                .unwrap_or(cx.s.focus.0),
                        )
                        .map(|r| (r.width(), r.height()))
                        .unwrap_or((1200.0, 600.0));
                Some((
                    w.map(|x| x as f32).unwrap_or(shown.0),
                    h.map(|x| x as f32).unwrap_or(shown.1),
                ))
            }
        };
        let view = match query_value(q, "view") {
            None => None,
            Some(v) => Some(v.parse::<u32>().map_err(|_| (400, "view: a view's id".to_string()))?),
        };
        let pointer = match query_value(q, "pointer") {
            None => None,
            Some(v) => {
                let xy: Vec<f32> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                match xy[..] {
                    [x, y] if x.is_finite() && y.is_finite() => Some((x, y)),
                    _ => return Err((400, "pointer: X,Y points from the view's top left".to_string())),
                }
            }
        };
        let ask = crate::shot::ViewShot {
            view,
            range,
            size,
            scale: num("scale")?.map(|x| x as f32),
            pointer,
        };
        let (px, w, h) = self.view_image_at(i, &ask).map_err(|e| (400, e))?;
        Ok(crate::png::encode(w, h, &px))
    }

    /// What changed in each tab (and the tabs themselves) told to the API's listeners.
    pub(crate) fn emit_events(&mut self, ctx: &egui::Context) {
        let Some(ev) = self.remote.as_ref().map(|r| r.events.clone()) else {
            self.watches.clear();
            self.tabs_seen = None;
            return;
        };
        let now = self.started.elapsed().as_secs_f64();
        let sig: (Vec<(u64, Option<u64>)>, u64) =
            (self.tabs.iter().map(|t| (t.key, t.window)).collect(), self.active_key());
        if self.tabs_seen.as_ref() != Some(&sig) {
            if self.tabs_seen.is_some() {
                ev.push(json!({"kind": "tabs", "front": self.active_tab(), "tabs": self.tabs_json()}));
            }
            self.tabs_seen = Some(sig);
        }
        let mut watches = std::mem::take(&mut self.watches);
        let mut pending = false;
        for i in 0..self.tabs.len() {
            let key = self.tabs[i].key;
            let Some(s) = self.tab_session(i) else { continue };
            let w = watches.entry(key).or_default();
            for mut e in w.poll(s, now) {
                e["tab"] = json!(i);
                e["key"] = json!(key);
                ev.push(e);
            }
            pending |= w.pending(s);
        }
        watches.retain(|k, _| self.tabs.iter().any(|t| t.key == *k));
        self.watches = watches;
        if pending {
            ctx.request_repaint_after(Duration::from_secs_f64(wireskein_view::events::EVERY));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_and_tokens() {
        assert!(host_ok("127.0.0.1:8080", 8080));
        assert!(host_ok("LOCALHOST:8080", 8080));
        assert!(!host_ok("127.0.0.1:8081", 8080));
        assert!(!host_ok("evil.example:8080", 8080));
        assert!(!host_ok("127.0.0.1", 8080));
        assert!(same("abc", "abc") && !same("abc", "abd") && !same("abc", "ab"));
        let t = token().unwrap();
        assert_eq!(t.len(), 64);
        assert_ne!(t, token().unwrap());
    }
}
