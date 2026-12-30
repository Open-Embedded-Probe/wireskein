//! `saleae:[ID][?port=N&SETTING=VALUE]` - a Saleae logic analyzer or Logic MSO through the vendor's own automation server, by its published
//! gRPC interface: the one Logic 2 runs when its automation is turned on, or `logic_automation_server` (the user
//! installs either; nothing of the vendor's is shipped, started or read here). ID is the device's serial (without it,
//! the first real device); the server is looked for on this computer, port 10430 or `port` (or
//! `WIRESKEIN_SALEAE_PORT`); a SETTING is one of the device's own (`buffer_mb`, an MSO's `range_v`, ...).
//!
//! The server takes a capture into its own memory and writes it out as Logic 2's binary export (a file a line), which
//! `wireskein_io::waves` reads: so the server must run where this does. A stream is a capture of a set time, or one
//! that runs until it is stopped, of which the server drops the oldest when its buffer is full.

mod mso;

use crate::grpc::{Client, Fault, Message, field, fields};
use crate::sigrok::{ANALOG_ZERO, bits_of};
use serde_json::{Map, Value, json};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use wireskein_capture::driver::{
    Caps, Ctl, Device, Driver, Found, Hold, LineCap, Open, OptionCap, OptionKind, Progress, RateLimit, Stage,
    StreamCaps, Thresholds,
};
use wireskein_capture::parts::{AnalogChan, Chan, Data, Loss};
use wireskein_capture::ratio::Ratio;
use wireskein_capture::{Acquired, Error, Keep, Mode, Request, Result, stream, talk};
use wireskein_io::waves::{self, Of, Wave};

/// The port Logic 2's automation listens on unless told another.
pub const PORT: u16 = 10430;
pub const PORT_ENV: &str = "WIRESKEIN_SALEAE_PORT";
const SERVICE: &str = "/saleae.automation.Manager/";
/// how much longer than it should a capture is waited for, seconds: one with a trigger, any other
const LATE_S: (f64, f64) = (1.0, 10.0);
/// what a set-time capture is made longer by, so that the samples asked for are all there: a part of it, and seconds
const MORE: (f64, f64) = (0.01, 0.001);
/// what a sample's changes are counted to take in memory while a line is read back, bytes (as sigrok's)
const HELD_BYTES: f64 = 4.0;
/// samples of a line put together at a time (a whole number of bytes)
const AT_ONCE: u64 = 1 << 26;

/// A model: the server's number of it, its name, its logic and analog lines, how fast it goes with so many logic
/// lines on, whether its threshold is set.
struct Model {
    kind: u64,
    name: &'static str,
    logic: usize,
    analog: usize,
    limits: &'static [(usize, u64)],
    threshold: bool,
}

/// The models, from the published interface's list. The rates are the vendor's published ones; where it says none
/// for so many lines the next one up stands, and the server refuses what it does not take, naming what it does.
const MODELS: [Model; 7] = [
    model(1, "Logic", 8, 0, &[(8, 24_000_000)], false),
    model(2, "Logic 4", 4, 1, &[(4, 12_000_000)], false),
    model(
        3,
        "Logic 8",
        8,
        8,
        &[(3, 100_000_000), (6, 50_000_000), (8, 40_000_000)],
        false,
    ),
    model(
        4,
        "Logic16",
        16,
        0,
        &[(3, 100_000_000), (6, 50_000_000), (9, 32_000_000), (16, 16_000_000)],
        false,
    ),
    model(5, "Logic Pro 8", 8, 8, &[(4, 500_000_000), (8, 250_000_000)], true),
    model(
        6,
        "Logic Pro 16",
        16,
        16,
        &[(4, 500_000_000), (12, 250_000_000), (16, 125_000_000)],
        true,
    ),
    model(MSO, "Logic MSO", 4, 4, &[(24, 1_600_000_000)], true),
];

/// The server's number of the one that is an oscilloscope, whose captures are set another way (`mso`).
const MSO: u64 = 7;

const fn model(
    kind: u64,
    name: &'static str,
    logic: usize,
    analog: usize,
    limits: &'static [(usize, u64)],
    threshold: bool,
) -> Model {
    Model {
        kind,
        name,
        logic,
        analog,
        limits,
        threshold,
    }
}

/// The thresholds a Pro sets, in volts, and the logic voltage the server calls each by (its threshold is half way).
const THRESHOLDS: [(f64, f64); 3] = [(0.6, 1.2), (0.9, 1.8), (1.65, 3.3)];

/// The devices of Saleae's server.
#[derive(Debug, Clone, Default)]
pub struct Saleae {
    /// the port it is looked for at (None: `PORT_ENV`, else `PORT`)
    pub port: Option<u16>,
}

/// An address's parts: the device's serial (None: the first real one), the server's port and the settings after it,
/// which the device itself is to know.
type Address = (Option<String>, Option<u16>, Map<String, Value>);

