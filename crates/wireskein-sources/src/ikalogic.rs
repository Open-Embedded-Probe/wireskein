//! `ikalogic:[SERIAL][?at=HOST[:PORT]]` - an Ikalogic logic analyzer (SP209, SP259, SP1000G, the SQ series) through
//! ScanaStudio 6's server, by the protocol its maker publishes (the `scanastudio-proto` crate, MIT): JSON over a
//! WebSocket. The user runs ScanaStudio, or its `scanastudio-server`; nothing of the maker's is shipped or started
//! here. SERIAL is the device's (without it, the first one; a demo device by its name, as `se254`); the server is
//! looked for on this computer, port 4911, or at `at` (or `WIRESKEIN_SCANASTUDIO`).
//!
//! The server takes a capture into a workspace, which is made for it and closed afterwards, and gives each line as the
//! samples it changed at.

use crate::saleae::{trigger_at, write_bits};
use crate::sigrok::bits_of;
use crate::ws::{Broken, Message, Socket};
use serde_json::{Map, Value, json};
use std::time::{Duration, Instant};
use wireskein_capture::driver::{
    Caps, Ctl, Device, Driver, External, Found, Held, Hold, LineCap, MemoryCaps, Open, OptionCap, OptionKind, Progress,
    RateLimit, Stage, Thresholds,
};
use wireskein_capture::parts::{Chan, Data, Loss};
use wireskein_capture::{Acquired, Error, Keep, Mode, Request, Result, stream, talk};

pub const PORT: u16 = 4911;
pub const AT_ENV: &str = "WIRESKEIN_SCANASTUDIO";
/// The protocol's version read here (it changes only where the older would be misread).
const PROTOCOL: u64 = 11;
/// What a binary answer begins with.
const MAGIC: u32 = 0x5343_4136;
const ANSWER: Duration = Duration::from_secs(10);
/// Changes of a line asked for at a time.
const PAGE: u32 = if cfg!(test) { 1000 } else { 200_000 };
/// The most of its samples the server keeps before a trigger, of the whole.
const BEFORE: f64 = 0.9;
/// Lines longer than this are put in files, not in memory (samples).
const LONG: u64 = 1 << 28;
/// How long past what was asked a capture may take to be set up and read out of the device (one that changes its
/// clock loads itself anew: 18 s).
const LATE_S: f64 = 40.0;
/// The states of a capture that is not over.
const RUNS: [&str; 8] = [
    "preparing",
    "recovering",
    "switching_clock",
    "configuring",
    "purging",
    "pretrigger",
    "waiting_trigger",
    "sampling",
];

#[derive(Debug, Clone, Default)]
pub struct Ikalogic {
    /// where the server is, when no address says (None: the environment, or this computer)
    pub at: Option<String>,
}

/// `HOST`, `HOST:PORT`, `[::1]:PORT`.
fn place(s: &str) -> Result<(String, u16)> {
    let bad = || Error::Value(format!("ikalogic: {s:?} is no place of a server (HOST or HOST:PORT)"));
    let (host, port) = match s.rsplit_once(':') {
        Some((h, p)) if !h.contains(':') || h.ends_with(']') => (h, p.parse().ok().filter(|p| *p != 0)),
        _ => (s, Some(PORT)),
    };
    let host = host.trim_start_matches('[').trim_end_matches(']').to_string();
    if host.is_empty() {
        return Err(bad());
    }
    Ok((host, port.ok_or_else(bad)?))
}

fn parse_address(address: &str) -> Result<(Option<String>, Option<String>)> {
    let (id, how) = address.split_once('?').unwrap_or((address, ""));
    let mut at = None;
    for o in how.split('&').filter(|o| !o.is_empty()) {
        match o.split_once('=') {
            Some(("at", v)) => at = Some(place(v).map(|_| v.to_string())?),
            _ => {
                return Err(Error::Value(format!(
                    "ikalogic:{address}: {o} is not known (at=HOST:PORT: where ScanaStudio's server is)"
                )));
            }
        }
    }
    let id = id.trim();
    Ok(((!id.is_empty()).then(|| id.to_string()), at))
}

/// The name a line goes by here: the device's own (`CH1`, `CH B3`) without its spaces.
fn line_id(name: &str) -> String {
    name.split_whitespace().collect()
}