fn parse_address(address: &str) -> Result<Address> {
    let (id, how) = address.split_once('?').unwrap_or((address, ""));
    let (mut port, mut set) = (None, Map::new());
    for (k, v) in how
        .split('&')
        .filter(|x| !x.is_empty())
        .map(|x| x.split_once('=').unwrap_or((x, "")))
    {
        if k == "port" {
            let n = v
                .parse()
                .map_err(|_| Error::Value(format!("saleae:{address}: {k}={v} is no port")))?;
            port = Some(n);
        } else {
            set.insert(k.into(), serde_json::from_str(v).unwrap_or_else(|_| json!(v)));
        }
    }
    Ok((Some(id.trim().to_string()).filter(|s| !s.is_empty()), port, set))
}

/// How long a capture of `s` seconds is asked for.
fn longer(s: f64) -> f64 {
    s * (1.0 + MORE.0) + MORE.1
}

fn runtime() -> Result<tokio::runtime::Runtime> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|e| Error::Io(e.to_string()))
}

/// A fault as an error: the server's own words without the number it puts before them.
fn error(port: u16, f: Fault) -> Error {
    match f {
        Fault::Absent => Error::Connection(format!(
            "no Saleae server on this computer (port {port}): start Logic 2 and turn on its automation server at the \
             bottom of its preferences, or run logic_automation_server"
        )),
        Fault::Link(e) => Error::Connection(format!("the Saleae server (port {port}): {e}")),
        Fault::Status(code, words) => {
            let words = match words.split_once(':') {
                Some((n, rest)) if n.trim().parse::<u32>().is_ok() => rest.trim(),
                _ => words.trim(),
            };
            Error::Runtime(if words.is_empty() {
                format!("Saleae: refused with status {code}")
            } else {
                format!("Saleae: {words}")
            })
        }
    }
}

struct Server {
    client: Client,
    port: u16,
}

/// How long a call that should answer at once is waited for.
const ANSWER: Duration = Duration::from_secs(10);

impl Server {
    async fn connect(port: u16, wait: Duration) -> Result<Server> {
        let at = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let client = Client::connect(at, wait).await.map_err(|f| error(port, f))?;
        Ok(Server { client, port })
    }
    async fn ask(&self, method: &str, m: Message) -> Result<Vec<u8>> {
        let path = format!("{SERVICE}{method}");
        self.client.call(&path, m.0).await.map_err(|f| error(self.port, f))
    }
    async fn soon(&self, method: &str, m: Message, wait: Duration) -> Result<Vec<u8>> {
        match tokio::time::timeout(wait, self.ask(method, m)).await {
            Ok(got) => got,
            Err(_) => Err(Error::Timeout(format!(
                "the Saleae server (port {}): no answer to {method} in {} s",
                self.port,
                wait.as_secs()
            ))),
        }
    }
    /// The devices it sees, those it only simulates among them when `simulated`.
    async fn devices(&self, simulated: bool) -> Result<Vec<Seen>> {
        let m = Message::default().int(1, simulated as u64);
        let got = self.soon("GetDevices", m, ANSWER).await?;
        Ok(fields(&got)
            .iter()
            .filter(|f| f.0 == 1)
            .filter_map(|f| Seen::of(f.1.bytes()))
            .collect())
    }
    /// Its version (none: it does not say).
    async fn version(&self) -> Option<String> {
        let got = self.soon("GetAppInfo", Message::default(), ANSWER).await.ok()?;
        let v = field(field(&got, 1)?.bytes(), 2)?.text();
        Some(v).filter(|v| !v.is_empty())
    }
}

/// A device as the server tells it.
#[derive(Clone)]
struct Seen {
    id: String,
    model: &'static Model,
    simulated: bool,
    /// the logic probes on an MSO's ports: (port, the server's number of its kind)
    probes: Vec<(u32, u64)>,
}

impl Seen {
    /// (None: a model of a kind this does not know)
    fn of(b: &[u8]) -> Option<Seen> {
        let kind = field(b, 2).map_or(0, |f| f.int());
        talk::secret(&field(b, 1)?.text());
        Some(Seen {
            id: field(b, 1)?.text(),
            model: MODELS.iter().find(|m| m.kind == kind)?,
            simulated: field(b, 3).is_some_and(|f| f.int() != 0),
            probes: if kind == MSO { mso::probes(b) } else { vec![] },
        })
    }
    fn mso(&self) -> bool {
        self.model.kind == MSO
    }
    fn lines(&self) -> Vec<LineCap> {
        if self.mso() {
            return mso::lines(&self.probes);
        }
        let line = |analog| move |id| LineCap { id, analog };
        ids("D", self.model.logic)
            .map(line(false))
            .chain(ids("A", self.model.analog).map(line(true)))
            .collect()
    }
    fn facts(&self) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("driver".into(), json!("saleae"));
        m.insert("model".into(), json!(format!("Saleae {}", self.model.name)));
        m.insert("serial".into(), json!(self.id));
        if self.simulated {
            m.insert("simulated".into(), json!(true));
        }
        m
    }
}

impl Saleae {
    fn port(&self) -> u16 {
        let env = || std::env::var(PORT_ENV).ok()?.trim().parse().ok();
        self.port.or_else(env).unwrap_or(PORT)
    }
}

impl Driver for Saleae {
    fn kind(&self) -> &'static str {
        "saleae"
    }
    fn about(&self) -> &'static str {
        "a Saleae Logic 8 / Pro 8 / Pro 16 / Logic MSO through its automation server: saleae:, saleae:SERIAL, saleae:SERIAL?port=N"
    }
    fn list(&self) -> Result<Vec<Found>> {
        let port = self.port();
        runtime()?.block_on(async {
            // (a port of this computer answers at once or not at all)
            let s = match Server::connect(port, Duration::from_millis(300)).await {
                Err(Error::Connection(_)) => return Ok(vec![]),
                got => got?,
            };
            let seen = s.devices(false).await?;
            Ok(seen
                .into_iter()
                .map(|d| {
                    let mut facts = d.facts();
                    facts.insert("channels".into(), json!(d.lines().iter().filter(|l| !l.analog).count()));
                    facts.insert("max_rate_hz".into(), json!(d.model.limits[0].1));
                    Found {
                        source: match self.port {
                            Some(p) => format!("saleae:{}?port={p}", d.id),
                            None => format!("saleae:{}", d.id),
                        },
                        label: format!("Saleae {} [{}]", d.model.name, d.id),
                        facts,
                    }
                })
                .collect())
        })
    }
    fn none(&self) -> Option<String> {
        let server = runtime().and_then(|r| {
            r.block_on(Server::connect(self.port(), Duration::from_millis(300)))
                .map(drop)
        });
        let why = |e: Error| e.to_string().trim_start_matches("saleae: ").to_string();
        Some(server.map_or_else(why, |()| "no analyzer is connected to Logic 2".into()))
    }
    fn open(&self, address: &str, _how: &Open) -> Result<Box<dyn Device>> {
        let (id, port, set) = parse_address(address)?;
        let port = port.unwrap_or_else(|| self.port());
        runtime()?.block_on(async {
            let s = Server::connect(port, Duration::from_secs(2)).await?;
            let mut seen = s.devices(id.is_some()).await?;
            let at = match &id {
                Some(id) => seen.iter().position(|d| d.id.eq_ignore_ascii_case(id)),
                None => (!seen.is_empty()).then_some(0),
            };
            let Some(at) = at else {
                let real: Vec<&str> = seen.iter().filter(|d| !d.simulated).map(|d| d.id.as_str()).collect();
                return Err(Error::NotFound(format!(
                    "saleae:{address}: no such device on the Saleae server (port {port}); it sees {}",
                    if real.is_empty() {
                        "none".into()
                    } else {
                        real.join(", ")
                    }
                )));
            };
            let mut d = SaleaeDevice {
                port,
                seen: seen.swap_remove(at),
                version: s.version().await,
                set: Map::new(),
            };
            let known = d.caps()?.options;
            for (k, v) in &set {
                let bad = |why| Error::Value(format!("saleae:{address}: {k}: {why}"));
                let of = known.iter().find(|o| &o.key == k);
                let of = of.ok_or_else(|| {
                    let all: Vec<&str> = known.iter().map(|o| o.key.as_str()).collect();
                    bad(format!("not a setting of this device (port, {})", all.join(", ")))
                })?;
                of.check(v).map_err(bad)?;
            }
            d.set = set;
            Ok(Box::new(d) as Box<dyn Device>)
        })
    }
}

struct SaleaeDevice {
    port: u16,
    seen: Seen,
    version: Option<String>,
    /// the settings its address gives
    set: Map<String, Value>,
}

fn ids(prefix: &str, n: usize) -> impl Iterator<Item = String> + '_ {
    (0..n).map(move |k| format!("{prefix}{k}"))
}

/// A line's number (`D3`, `A3`: 3).
fn index(id: &str) -> Result<u32> {
    let n = id.get(1..).and_then(|n| n.parse().ok());
    n.ok_or_else(|| Error::Value(format!("{id}: no such line on this device")))
}