/// The connection to the server, with the messages nobody asked for as they come.
struct Server {
    s: Socket,
    at: String,
    id: u32,
    version: String,
}

fn text(v: &Value, key: &str) -> String {
    v[key].as_str().unwrap_or_default().to_string()
}

impl Server {
    fn connect(at: &(String, u16), wait: Duration) -> Result<Server> {
        let named = format!("{}:{}", at.0, at.1);
        let s = Socket::connect(&at.0, at.1, wait).map_err(|e| broken(&named, e))?;
        let mut me = Server {
            s,
            at: named,
            id: 0,
            version: String::new(),
        };
        // (it says first what it is)
        let hello = me.until("what it is", ANSWER, |v| v["type"] == "server_info")?;
        me.version = text(&hello, "version");
        match hello["protocol"].as_u64() {
            Some(PROTOCOL) => Ok(me),
            p => Err(Error::Runtime(format!(
                "ScanaStudio {} speaks version {} of its protocol, and WireSkein reads {PROTOCOL}: update the older one",
                me.version,
                p.map_or("none".into(), |p| p.to_string())
            ))),
        }
    }

    /// Its next message; None: none in `wait`.
    fn next(&mut self, wait: Duration) -> Result<Option<Message>> {
        self.s.next(wait).map_err(|e| broken(&self.at, e))
    }

    /// Its next message of text, one of its refusals of what was sent as `mine` as the error it is.
    fn event(&mut self, mine: u32, wait: Duration) -> Result<Option<Value>> {
        match self.next(wait)? {
            Some(Message::Text(t)) => {
                let v: Value = serde_json::from_str(&t)
                    .map_err(|e| Error::Protocol(format!("ScanaStudio: a message that is no JSON: {e}")))?;
                let to_me = v["id"].as_u64() == Some(mine as u64);
                match v["type"].as_str() {
                    Some("error") if to_me => Err(Error::Runtime(format!("ScanaStudio: {}", text(&v, "message")))),
                    Some("busy") if to_me => Err(Error::Runtime(format!("ScanaStudio: {}", text(&v, "reason")))),
                    _ => Ok(Some(v)),
                }
            }
            _ => Ok(None),
        }
    }

    /// The first message that is it.
    fn until(&mut self, what: &str, wait: Duration, is: impl Fn(&Value) -> bool) -> Result<Value> {
        let end = Instant::now() + wait;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(Error::Timeout(format!("ScanaStudio at {} did not say {what}", self.at)));
            }
            if let Some(v) = self.event(self.id, left)?
                && is(&v)
            {
                return Ok(v);
            }
        }
    }

    /// A command sent, with a number of its own.
    fn say(&mut self, kind: &str, mut of: Value) -> Result<()> {
        self.id += 1;
        of["type"] = json!(kind);
        of["id"] = json!(self.id);
        self.s.say(&of.to_string()).map_err(|e| broken(&self.at, e))
    }

    fn ask(&mut self, kind: &str, of: Value) -> Result<Value> {
        self.say(kind, of)?;
        let id = self.id;
        self.until(&format!("anything to {kind}"), ANSWER, |v| v["id"] == json!(id))
    }

    fn devices(&mut self) -> Result<Value> {
        self.ask("list_devices", json!({}))
    }

    /// The changes of line `k` from `from` on, as they come at a time: its level then, and the samples it changed at.
    fn changes(&mut self, k: usize, from: i64, to: i64) -> Result<Vec<(i64, u8)>> {
        self.say(
            "transitions",
            json!({"channel": k, "from": from, "to": to, "max": PAGE, "generator": false}),
        )?;
        let end = Instant::now() + 3 * ANSWER;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(Error::Timeout(format!("ScanaStudio did not send line {k}'s samples")));
            }
            let b = match self.next(left)? {
                Some(Message::Binary(b)) => b,
                Some(Message::Text(t)) => {
                    let v: Value = serde_json::from_str(&t).unwrap_or_default();
                    if v["type"] == "error" && v["id"] == json!(self.id) {
                        return Err(Error::Runtime(format!("ScanaStudio: {}", text(&v, "message"))));
                    }
                    continue;
                }
                None => continue,
            };
            let word = |at: usize| {
                b.get(at..at + 4)
                    .map(|w| u32::from_le_bytes(w.try_into().expect("4 bytes")))
            };
            if (word(0), word(4)) != (Some(MAGIC), Some(self.id)) {
                continue;
            }
            let of = b.get(12..).unwrap_or_default().as_chunks::<9>().0;
            if word(8).map(|n| n as usize) != Some(of.len()) {
                return Err(Error::Protocol(format!(
                    "ScanaStudio: line {k}'s samples came cut short"
                )));
            }
            let one = |r: &[u8; 9]| (i64::from_le_bytes(r[..8].try_into().expect("8 bytes")), r[8]);
            return Ok(of.iter().map(one).collect());
        }
    }

    /// Line `k` whole, of `n` samples: its first level and the samples it changes at.
    fn line(&mut self, k: usize, n: i64, ctl: &Ctl) -> Result<(u8, Vec<i64>)> {
        let (mut first, mut level, mut edges) = (None, 0, vec![]);
        let mut from = 0;
        while from < n {
            let page = self.changes(k, from, n)?;
            for &(at, l) in &page {
                // (each page begins with the level it finds)
                if first.is_none() {
                    (first, level) = (Some(l), l);
                } else if at >= from && at < n && l != level {
                    level = l;
                    edges.push(at);
                }
            }
            if ctl.stopped() {
                return Err(Error::Runtime(
                    "ScanaStudio: stopped while its samples were read".into(),
                ));
            }
            match page.last() {
                Some(l) if page.len() >= PAGE as usize && l.0 >= from => from = l.0 + 1,
                _ => break,
            }
        }
        let first = first.ok_or_else(|| Error::Protocol(format!("ScanaStudio holds nothing of line {k}")))?;
        Ok((first, edges))
    }
}