impl Device for SaleaeDevice {
    fn facts(&self) -> Map<String, Value> {
        let mut m = self.seen.facts();
        if let Some(v) = &self.version {
            m.insert("server".into(), json!(v));
        }
        m
    }
    fn hold(&self) -> Hold {
        Hold::Lock {
            what: "the device, which Saleae's server holds while it captures".into(),
        }
    }
    fn caps(&mut self) -> Result<Caps> {
        let m = self.seen.model;
        let mut options = vec![
            OptionCap::new(
                "timeout_s",
                "Trigger timeout",
                OptionKind::Float {
                    min: 0.01,
                    max: 86_400.0,
                },
                json!(10.0),
                "s",
                "How long the trigger is waited for before the capture fails.",
            ),
            OptionCap::new(
                "glitch_filter_ns",
                "Glitch filter",
                OptionKind::Int {
                    min: 1,
                    max: u32::MAX as i64,
                },
                Value::Null,
                "ns",
                "Pulses shorter than this are taken out of the logic lines by Saleae's software (none: no filter).",
            ),
            OptionCap::new(
                "buffer_mb",
                "Buffer",
                OptionKind::Int { min: 1, max: 1 << 20 },
                Value::Null,
                "MB",
                "The memory Saleae's software may use for a capture (none: its own choice). A capture that fills it \
                 ends there; one that runs until stopped loses its beginning.",
            ),
        ];
        if m.analog > 0 {
            options.push(OptionCap::new(
                "analog_rate_hz",
                "Analog rate",
                OptionKind::Int {
                    min: 1,
                    max: if self.seen.mso() { 1_600_000_000 } else { 50_000_000 },
                },
                Value::Null,
                "Hz",
                "Samples a second of the analog lines (none: the logic rate).",
            ));
        }
        if self.seen.mso() {
            options.extend(mso::options());
        }
        for o in &mut options {
            if let Some(v) = self.set.get(&o.key) {
                o.default = v.clone();
            }
        }
        Ok(Caps {
            lines: self.seen.lines(),
            stream: Some(StreamCaps {
                limits: m
                    .limits
                    .iter()
                    .map(|&(lines, max_hz)| RateLimit { lines, max_hz })
                    .collect(),
                pretrigger: true,
                ..StreamCaps::default()
            }),
            modes: vec![Mode::OneShot, Mode::Stream],
            triggers: vec!["rise".into(), "fall".into()],
            thresholds: if self.seen.mso() {
                mso::THRESHOLDS
            } else if m.threshold {
                Thresholds::Steps(THRESHOLDS.iter().map(|t| t.0).collect())
            } else {
                Thresholds::Fixed
            },
            options,
            ..Caps::default()
        })
    }
    fn capture(&mut self, req: &Request, ctl: &Ctl) -> Result<Acquired> {
        // (what the request sets itself goes before what the address does)
        let mut own = req.clone();
        for (k, v) in &self.set {
            if req.option_value(k).is_none() {
                own.set_option(k, v)?;
            }
        }
        let req = &own;
        self.caps()?.check(req)?;
        if req.soft_trigger.is_some() || req.keep != Keep::All {
            return Err(Error::Value(
                "saleae: its samples come once it has ended, so no software trigger and no tally of losses".into(),
            ));
        }
        let volts = |t: &(String, String)| req.analog.iter().any(|a| a.0 == t.0);
        if !self.seen.mso() && req.trigger.as_ref().is_some_and(volts) {
            return Err(Error::Value("saleae: this device's trigger is on a logic line".into()));
        }
        if req.trigger.is_some() && req.mode == Mode::Stream {
            return Err(Error::Value("saleae: a trigger is for a one-shot".into()));
        }
        let base = match (&req.spool_dir, req.mode) {
            (Some(d), Mode::Stream) => d.clone(),
            _ => std::env::temp_dir(),
        };
        // (the server writes into it: a path it reads as this does)
        let base = std::path::absolute(&base).map_err(|e| Error::Io(format!("{}: {e}", base.display())))?;
        let dir = stream::temp_dir(&base, ".wireskein-saleae-")?;
        let got = runtime()?.block_on(self.take(req, ctl, &dir));
        if !got.as_ref().is_ok_and(|g| g.temp_dir.is_some()) {
            let _ = std::fs::remove_dir_all(&dir);
        }
        got
    }
    fn close(self: Box<Self>) -> Result<()> {
        Ok(())
    }
}

/// How a capture ended.
#[derive(Default)]
struct End {
    /// by the caller
    stopped: bool,
    /// its trigger did not come in time
    timed_out: bool,
    /// the server's reason
    why: Option<Error>,
    /// how long it ran, seconds
    ran: f64,
}

/// The seconds a request asks for (None: until stopped).
fn asked(req: &Request) -> Option<f64> {
    match req.mode {
        Mode::Stream => req.duration(),
        _ => Some(req.samples as f64 / req.rate_hz.max(1) as f64),
    }
}

/// The lines of a request as the server's `LogicChannels`.
fn lines(req: &Request) -> Result<Message> {
    let logic: Vec<u32> = req.channels.iter().map(|c| index(&c.1)).collect::<Result<_>>()?;
    let analog: Vec<u32> = req.analog.iter().map(|c| index(&c.1)).collect::<Result<_>>()?;
    Ok(Message::default().ints(1, &logic).ints(2, &analog))
}

/// The analog lines' rate.
fn analog_rate(req: &Request) -> u64 {
    req.analog_rate_hz.unwrap_or(req.rate_hz)
}

/// The published `StartCaptureRequest` of a request.
fn start(seen: &Seen, req: &Request) -> Result<Message> {
    if seen.mso() {
        return mso::start(seen, req);
    }
    let mut set = Message::default().bytes(1, &lines(req)?.0);
    if !req.channels.is_empty() {
        set = set.int(2, req.rate_hz);
    }
    if !req.analog.is_empty() {
        set = set.int(3, analog_rate(req));
    }
    if let Some(v) = req.threshold_v {
        let of = THRESHOLDS.iter().find(|t| (t.0 - v).abs() < 1e-9);
        set = set.double(4, of.map_or(0.0, |t| t.1));
    }
    if let Some(ns) = req.glitch_filter_ns {
        for (_, id) in &req.channels {
            let one = Message::default().int(1, index(id)? as u64).double(2, ns as f64 * 1e-9);
            set = set.bytes(5, &one.0);
        }
    }
    let buffer = req.options.get("buffer_mb").and_then(|v| v.as_u64()).unwrap_or(0);
    let how = Message::default().int(1, buffer);
    let how = match (&req.trigger, asked(req)) {
        (Some((name, kind)), Some(s)) => {
            let id = req.channels.iter().find(|c| &c.0 == name).map(|c| c.1.as_str());
            let before = req.pretrigger.unwrap_or(0).min(req.samples) as f64 / req.rate_hz.max(1) as f64;
            let t = Message::default()
                .int(1, if kind == "rise" { 1 } else { 2 })
                .double(2, s - before)
                .double(3, s)
                .int(4, index(id.unwrap_or_default())? as u64);
            how.bytes(4, &t.0)
        }
        (None, Some(s)) => how.bytes(3, &Message::default().double(1, longer(s)).0),
        (_, None) => how.bytes(2, &[]),
    };
    Ok(Message::default().text(1, &seen.id).bytes(2, &set.0).bytes(3, &how.0))
}

impl SaleaeDevice {
    async fn take(&self, req: &Request, ctl: &Ctl, dir: &Path) -> Result<Acquired> {
        let s = Server::connect(self.port, Duration::from_secs(2)).await?;
        ctl.starting();
        let started = s
            .soon("StartCapture", start(&self.seen, req)?, Duration::from_secs(60))
            .await?;
        let id = field(&started, 1)
            .and_then(|i| field(i.bytes(), 1))
            .map_or(0, |i| i.int());
        let id = || Message::default().int(1, id);
        let end = self.wait(&s, id(), req, ctl).await;
        let got = if end.timed_out && req.trigger.is_some() {
            Err(Error::Timeout(format!(
                "Saleae: no trigger came in {} s (--timeout)",
                req.timeout_s
            )))
        } else {
            self.export(&s, id(), req, ctl, dir, &end).await
        };
        // (its memory let go, whatever came of it)
        let _ = s.soon("CloseCapture", id(), ANSWER).await;
        match (got, end.why) {
            // what it said when it broke off is the reason, not that nothing could be written out then
            (Err(_), Some(why)) => Err(why),
            (Err(_), None) if end.stopped => Err(Error::Runtime("Saleae: stopped before anything was taken".into())),
            (Err(e), None) => Err(e),
            (Ok(()), why) => self.read(req, ctl, dir, End { why, ..end }),
        }
    }

    /// The capture `id` as it runs, until it ends or is ended.
    async fn wait(&self, s: &Server, id: Message, req: &Request, ctl: &Ctl) -> End {
        let t0 = Instant::now();
        let whole = asked(req);
        // the longest it may take: what was asked, the wait for its trigger, a margin
        let more = match req.trigger {
            Some(_) => req.timeout_s + LATE_S.0,
            None => LATE_S.1,
        };
        let limit = whole.map(|w| w * (1.0 + MORE.0) + more);
        let mut end = End::default();
        let mut waiting = std::pin::pin!(s.ask("WaitCapture", id.clone()));
        loop {
            let tick = Duration::from_millis(50);
            if whole.is_some() {
                if let Ok(got) = tokio::time::timeout(tick, &mut waiting).await {
                    end.why = got.err();
                    end.ran = t0.elapsed().as_secs_f64();
                    return end;
                }
            } else {
                tokio::time::sleep(tick).await;
            }
            let el = t0.elapsed().as_secs_f64();
            if let Some(r) = ctl.room() {
                let lines = if req.channels.is_empty() { 0.0 } else { HELD_BYTES };
                let analog = analog_rate(req) as f64 * 4.0 * req.analog.len() as f64;
                r.holds((el * (req.rate_hz as f64 * lines + analog)) as u64);
            }
            ctl.tell(&Progress {
                stage: Stage::Taking,
                elapsed_s: el,
                bytes: 0,
                of_bytes: None,
                backlog: 0,
                losses: 0,
            });
            end.stopped = ctl.stopped();
            end.timed_out = !end.stopped && limit.is_some_and(|l| el > l);
            if end.stopped || end.timed_out {
                end.ran = el;
                end.why = s.soon("StopCapture", id, Duration::from_secs(30)).await.err();
                return end;
            }
        }
    }