fn broken(at: &str, e: Broken) -> Error {
    match e {
        Broken::Unreachable(why) => Error::Connection(format!(
            "no ScanaStudio server at {at} ({why}): start ScanaStudio 6, or its scanastudio-server"
        )),
        Broken::Other(what) => Error::Protocol(format!("ScanaStudio's server at {at}: {what}")),
        Broken::Closed => Error::Connection(format!("ScanaStudio's server at {at} ended the connection")),
    }
}

/// A device as the server lists it.
#[derive(Debug, Clone)]
struct Seen {
    /// what a workspace is made on: `hw:SERIAL`, or a demo's name
    key: String,
    name: String,
    booting: bool,
}

fn seen(list: &Value, demo: bool) -> Vec<Seen> {
    let real = list["devices"].as_array().into_iter().flatten().map(|d| {
        let (what, model) = (text(d, "description"), text(d, "model"));
        Seen {
            key: {
                let serial = text(d, "serial");
                talk::secret(&serial);
                format!("hw:{serial}")
            },
            name: if what.is_empty() { model.to_uppercase() } else { what },
            booting: d["booting"] == true,
        }
    });
    let made = list["demo"].as_array().into_iter().flatten().filter_map(|k| k.as_str());
    let made = made.filter(|_| demo).map(|k| Seen {
        key: k.into(),
        name: format!("{} (demo)", k.to_uppercase()),
        booting: false,
    });
    real.chain(made).collect()
}

impl Seen {
    fn serial(&self) -> &str {
        self.key.strip_prefix("hw:").unwrap_or(&self.key)
    }
}

impl Ikalogic {
    fn place(&self, at: Option<&str>) -> Result<(String, u16)> {
        let env = || std::env::var(AT_ENV).ok().filter(|v| !v.is_empty());
        match at.map(str::to_string).or_else(|| self.at.clone()).or_else(env) {
            Some(s) => place(&s),
            None => Ok(("127.0.0.1".into(), PORT)),
        }
    }
}