    /// The capture written out by the server, a file a line, into `dir`.
    async fn export(&self, s: &Server, id: Message, req: &Request, ctl: &Ctl, dir: &Path, end: &End) -> Result<()> {
        if !self.seen.mso() {
            let m = id.text(2, text(dir)?).bytes(3, &lines(req)?.0).int(4, 1);
            return self.written(s, m, ctl, end).await;
        }
        // how an MSO's files are named is not published: a line at a time, each into a directory of its own
        let logic = req.channels.iter().map(|c| ("digital", &c.1));
        for (k, (kind, line)) in logic.chain(req.analog.iter().map(|a| ("analog", &a.1))).enumerate() {
            let own = dir.join(format!("line{k}"));
            let io = |e: std::io::Error| Error::Io(format!("{}: {e}", own.display()));
            std::fs::create_dir(&own).map_err(io)?;
            let m = id
                .clone()
                .text(2, text(&own)?)
                .bytes(5, &mso::channels(line)?.0)
                .int(4, 1);
            self.written(s, m, ctl, end).await?;
            let all = std::fs::read_dir(&own).map_err(io)?;
            let mut got: Vec<PathBuf> = all.filter_map(|f| f.ok().map(|f| f.path())).collect();
            got.retain(|p| p.extension().is_some_and(|e| e == "bin"));
            let [one] = &got[..] else {
                let n = got.len();
                return Err(Error::Protocol(format!(
                    "Saleae: {n} files written for line {line}, one expected"
                )));
            };
            std::fs::rename(one, path(dir, kind, line)).map_err(io)?;
            let _ = std::fs::remove_dir_all(&own);
        }
        Ok(())
    }

    /// An export asked of the server, until it is done.
    async fn written(&self, s: &Server, m: Message, ctl: &Ctl, end: &End) -> Result<()> {
        let mut writing = std::pin::pin!(s.ask("ExportRawDataBinary", m));
        let t0 = Instant::now();
        let limit = 120.0 + 10.0 * end.ran;
        loop {
            if let Ok(got) = tokio::time::timeout(Duration::from_millis(100), &mut writing).await {
                return got.map(|_| ());
            }
            let el = t0.elapsed().as_secs_f64();
            if el > limit {
                return Err(Error::Timeout(format!(
                    "Saleae: its capture was not written out in {limit:.0} s"
                )));
            }
            ctl.tell(&Progress {
                stage: Stage::Reading,
                elapsed_s: end.ran + el,
                bytes: 0,
                of_bytes: None,
                backlog: 0,
                losses: 0,
            });
        }
    }

    /// What the server wrote, as a capture: every line from the first moment of any, to the last of the logic ones.
    fn read(&self, req: &Request, ctl: &Ctl, dir: &Path, end: End) -> Result<Acquired> {
        let rate = if req.channels.is_empty() {
            analog_rate(req)
        } else {
            req.rate_hz
        };
        let spans = req
            .channels
            .iter()
            .map(|(_, id)| span(&path(dir, "digital", id)))
            .chain(req.analog.iter().map(|(_, id, _)| span(&path(dir, "analog", id))))
            .collect::<Result<Vec<_>>>()?;
        let logic = &spans[..req.channels.len()];
        let ends = if logic.is_empty() { &spans[..] } else { logic };
        let last = ends.iter().map(|s| s.1).fold(f64::NEG_INFINITY, f64::max);
        let first = spans.iter().map(|s| s.0).fold(f64::INFINITY, f64::min);
        let at = |t: f64| ((t - first) * rate as f64).round() as i64;
        let all = at(last).max(0) as u64;
        // a set-time capture is a little longer than asked: its beginning kept; a triggered one its end
        let stream = req.mode == Mode::Stream;
        let want = asked(req).map_or(u64::MAX, |s| (s * rate as f64).round() as u64);
        let n = all.min(want);
        let from = if req.trigger.is_some() { (all - n) as i64 } else { 0 };
        if n == 0 {
            return Err(Error::Runtime("Saleae: a capture of no samples".into()));
        }
        let _ = std::fs::create_dir(dir.join("lines"));
        let mut chans = vec![];
        let mut trigger = None;
        for (name, id) in &req.channels {
            let w = wave(&path(dir, "digital", id))?;
            let Of::Logic { initial, times, .. } = w.of else {
                return Err(broken(id));
            };
            let mut initial = initial;
            let mut edges: Vec<i64> = vec![];
            for t in &times {
                match at(*t) - from {
                    e if e <= 0 => initial ^= 1,
                    e => edges.push(e),
                }
            }
            drop(times);
            if let Some((line, kind)) = &req.trigger
                && line == name
            {
                // (what comes after it is what was set: from the end)
                let after = want - req.pretrigger.unwrap_or(0).min(want);
                trigger = trigger_at(initial, &edges, kind == "rise", n, n.saturating_sub(after));
            }
            let data = if stream {
                let p = dir.join("lines").join(id);
                write_bits(initial, &edges, n, &p).map_err(|e| Error::Io(format!("{}: {e}", p.display())))?;
                Data::File(p)
            } else {
                Data::Mem(bits_of(initial, &edges, n))
            };
            chans.push(Chan::Bits {
                name: name.clone(),
                data,
                n,
                step: 1,
                pin: if self.seen.mso() {
                    mso::pin(id)?
                } else {
                    index(id)? as u16
                },
            });
            let _ = std::fs::remove_file(path(dir, "digital", id));
            ctl.tell(&Progress {
                stage: Stage::Reading,
                elapsed_s: end.ran,
                bytes: 0,
                of_bytes: None,
                backlog: 0,
                losses: 0,
            });
        }
        for (name, id, _) in &req.analog {
            chans.push(volts(
                name,
                id,
                wave(&path(dir, "analog", id))?,
                |t| (t - first) * rate as f64,
                from,
                n,
            )?);
            let _ = std::fs::remove_file(path(dir, "analog", id));
        }
        if let Some((line, _)) = &req.trigger
            && req.analog.iter().any(|a| &a.0 == line)
        {
            // (by what was set, what comes after it is all there: from the end)
            let after = want - req.pretrigger.unwrap_or(0).min(want);
            trigger = n.checked_sub(after).map(|t| t as i64);
        }
        let mut lost = vec![];
        let took = |n: u64| n as f64 / rate as f64;
        if let Some(why) = &end.why {
            trigger = None;
            lost.push(Loss::new(0, why.to_string(), true));
        } else if end.stopped && req.trigger.is_some() {
            // (whether it came the server does not say)
            trigger = None;
            lost.push(Loss::new(
                0,
                "Saleae: stopped before the capture with its trigger was whole",
                true,
            ));
        } else if want == u64::MAX {
            // until stopped: the oldest dropped once the server's buffer was full (what starting takes left out)
            if took(n) < end.ran * 0.9 - 2.0 {
                lost.push(Loss::new(
                    -1,
                    format!(
                        "Saleae kept only the last {:.1} s of {:.1} s: its buffer was full (its size is a setting)",
                        took(n),
                        end.ran
                    ),
                    false,
                ));
            }
        } else if n < want && !(end.stopped && (stream || req.fill)) {
            // (with a trigger that came early, less is there before it: not a loss)
            let early = if req.trigger.is_some() {
                req.pretrigger.unwrap_or(0)
            } else {
                0
            };
            if n + early + want / 100 < want || (req.trigger.is_none() && !stream) {
                lost.push(Loss::new(
                    0,
                    format!(
                        "Saleae gave {n} of the {want} samples asked for{}",
                        if end.stopped { " (stopped)" } else { "" }
                    ),
                    true,
                ));
            }
        }
        let mut meta = Map::new();
        let pc: Map<String, Value> = req.channels.iter().map(|(n, id)| (n.clone(), json!(id))).collect();
        meta.insert("probe_channels".into(), Value::Object(pc));
        if let Some(t) = trigger {
            meta.insert("trigger_tick".into(), json!(t));
        }
        let mut probe = self.facts();
        if let Some(v) = req.threshold_v {
            probe.insert("threshold_v".into(), json!(v));
        }
        if let Some(ns) = req.glitch_filter_ns {
            probe.insert("glitch_filter_ns".into(), json!(ns));
        }
        meta.insert("probe".into(), Value::Object(probe));
        Ok(Acquired {
            tick_hz: (rate, 1),
            channels: chans,
            meta,
            parts: None,
            lost,
            layout: "timeline".into(),
            temp_dir: stream.then(|| dir.to_path_buf()),
            samples: Some(n),
        })
    }
}

/// The file the server writes a line into (`digital_3.bin`; an MSO's put there by `export`).
fn path(dir: &Path, kind: &str, id: &str) -> PathBuf {
    dir.join(format!("{kind}_{}.bin", id.strip_prefix(['D', 'A']).unwrap_or(id)))
}

fn text(dir: &Path) -> Result<&str> {
    dir.to_str()
        .ok_or_else(|| Error::Value(format!("{}: a directory's name that is no text", dir.display())))
}

fn broken(id: &str) -> Error {
    Error::Protocol(format!("Saleae: line {id}'s file is of another kind than asked for"))
}