impl Driver for Ikalogic {
    fn kind(&self) -> &'static str {
        "ikalogic"
    }
    fn about(&self) -> &'static str {
        "an Ikalogic SP209 / SP259 / SP1000G / SQ through ScanaStudio 6: ikalogic:, ikalogic:SERIAL, ikalogic:SERIAL?at=HOST:PORT"
    }
    fn list(&self) -> Result<Vec<Found>> {
        let at = self.place(None)?;
        let mut s = match Server::connect(&at, Duration::from_millis(300)) {
            Err(Error::Connection(_)) => return Ok(vec![]),
            got => got?,
        };
        let all = seen(&s.devices()?, false);
        Ok(all
            .into_iter()
            .map(|d| Found {
                source: match &self.at {
                    Some(a) => format!("ikalogic:{}?at={a}", d.serial()),
                    None => format!("ikalogic:{}", d.serial()),
                },
                label: format!("Ikalogic {} [{}]", d.name, d.serial()),
                facts: d.facts(),
            })
            .collect())
    }
    fn none(&self) -> Option<String> {
        let server = (self.place(None)).and_then(|at| Server::connect(&at, Duration::from_millis(300)).map(drop));
        let why = |e: Error| e.to_string().trim_start_matches("ikalogic: ").to_string();
        Some(server.map_or_else(why, |()| "no analyzer is connected to ScanaStudio".into()))
    }
    fn open(&self, address: &str, _how: &Open) -> Result<Box<dyn Device>> {
        let (id, at) = parse_address(address)?;
        let at = self.place(at.as_deref())?;
        let mut s = Server::connect(&at, Duration::from_secs(2))?;
        let all = seen(&s.devices()?, id.is_some());
        let one = match &id {
            Some(id) => all.iter().find(|d| d.serial().eq_ignore_ascii_case(id)),
            None => all.first(),
        };
        let Some(one) = one else {
            let real: Vec<&str> = all
                .iter()
                .filter(|d| d.key.starts_with("hw:"))
                .map(|d| d.serial())
                .collect();
            return Err(Error::NotFound(format!(
                "ikalogic:{address}: no such device at ScanaStudio's server ({}); it sees {}",
                s.at,
                if real.is_empty() {
                    "none".into()
                } else {
                    real.join(", ")
                }
            )));
        };
        let can = s.ask("device_capabilities", json!({"device": one.key}))?;
        if let Some(why) = can["error"].as_str() {
            return Err(Error::Runtime(format!("ScanaStudio: {why}")));
        }
        // (the names of its lines are a workspace's to say)
        let (space, hello) = s.workspace(&one.key)?;
        s.leave(space);
        let names = hello["channels"].as_array().into_iter().flatten();
        let lines: Vec<String> = names.map(|c| line_id(&text(c, "name"))).collect();
        if lines.is_empty() {
            return Err(Error::Protocol(format!("ScanaStudio names no lines of {}", one.name)));
        }
        Ok(Box::new(IkaDevice {
            at,
            version: s.version.clone(),
            seen: one.clone(),
            can,
            lines,
        }))
    }
}

impl Seen {
    fn facts(&self) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("driver".into(), json!("ikalogic"));
        m.insert("model".into(), json!(self.name));
        m.insert("serial".into(), json!(self.serial()));
        m
    }
}

impl Server {
    /// A workspace of our own on a device: its number, and what it says of itself.
    fn workspace(&mut self, key: &str) -> Result<(u64, Value)> {
        self.say("open_workspace", json!({"device": key}))?;
        let hello = self.until("that its workspace is open", 3 * ANSWER, |v| v["type"] == "hello")?;
        let id = hello["workspace_id"]
            .as_u64()
            .ok_or_else(|| Error::Protocol("ScanaStudio: a workspace without a number".into()))?;
        Ok((id, hello))
    }
    /// The workspace closed: what it held goes with it.
    fn leave(&mut self, id: u64) {
        let closed = |v: &Value| v["type"] == "workspace_closed" && v["workspace_id"] == json!(id);
        if self.say("close_workspace", json!({"workspace_id": id})).is_ok() {
            let _ = self.until("that its workspace is closed", Duration::from_secs(3), closed);
        }
    }
}

struct IkaDevice {
    at: (String, u16),
    version: String,
    seen: Seen,
    /// its capabilities, as the server gave them
    can: Value,
    /// its lines' ids, in its order
    lines: Vec<String>,
}

/// What came of a capture.
struct Took {
    rate: u64,
    n: u64,
    stopped: bool,
    /// the sample the server marked as the trigger's
    mark: Option<i64>,
}

/// The sample of the trigger's mark, of the marks a workspace has.
fn marked(v: &Value) -> Option<i64> {
    let mut all = v["markers"].as_array()?.iter();
    all.find(|m| m["trigger"] == true)?["sample"].as_i64()
}