/// The one wave of a file.
fn wave(p: &Path) -> Result<Wave> {
    let name = p.file_name().unwrap_or_default().to_string_lossy();
    let b = std::fs::read(p).map_err(|e| Error::Runtime(format!("Saleae: {name} is not among what it wrote: {e}")))?;
    let mut all = waves::waves(&b).map_err(|e| Error::Protocol(format!("Saleae: {name}: {e}")))?;
    match (all.pop().and_then(|mut w| w.pop()), all.len()) {
        (Some(w), 0) => Ok(w),
        (None, _) => Err(Error::Protocol(format!("Saleae: {name}: nothing in it"))),
        (_, n) => Err(Error::Protocol(format!(
            "Saleae: {name}: {} stretches of time, one expected",
            n + 1
        ))),
    }
}

/// When a file's wave begins and ends, in the server's seconds.
fn span(p: &Path) -> Result<(f64, f64)> {
    // (its beginning tells: the samples are read once, when it is their turn)
    let mut head = vec![];
    let read = std::fs::File::open(p).and_then(|f| f.take(waves::SPAN).read_to_end(&mut head));
    if let (Ok(_), Some(s)) = (read, waves::span_of(&head)) {
        return Ok(s);
    }
    let w = wave(p)?;
    let end = match &w.of {
        Of::Logic { end, .. } => *end,
        Of::Volts { rate_hz, values, .. } => w.start + values.len() as f64 * rate_hz.1 as f64 / rate_hz.0 as f64,
    };
    if !w.start.is_finite() || !end.is_finite() || end < w.start {
        return Err(Error::Protocol("Saleae: a line with no time of its own".into()));
    }
    Ok((w.start, end))
}

/// Where the trigger was: the edge of its kind nearest to sample `before`, if there is one within a thousandth of the
/// capture (at its very start: the level it leads to there).
pub(crate) fn trigger_at(initial: u8, edges: &[i64], rise: bool, n: u64, before: u64) -> Option<i64> {
    if before == 0 && (initial == 1) == rise {
        return Some(0);
    }
    let to = before.min(n) as i64;
    let first = if (initial == 0) == rise { 0 } else { 1 };
    let near = edges.iter().skip(first).step_by(2).min_by_key(|e| (**e - to).abs())?;
    ((near - to).unsigned_abs() <= (n / 1000).max(2)).then_some(*near)
}

/// A line's bits written into a file, some at a time.
pub(crate) fn write_bits(initial: u8, edges: &[i64], n: u64, to: &Path) -> std::io::Result<()> {
    let mut f = std::fs::File::create(to)?;
    let (mut level, mut k) = (initial, 0);
    for start in (0..n).step_by(AT_ONCE as usize) {
        let len = AT_ONCE.min(n - start);
        let here = edges[k..].partition_point(|e| *e < (start + len) as i64);
        let of: Vec<i64> = edges[k..k + here].iter().map(|e| e - start as i64).collect();
        f.write_all(&bits_of(level, &of, len))?;
        level ^= (here & 1) as u8;
        k += here;
    }
    Ok(())
}

/// An analog line: its values within samples `from` to `from + n` of the capture (`at`: the sample a time is at).
pub(crate) fn volts(name: &str, id: &str, w: Wave, at: impl Fn(f64) -> f64, from: i64, n: u64) -> Result<Chan> {
    let Of::Volts { rate_hz, values, .. } = w.of else {
        return Err(broken(id));
    };
    let t0 = at(w.start) - from as f64;
    // a value every so many ticks
    let every = at(w.start + rate_hz.1 as f64 / rate_hz.0 as f64) - at(w.start);
    let skip = (-t0 / every).ceil().max(0.0) as usize;
    let end = (((n as f64 - t0) / every).ceil().max(0.0) as usize).min(values.len());
    let kept = values.get(skip..end).unwrap_or(&[]);
    // µV as unsigned raw values (wireskein-format §4.2), 0 V at 2^31: a negative voltage below it; mV where a value is
    // past what that holds (2 kV)
    let high = kept.iter().any(|v| v.abs() > 2000.0);
    let scale_nv = if high { 1_000_000 } else { 1_000 };
    let data = kept
        .iter()
        .map(|v| ((v * 1e9 / scale_nv as f64).round() + ANALOG_ZERO as f64).clamp(0.0, u32::MAX as f64) as u32)
        .flat_map(u32::to_le_bytes)
        .collect();
    Ok(Chan::Analog(Box::new(AnalogChan {
        name: name.into(),
        data,
        n: kept.len() as u64,
        rate: Ratio::new(rate_hz.0 as i128, rate_hz.1.max(1) as i128),
        t0: Ratio::new(((t0 + skip as f64 * every) * 1000.0).round() as i128, 1000),
        width: 32,
        value_bits: None,
        zero: Some(ANALOG_ZERO),
        scale_nv: Some(scale_nv),
        unit: "V",
        float: false,
        acquisition: Map::new(),
    })))
}

#[cfg(test)]
#[path = "saleae_tests.rs"]
mod tests;