impl IkaDevice {
    fn floats(&self, key: &str) -> Vec<f64> {
        // (its numbers are of 32 bits: as they were written)
        let round = |v: f64| (v * 1e4).round() / 1e4;
        let all = self.can[key].as_array().into_iter().flatten();
        all.filter_map(|v| v.as_f64()).map(round).collect()
    }
    /// Volts it can be set to: the least, the most, the step.
    fn range(&self, key: &str) -> Option<(f64, f64, f64)> {
        let of = |k: &str| self.can[key][k].as_f64().map(|v| (v * 1e4).round() / 1e4);
        Some((of("min")?, of("max")?, of("step")?))
    }
    fn thresholds(&self) -> Thresholds {
        if let Some((min, max, step)) = self.range("custom_threshold") {
            return Thresholds::Range { min, max, step };
        }
        // (a logic level's threshold is half of it)
        let levels = self.floats("logic_levels");
        if levels.is_empty() {
            Thresholds::Fixed
        } else {
            Thresholds::Steps(levels.iter().map(|v| v / 2.0).collect())
        }
    }
    fn index(&self, id: &str) -> Result<usize> {
        let at = self.lines.iter().position(|l| l == id);
        at.ok_or_else(|| Error::Value(format!("{id}: no such line on this device")))
    }

    fn order(&self, req: &Request) -> Result<Value> {
        let mut m = json!({"samples": req.samples, "sample_rate": req.rate_hz, "mode": "timing"});
        if let Some(v) = req.threshold_v {
            let steps = matches!(self.thresholds(), Thresholds::Steps(_));
            let groups = self.can["logic_level_groups"].as_array().map_or(1, |g| g.len().max(1));
            m["logic_levels"] = json!(vec![if steps { 2.0 * v } else { v }; groups]);
        }
        if let Some((name, kind)) = &req.trigger {
            let edge = if kind == "rise" { "rising" } else { "falling" };
            let before = req.pretrigger.unwrap_or(0) as f64 / req.samples.max(1) as f64;
            let a = if req.external() {
                if let Some(v) = req.trigger_volts {
                    m["ext_trig_threshold"] = json!(v);
                }
                json!({"kind": "ext", "edge": edge, "impedance": "100k"})
            } else {
                let id = req.channels.iter().find(|c| &c.0 == name).map(|c| c.1.as_str());
                json!({"kind": "edge", "channel": self.index(id.unwrap_or_default())?, "edge": edge})
            };
            m["trigger"] = json!({
                "trig_a": a,
                "trig_b": {"kind": "none"},
                "sequence": "a_or_b",
                "position": before,
                "mode": "single",
            });
        }
        Ok(m)
    }

    /// The capture started, and waited for until it is over.
    fn run(&self, s: &mut Server, req: &Request, ctl: &Ctl) -> Result<Took> {
        ctl.starting();
        s.say("start_capture", self.order(req)?)?;
        let mine = s.id;
        let t0 = Instant::now();
        let whole = req.samples as f64 / req.rate_hz.max(1) as f64;
        let (mut ran, mut stopped, mut rate, mut last) = (false, false, req.rate_hz, -1);
        // since when the trigger is waited for, and since when it was told to stop
        let (mut waits, mut told): (Option<Instant>, Option<Instant>) = (None, None);
        let mut late = false;
        let mut mark = None;
        loop {
            // (its own refusal of the start; one of the stop, sent once it had ended by itself, is none)
            if let Some(v) = s.event(mine, Duration::from_millis(50))? {
                match v["type"].as_str() {
                    Some("capture_refused") => {
                        return Err(Error::Value(format!("ScanaStudio: {}", text(&v, "reason"))));
                    }
                    Some("capture_config") => rate = v["sample_rate"].as_u64().filter(|r| *r > 0).unwrap_or(rate),
                    Some("annotations") => mark = marked(&v).or(mark),
                    Some("progress") => last = v["last_sample"].as_i64().unwrap_or(last),
                    Some("state") => {
                        last = v["last_sample"].as_i64().unwrap_or(-1);
                        let state = v["state"].as_str().unwrap_or_default();
                        waits = (state == "waiting_trigger").then(|| waits.unwrap_or_else(Instant::now));
                        if state == "error" {
                            let why = text(&v, "detail");
                            let why = if why.is_empty() {
                                "the device failed".into()
                            } else {
                                why
                            };
                            return Err(Error::Runtime(format!("ScanaStudio: {why}")));
                        }
                        if RUNS.contains(&state) {
                            ran = true;
                        } else if ran {
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let el = t0.elapsed().as_secs_f64();
            ctl.tell(&Progress {
                stage: Stage::Taking,
                elapsed_s: el,
                bytes: 0,
                of_bytes: None,
                backlog: 0,
                losses: 0,
            });
            if let Some(t) = told {
                if t.elapsed() > 2 * ANSWER {
                    return Err(Error::Timeout("ScanaStudio does not end its capture".into()));
                }
                continue;
            }
            stopped = ctl.stopped();
            let no_trigger = waits.is_some_and(|t| t.elapsed().as_secs_f64() > req.timeout_s);
            let wait = if req.trigger.is_some() { req.timeout_s } else { 0.0 };
            late = no_trigger || el > 1.5 * whole + wait + LATE_S;
            if stopped || late {
                s.say("stop_capture", json!({}))?;
                told = Some(Instant::now());
                if no_trigger {
                    return Err(Error::Timeout(format!(
                        "ScanaStudio: no trigger came in {} s (--timeout)",
                        req.timeout_s
                    )));
                }
            }
        }
        if late && !stopped {
            return Err(Error::Timeout(
                "ScanaStudio: the capture did not end in its time".into(),
            ));
        }
        if last < 0 {
            return Err(Error::Runtime(if stopped {
                "ScanaStudio: stopped before anything was taken".into()
            } else {
                "ScanaStudio: the capture ended with no samples".into()
            }));
        }
        // (no line shows an edge of the external input: where it was is the server's to say, now or in a moment)
        let end = Instant::now() + Duration::from_millis(500);
        while req.external() && mark.is_none() && Instant::now() < end {
            if let Some(v) = s.event(mine, Duration::from_millis(50))?
                && v["type"] == "annotations"
            {
                mark = marked(&v);
            }
        }
        Ok(Took {
            rate,
            n: last as u64 + 1,
            stopped,
            mark,
        })
    }

    fn read(&self, s: &mut Server, req: &Request, ctl: &Ctl, took: &Took) -> Result<Acquired> {
        let n = took.n.min(req.samples);
        let base = std::env::temp_dir();
        let dir = (n > LONG)
            .then(|| stream::temp_dir(&base, ".wireskein-ikalogic-"))
            .transpose()?;
        let got = self.lines(s, req, ctl, n, dir.as_deref());
        let (channels, trigger) = match got {
            Ok(g) => g,
            Err(e) => {
                if let Some(d) = &dir {
                    let _ = std::fs::remove_dir_all(d);
                }
                return Err(e);
            }
        };
        let mut lost = vec![];
        if n < req.samples && !(took.stopped && req.fill) {
            let why = if took.stopped { " (stopped)" } else { "" };
            let what = format!("ScanaStudio gave {n} of the {} samples asked for{why}", req.samples);
            lost.push(Loss::new(0, what, true));
        }
        let mut meta = Map::new();
        let pc: Map<String, Value> = req.channels.iter().map(|(n, id)| (n.clone(), json!(id))).collect();
        meta.insert("probe_channels".into(), Value::Object(pc));
        let trigger = if req.external() {
            Some(took.mark.unwrap_or(req.pretrigger.unwrap_or(0) as i64))
        } else {
            trigger
        };
        if let Some(t) = trigger.filter(|t| (0..n as i64).contains(t)) {
            meta.insert("trigger_tick".into(), json!(t));
        }
        let mut probe = self.facts();
        if let Some(v) = req.threshold_v {
            probe.insert("threshold_v".into(), json!(v));
        }
        meta.insert("probe".into(), Value::Object(probe));
        Ok(Acquired {
            tick_hz: (took.rate, 1),
            channels,
            meta,
            parts: None,
            lost,
            layout: "timeline".into(),
            temp_dir: dir,
            samples: Some(n),
        })
    }

    /// The lines asked for, of `n` samples each, in `dir` where they are long; and where the trigger was.
    fn lines(
        &self,
        s: &mut Server,
        req: &Request,
        ctl: &Ctl,
        n: u64,
        dir: Option<&std::path::Path>,
    ) -> Result<(Vec<Chan>, Option<i64>)> {
        let t0 = Instant::now();
        let (mut channels, mut trigger) = (vec![], None);
        for (name, id) in &req.channels {
            let k = self.index(id)?;
            let (first, edges) = s.line(k, n as i64, ctl)?;
            if let Some((line, kind)) = &req.trigger
                && line == name
            {
                trigger = trigger_at(first, &edges, kind == "rise", n, req.pretrigger.unwrap_or(0));
            }
            let data = match dir {
                Some(d) => {
                    let p = d.join(id);
                    write_bits(first, &edges, n, &p).map_err(|e| Error::Io(format!("{}: {e}", p.display())))?;
                    Data::File(p)
                }
                None => Data::Mem(bits_of(first, &edges, n)),
            };
            channels.push(Chan::Bits {
                name: name.clone(),
                data,
                n,
                step: 1,
                pin: k as u16,
            });
            ctl.tell(&Progress {
                stage: Stage::Reading,
                elapsed_s: t0.elapsed().as_secs_f64(),
                bytes: 0,
                of_bytes: None,
                backlog: 0,
                losses: 0,
            });
        }
        Ok((channels, trigger))
    }
}

impl Device for IkaDevice {
    fn facts(&self) -> Map<String, Value> {
        let mut m = self.seen.facts();
        m.insert("server".into(), json!(self.version));
        m
    }
    fn hold(&self) -> Hold {
        Hold::Lock {
            what: "the device, which ScanaStudio's server holds while it captures".into(),
        }
    }
    fn caps(&mut self) -> Result<Caps> {
        let whole = |key: &str| {
            self.can[key]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|v| v.as_u64())
        };
        let mut rates: Vec<u64> = whole("sample_rates").filter(|r| *r > 0).collect();
        rates.sort_unstable();
        let most = whole("sample_depths").max().unwrap_or(0);
        let (Some(&max_hz), true) = (rates.last(), most > 0) else {
            return Err(Error::Protocol("ScanaStudio does not say what the device takes".into()));
        };
        let lines = self.lines.len();
        let held = |trigger| Held {
            mode: Mode::OneShot,
            trigger,
            lines,
            max_hz,
            samples: most,
            seconds: None,
        };
        Ok(Caps {
            lines: self
                .lines
                .iter()
                .map(|id| LineCap {
                    id: id.clone(),
                    analog: false,
                })
                .collect(),
            memory: Some(MemoryCaps {
                limits: vec![RateLimit { lines, max_hz }],
                min_hz: rates[0],
                held: vec![held(false), held(true)],
                pretrigger: true,
                ..MemoryCaps::default()
            }),
            rates,
            modes: vec![Mode::OneShot],
            triggers: vec!["rise".into(), "fall".into()],
            external: (self.can["can_ext_trig_in"] == true).then(|| External {
                volts: self.range("ext_trig_threshold").map(|r| (r.0, r.1)),
            }),
            thresholds: self.thresholds(),
            options: vec![OptionCap::new(
                "timeout_s",
                "Trigger timeout",
                OptionKind::Float {
                    min: 0.01,
                    max: 86_400.0,
                },
                json!(10.0),
                "s",
                "How long the trigger is waited for before the capture fails.",
            )],
            ..Caps::default()
        })
    }
    fn capture(&mut self, req: &Request, ctl: &Ctl) -> Result<Acquired> {
        self.caps()?.check(req)?;
        if req.keep != Keep::All {
            return Err(Error::Value(
                "ikalogic: no tally of losses: its samples come once it has ended".into(),
            ));
        }
        let before = req.pretrigger.unwrap_or(0);
        if before as f64 > req.samples as f64 * BEFORE {
            return Err(Error::Value(format!(
                "--pretrigger {before}: ScanaStudio keeps nine tenths of a capture before its trigger at most"
            )));
        }
        let mut s = Server::connect(&self.at, Duration::from_secs(2))?;
        if self.seen.booting {
            let now = seen(&s.devices()?, false);
            self.seen.booting = now.iter().any(|d| d.key == self.seen.key && d.booting);
            if self.seen.booting {
                return Err(Error::Runtime(
                    "the device is still starting: try again in some seconds".into(),
                ));
            }
        }
        let (space, _) = s.workspace(&self.seen.key)?;
        let got = self.run(&mut s, req, ctl).and_then(|t| self.read(&mut s, req, ctl, &t));
        s.leave(space);
        got
    }
    fn close(self: Box<Self>) -> Result<()> {
        Ok(())
    }
}

#[cfg(test)]
#[path = "ikalogic_tests.rs"]
mod tests;
