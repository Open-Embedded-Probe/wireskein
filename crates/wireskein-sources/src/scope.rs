//! `scope:HOST[:PORT][?read=held][&by=vicp]`, `scope:usb[:SERIAL]` - an oscilloscope over the network or on USB
//! (`message`), by the commands (SCPI) its maker's programming manual gives. Each maker's are a file of `scope/`: RIGOL, Siglent (the later ones and those before), Keysight
//! InfiniiVision, Rohde & Schwarz RTB / RTM, Tektronix, Teledyne LeCroy, GW Instek, Hantek.
//!
//! The scope keeps its own settings: which channels are on, their volts a division, the time base, the memory and the
//! trigger are set on it, and what WireSkein asks for follows (`settled`: its lines, rate and length, for what the
//! user leaves out). A capture is one acquisition (`SINGLE`), read out of its memory once it has stopped;
//! `?read=held` takes what it holds already, stopping it if it runs.

mod gwinstek;
mod hantek;
mod keysight;
mod lecroy;
mod link;
mod message;
mod rigol;
mod rohde;
mod siglent;
mod siglent_x;
mod tektronix;

use crate::saleae::volts;
pub(crate) use link::rate_of;
use link::{ANSWER, Link, number};
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::time::{Duration, Instant};
use wireskein_capture::driver::{
    Caps, Ctl, Device, Driver, Found, Held, Hold, LineCap, MemoryCaps, Open, OptionCap, OptionKind, Progress,
    RateLimit, Stage,
};
use wireskein_capture::parts::{Chan, Data, Loss};
use wireskein_capture::{Acquired, Error, Mode, Request, Result, talk};
use wireskein_io::waves::{Of, Wave};

/// The scope's screen is this many divisions wide, where its commands do not say.
const DIVISIONS: f64 = 10.0;
const LOGIC: usize = 16;

/// Whose scopes can be read, as a message says it.
const KNOWN: &str = "RIGOL, Siglent, Keysight InfiniiVision, Rohde & Schwarz RTB / RTM, \
                     Tektronix 2 / 3 / 4 / 5 / 6 Series / MDO3000 / MDO4000, \
                     LeCroy WaveSurfer / HDO / WaveRunner / WavePro, GW Instek GDS-1000B, Hantek MPO6000 / DPO6000 / HRDO2000";

/// What the scopes of one kind of commands are told and asked.
trait Maker: Sync {
    fn name(&self) -> &'static str;
    fn state(&self, l: &mut Link, model: &str) -> Result<State>;
    /// One acquisition started, with the trigger set on it.
    fn single(&self, l: &mut Link) -> Result<()>;
    fn stop(&self, l: &mut Link) -> Result<()>;
    fn stopped(&self, l: &mut Link) -> Result<bool>;
    /// What may be so where it was not seen to run for an acquisition asked for.
    fn unseen(&self) -> Option<&'static str> {
        None
    }
    /// What of its settings its memory cannot be read with: asked before a trigger is waited for, and again before
    /// its lines are read.
    fn readable(&self, _l: &mut Link) -> Result<()> {
        Ok(())
    }
    /// What is said once before its lines are read.
    fn ready(&self, _l: &mut Link) -> Result<()> {
        Ok(())
    }
    /// A line out of its memory, which is to have `n` samples of it.
    fn read(&self, l: &mut Link, id: &str, n: u64, pods: &mut Pods, told: &mut Told) -> Result<Line>;
}

/// The commands the scope that says it is `who` knows, by its maker and its model.
fn maker_of(who: &str, model: &str, l: &mut Link) -> Result<Option<&'static dyn Maker>> {
    let maker = who.to_ascii_uppercase();
    Ok(if maker.contains("RIGOL") {
        Some(&rigol::Rigol)
    } else if maker.contains("SIGLENT") {
        let later = l.maybe(":ACQuire:SRATe?")?.and_then(|x| number(&x)).is_some();
        if later {
            Some(&siglent::Siglent)
        } else {
            siglent_x::is_one(model).then_some(&siglent_x::SiglentX as _)
        }
    } else if maker.contains("KEYSIGHT") || maker.contains("AGILENT") {
        keysight::is_one(model).then_some(&keysight::Keysight as _)
    } else if maker.contains("ROHDE") {
        rohde::is_one(model).then_some(&rohde::Rohde as _)
    } else if maker.contains("TEKTRONIX") {
        tektronix::of(model).map(|t| t as _)
    } else if maker.contains("LECROY") {
        lecroy::is_one(model).then_some(&lecroy::LeCroy as _)
    } else if maker.starts_with("GW") {
        gwinstek::is_one(l)?.then_some(&gwinstek::GwInstek as _)
    } else {
        hantek::of(&maker, model).map(|h| h as _)
    })
}

/// An oscilloscope on the network or on USB.
#[derive(Debug, Clone, Copy, Default)]
pub struct Scope;

/// What it is reached by.
#[derive(Debug, Clone, PartialEq, Default)]
pub enum Way {
    #[default]
    Net,
    /// on USB, of this serial number (empty: the only one there is)
    Usb(String),
    /// by messages: VISA's name for it, or the Linux kernel's file
    Message(String),
}

/// VISA's name of an instrument: what it is on, a number perhaps, and `::` before the rest.
fn is_visa(at: &str) -> bool {
    let on = at
        .split("::")
        .next()
        .unwrap_or_default()
        .trim_end_matches(|c: char| c.is_ascii_digit());
    let known = ["USB", "TCPIP", "GPIB", "ASRL", "PXI", "VXI", "GPIB-VXI"];
    at.contains("::") && known.iter().any(|k| on.eq_ignore_ascii_case(k))
}

/// Where it is, and whether what it holds is wanted.
#[derive(Debug, Clone, PartialEq)]
pub struct Address {
    pub host: String,
    pub way: Way,
    pub port: Option<u16>,
    pub held: bool,
    /// its commands are framed by VICP (LeCroy's; its own port's always are)
    pub vicp: bool,
}

pub fn parse_address(address: &str) -> Result<Address> {
    let (at, how) = address.split_once('?').unwrap_or((address, ""));
    let (mut held, mut vicp) = (false, false);
    for o in how.split('&').filter(|o| !o.is_empty()) {
        match o {
            "read=held" => held = true,
            "read=new" => held = false,
            "by=vicp" => vicp = true,
            _ => {
                return Err(Error::Value(format!(
                    "scope:{address}: {o} is not known (read=held: what the scope holds now; read=new: one new acquisition; by=vicp: a LeCroy on a port not its own)"
                )));
            }
        }
    }
    let at = at.trim();
    let usb = match at.split_once(':') {
        _ if at.eq_ignore_ascii_case("usb") => Some(""),
        Some((on, serial)) if on.eq_ignore_ascii_case("usb") && !is_visa(at) => Some(serial),
        _ => None,
    };
    let way = match usb {
        Some(serial) => Way::Usb(serial.to_string()),
        None if is_visa(at) => {
            let part: Vec<&str> = at.split("::").collect();
            if let [_, host, port, last] = part[..]
                && last.eq_ignore_ascii_case("SOCKET")
            {
                return Err(Error::Value(format!(
                    "scope:{address}: give that as scope:{host}:{port}"
                )));
            }
            Way::Message(at.to_string())
        }
        None if at.starts_with("/dev/") => Way::Message(at.to_string()),
        None => Way::Net,
    };
    if way != Way::Net {
        return Ok(Address {
            host: at.to_string(),
            way,
            port: None,
            held,
            vicp: false,
        });
    }
    let (host, port) = match at.rsplit_once(':') {
        // (an IPv6 address is in brackets when a port follows)
        Some((h, p)) if !h.contains(':') || h.ends_with(']') => {
            let port = p.parse().ok().filter(|p| *p != 0);
            let port = port.ok_or_else(|| Error::Value(format!("scope:{address}: {p} is no port")))?;
            (h, Some(port))
        }
        _ => (at, None),
    };
    let host = host.trim().trim_start_matches('[').trim_end_matches(']').to_string();
    if host.is_empty() {
        return Err(Error::Value(
            "scope: give its address on the network, as scope:192.168.1.50 (its own menu shows it), or scope:usb for one on USB".into(),
        ));
    }
    let vicp = vicp || port == Some(link::VICP);
    Ok(Address {
        host,
        way,
        port,
        held,
        vicp,
    })
}

/// What the scope is set to now.
#[derive(Debug, Clone, PartialEq, Default)]
struct State {
    /// the lines that are on: `CH1`, `D3`
    on: Vec<String>,
    /// samples a second and how many it keeps, of the analog channels and of the logic lines (None: none on)
    analog: Option<(f64, u64)>,
    logic: Option<(f64, u64)>,
    /// how many is not said (a memory set to AUTO): thought from its screen
    thought: bool,
}

impl State {
    /// The analog channels that are on, of `count`, each asked by `ask`.
    fn analog_on(
        &mut self,
        l: &mut Link,
        count: usize,
        ask: impl Fn(&mut Link, usize) -> Result<String>,
    ) -> Result<()> {
        for n in 1..=count {
            if is_on(&ask(l, n)?) {
                self.on.push(format!("CH{n}"));
            }
        }
        Ok(())
    }
    /// The same of the logic lines, where the first one's answer says that there are any: whether one is on.
    fn logic_on(&mut self, l: &mut Link, ask: impl Fn(&mut Link, usize) -> Result<Option<String>>) -> Result<bool> {
        let mut any = false;
        for d in 0..LOGIC {
            let Some(on) = ask(l, d)? else { break };
            if is_on(&on) {
                self.on.push(format!("D{d}"));
                any = true;
            }
        }
        Ok(any)
    }
}

/// A logic line's number; None: an analog channel.
fn logic_line(id: &str) -> Option<usize> {
    id.strip_prefix('D').and_then(|d| d.parse().ok())
}

/// The analog channels a model has: its number's last digit (DS1054Z, SDS824X HD: 4).
fn channels(model: &str) -> usize {
    let digits: String = model
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(|c| c.is_ascii_digit())
        .collect();
    match digits.chars().last() {
        Some('2') => 2,
        Some('6') => 6,
        Some('8') => 8,
        _ => 4,
    }
}

fn is_on(s: &str) -> bool {
    matches!(s.trim().to_ascii_uppercase().as_str(), "ON" | "1")
}

struct ScopeDevice {
    at: Address,
    maker: &'static dyn Maker,
    model: String,
    serial: String,
    firmware: String,
}

impl Driver for Scope {
    fn kind(&self) -> &'static str {
        "scope"
    }
    fn about(&self) -> &'static str {
        "an oscilloscope on the network or on USB (RIGOL, Siglent, Keysight, R&S, Tektronix, LeCroy, GW Instek, Hantek): scope:HOST, scope:usb, scope:HOST?read=held for what it holds now"
    }
    /// Those on USB: what is on the network is not looked for.
    fn list(&self) -> Result<Vec<Found>> {
        let found = |t: message::There| {
            let mut facts = Map::new();
            facts.insert("driver".into(), json!("scope"));
            facts.insert("serial".into(), json!(t.serial));
            Found {
                source: match &*t.serial {
                    "" => format!("scope:{}", t.at),
                    s => format!("scope:usb:{s}"),
                },
                label: format!("{} {}", t.what, t.serial).trim().to_string(),
                facts,
            }
        };
        Ok(message::there().into_iter().map(found).collect())
    }
    fn open(&self, address: &str, _how: &Open) -> Result<Box<dyn Device>> {
        Ok(Box::new(find(address)?))
    }
}

fn find(address: &str) -> Result<ScopeDevice> {
    let at = parse_address(address)?;
    let mut l = Link::to(&at)?;
    let who = l.ask("*IDN?")?;
    let mut of = who.split(',').map(|x| x.trim().to_string());
    let mut next = || of.next().unwrap_or_default();
    let (maker, model, serial, firmware) = (next(), next(), next(), next());
    talk::secret(&serial);
    let Some(maker) = maker_of(&maker, &model, &mut l)? else {
        let no = format!(
            "scope:{}: it is {who:?}, whose commands are not known (known: {KNOWN}); save its recording as a file and open that",
            at.host
        );
        talk::unknown(&format!("scope:{address}"), &no);
        return Err(Error::Value(no));
    };
    Ok(ScopeDevice {
        at: Address {
            port: l.port,
            way: l.way.clone(),
            vicp: l.framed(),
            ..at
        },
        maker,
        model,
        serial,
        firmware,
    })
}

/// What a scope is set to (or a meter gives), as a capture's own options say it: its logic lines, its analog ones, its rate and how many
/// samples (None: another kind of source, which is told all of it).
#[derive(Debug, Clone, PartialEq)]
pub struct Settled {
    pub channels: Vec<String>,
    pub analog: Vec<String>,
    pub rate_hz: u64,
    pub samples: u64,
}

/// The settings `source` has of its own, asked of it.
pub fn settled(source: &str) -> Result<Option<Settled>> {
    let got = asked(source);
    if let Err(e) = &got {
        talk::failed(source, e);
    }
    got
}

fn asked(source: &str) -> Result<Option<Settled>> {
    let Some(address) = source.strip_prefix("scope:") else {
        return crate::meter::settled(source);
    };
    let d = find(address)?;
    let s = d.state(&mut Link::to(&d.at)?)?;
    let (rate, n) = d.own(&s)?;
    let (channels, analog) = s.on.into_iter().partition(|id| id.starts_with('D'));
    Ok(Some(Settled {
        channels,
        analog,
        rate_hz: rate.round() as u64,
        samples: n,
    }))
}

impl ScopeDevice {
    /// The rate and length a request is told in: the logic lines' where any is on, else the analog ones'.
    fn own(&self, s: &State) -> Result<(f64, u64)> {
        s.logic.or(s.analog).ok_or_else(|| {
            Error::Value(format!(
                "the scope at {} has no channel on: turn one on there",
                self.at.host
            ))
        })
    }

    fn state(&self, l: &mut Link) -> Result<State> {
        self.maker.state(l, &self.model)
    }

    /// Stopped, and known to be (a connection closed on the command's heels may lose it).
    fn stop(&self, l: &mut Link) -> Result<()> {
        self.maker.stop(l)?;
        let t0 = Instant::now();
        while !self.maker.stopped(l)? {
            if t0.elapsed() > ANSWER {
                return Err(Error::Timeout(format!("the scope at {} does not stop", self.at.host)));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    }

    /// The scope stopped, with what is wanted in its memory; whether it was seen to run for it.
    fn acquire(&self, l: &mut Link, seconds: f64, req: &Request, ctl: &Ctl) -> Result<bool> {
        let t0 = Instant::now();
        if self.at.held {
            // (what it holds was taken before now: when, it does not say)
            ctl.taken_before();
            if !self.maker.stopped(l)? {
                self.stop(l)?;
            }
            return Ok(true);
        }
        ctl.starting();
        self.maker.single(l)?;
        // it was stopped before, perhaps: a stop counts once it has been seen to run, or has had the time to
        let settle = 0.5 + seconds;
        let mut ran = false;
        loop {
            // (a short one is over soon: looked for closely at first)
            let soon = t0.elapsed() < Duration::from_millis(200);
            std::thread::sleep(Duration::from_millis(if soon { 2 } else { 50 }));
            let el = t0.elapsed().as_secs_f64();
            if !self.maker.stopped(l)? {
                ran = true;
            } else if ran || el > settle {
                if !ran {
                    // (over before the first look at it, or never begun)
                    ctl.idle();
                }
                return Ok(ran);
            }
            ctl.tell(&Progress {
                stage: Stage::Taking,
                elapsed_s: el,
                bytes: 0,
                of_bytes: None,
                backlog: 0,
                losses: 0,
            });
            if ctl.stopped() {
                self.stop(l)?;
                return Err(Error::Runtime("the scope: stopped before its trigger came".into()));
            }
            if el > req.timeout_s + 2.0 * seconds + 1.0 {
                self.stop(l)?;
                return Err(Error::Timeout(format!(
                    "the scope: no trigger came in {} s (--timeout); its trigger is the one set on it",
                    req.timeout_s
                )));
            }
        }
    }
}

/// A line read: its samples, a value each (volts, or 0 and 1), and when the first was, seconds from the trigger.
struct Line {
    first: f64,
    rate: f64,
    /// (NaN: the scope says that it took none there)
    volts: Vec<f64>,
    levels: Vec<u8>,
    /// how many the scope was to have
    of: u64,
}

impl Line {
    fn volts(first: f64, rate: f64, volts: Vec<f64>, of: u64) -> Line {
        Line {
            first,
            rate,
            volts,
            levels: vec![],
            of,
        }
    }
    fn levels(first: f64, rate: f64, levels: Vec<u8>, of: u64) -> Line {
        Line {
            first,
            rate,
            volts: vec![],
            levels,
            of,
        }
    }
    /// The samples it says it did not take, each made the one before it: how many.
    fn fill(&mut self) -> usize {
        let mut last = self.volts.iter().copied().find(|v| v.is_finite()).unwrap_or(0.0);
        let mut none = 0;
        for v in &mut self.volts {
            if v.is_finite() {
                last = *v;
            } else {
                (*v, none) = (last, none + 1);
            }
        }
        none
    }
}

/// Eight logic lines as they come together, a bit each in a sample's byte.
struct Pod {
    first: f64,
    rate: f64,
    b: Vec<u8>,
    of: u64,
}

/// Those read already; and of a scope that sends all of its lines together, those not made into lines yet.
#[derive(Default)]
struct Pods(HashMap<usize, Pod>, HashMap<String, Vec<u8>>);

impl Pods {
    /// Line `d` of its pod, once that is read.
    fn line(&self, d: usize) -> Option<Line> {
        let p = self.0.get(&(d / 8))?;
        let levels = p.b.iter().map(|x| x >> (d % 8) & 1).collect();
        Some(Line::levels(p.first, p.rate, levels, p.of))
    }
    /// The pod line `d` is of, kept for its others: the line.
    fn add(&mut self, d: usize, pod: Pod) -> Line {
        self.0.insert(d / 8, pod);
        self.line(d).expect("the pod just read")
    }
}

/// What reading tells as it goes.
struct Told<'a> {
    ctl: &'a Ctl,
    t0: Instant,
    bytes: u64,
    of: u64,
    /// what the recording is to say of them
    notes: Vec<String>,
}

impl Told<'_> {
    fn on(&mut self, bytes: usize) -> Result<()> {
        self.bytes += bytes as u64;
        self.ctl.tell(&Progress {
            stage: Stage::Reading,
            elapsed_s: self.t0.elapsed().as_secs_f64(),
            bytes: self.bytes,
            of_bytes: Some(self.of.max(self.bytes)),
            backlog: 0,
            losses: 0,
        });
        if self.ctl.stopped() {
            return Err(Error::Runtime(
                "the scope: stopped while it was read; it holds its recording still (?read=held)".into(),
            ));
        }
        Ok(())
    }
}

impl Device for ScopeDevice {
    fn facts(&self) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert("driver".into(), json!("scope"));
        m.insert("model".into(), json!(format!("{} {}", self.maker.name(), self.model)));
        m.insert("serial".into(), json!(self.serial));
        m.insert("firmware".into(), json!(self.firmware));
        m
    }
    fn hold(&self) -> Hold {
        Hold::None
    }
    fn caps(&mut self) -> Result<Caps> {
        let s = self.state(&mut Link::to(&self.at)?)?;
        let (rate, n) = self.own(&s)?;
        let hz = rate.round() as u64;
        let line = |id: &String| LineCap {
            id: id.clone(),
            analog: !id.starts_with('D'),
        };
        let logic = s.on.iter().filter(|id| id.starts_with('D')).count();
        let mut rates = vec![hz];
        if let Some((a, _)) = s.analog.filter(|a| a.0.round() as u64 != hz) {
            rates.push(a.round() as u64);
        }
        let mut extra = Map::new();
        extra.insert("samples".into(), json!(n));
        Ok(Caps {
            lines: s.on.iter().map(line).collect(),
            rates,
            memory: Some(MemoryCaps {
                limits: vec![RateLimit {
                    lines: logic.max(1),
                    max_hz: hz,
                }],
                held: vec![Held {
                    mode: Mode::OneShot,
                    trigger: false,
                    lines: logic.max(1),
                    max_hz: hz,
                    samples: n,
                    seconds: None,
                }],
                ..MemoryCaps::default()
            }),
            modes: vec![Mode::OneShot],
            options: vec![OptionCap::new(
                "timeout_s",
                "Trigger timeout",
                OptionKind::Float {
                    min: 0.01,
                    max: 86_400.0,
                },
                json!(10.0),
                "s",
                "How long the scope's own trigger is waited for before the capture fails.",
            )],
            extra,
            ..Caps::default()
        })
    }
    fn capture(&mut self, req: &Request, ctl: &Ctl) -> Result<Acquired> {
        let mut l = Link::to(&self.at)?;
        let s = self.state(&mut l)?;
        self.allows(req, &s)?;
        let (rate, own) = self.own(&s)?;
        if !self.at.held {
            self.maker.readable(&mut l)?;
        }
        let ran = self.acquire(&mut l, own as f64 / rate, req, ctl)?;
        // (the memory may be as long as the trigger left it: asked again)
        let s = if self.at.held { s } else { self.state(&mut l)? };
        self.maker.readable(&mut l)?;
        self.maker.ready(&mut l)?;
        let points = |id: &str| {
            let of = if id.starts_with('D') { s.logic } else { s.analog };
            of.map(|o| o.1)
                .ok_or_else(|| Error::Value(format!("{id} is off on the scope")))
        };
        let logic: Vec<(&String, &String)> = req.channels.iter().map(|(n, id)| (n, id)).collect();
        let analog: Vec<(&String, &String)> = req.analog.iter().map(|(n, id, _)| (n, id)).collect();
        let mut of = 0;
        for (_, id) in logic.iter().chain(&analog) {
            of += points(id)?;
        }
        let mut told = Told {
            ctl,
            t0: Instant::now(),
            bytes: 0,
            of,
            notes: vec![],
        };
        told.notes
            .extend(self.maker.unseen().filter(|_| !ran).map(String::from));
        let mut pods = Pods::default();
        let mut read = |l: &mut Link, id: &str| -> Result<Line> {
            let n = points(id)?;
            let got = self.maker.read(l, id, n, &mut pods, &mut told)?;
            if got.volts.is_empty() && got.levels.is_empty() {
                return Err(Error::Runtime(format!("the scope holds nothing for {id}")));
            }
            Ok(got)
        };
        // the clock is the first line's, its first sample the start: a logic line's where there is one
        let mut chans = vec![];
        let mut short: Vec<String> = vec![];
        let mut fewer: Vec<String> = vec![];
        let mut clock: Option<(f64, f64, u64)> = None;
        for (k, (name, id)) in logic.iter().chain(&analog).enumerate() {
            let mut line = read(&mut l, id)?;
            let none = line.fill();
            if none > 0 {
                short.push(format!("{id}: {none} samples not taken"));
            }
            let have = line.levels.len().max(line.volts.len()) as u64;
            let (first, tick, n) = *clock.get_or_insert_with(|| {
                // (by the rate the scope was said to have: a GW Instek's is known only from its samples)
                let said = if k < logic.len() { s.logic } else { s.analog };
                let want = req.samples as f64 / req.rate_hz.max(1) as f64 * said.map_or(line.rate, |o| o.0);
                // (all that was thought to be there: all there is)
                let all = s.thought && said.is_some_and(|o| want.round() as u64 >= o.1);
                let n = if all {
                    have
                } else {
                    have.min(want.round().max(1.0) as u64)
                };
                (line.first, line.rate, n)
            });
            if have < line.of {
                short.push(format!("{id}: {have} of {} samples", line.of));
            } else if let Some(set) = points(id).ok().filter(|set| have < *set && !s.thought) {
                fewer.push(format!("{id}: the scope sends {have} samples, its memory set to {set}"));
            }
            if k < logic.len() {
                let mut bits = vec![0u8; n.div_ceil(8) as usize];
                for (j, _) in line.levels.iter().take(n as usize).enumerate().filter(|x| *x.1 == 1) {
                    bits[j / 8] |= 1 << (j % 8);
                }
                chans.push(Chan::Bits {
                    name: name.to_string(),
                    data: Data::Mem(bits),
                    n,
                    step: 1,
                    pin: id[1..].parse().unwrap_or(0),
                });
            } else {
                let w = Wave {
                    name: id.to_string(),
                    start: line.first,
                    of: Of::Volts {
                        rate_hz: (line.rate.round() as i64, 1),
                        unit: "V".into(),
                        values: line.volts,
                    },
                };
                chans.push(volts(name, id, w, |t| (t - first) * tick, 0, n)?);
            }
        }
        let (first, tick, n) = clock.expect("a line at least");
        let mut meta = Map::new();
        let pc: Map<String, Value> = logic.iter().map(|(n, id)| (n.to_string(), json!(id))).collect();
        meta.insert("probe_channels".into(), Value::Object(pc));
        let trigger = (-first * tick).round();
        if (0.0..n as f64).contains(&trigger) {
            meta.insert("trigger_tick".into(), json!(trigger as i64));
        }
        meta.insert("probe".into(), Value::Object(self.facts()));
        told.notes.extend(fewer);
        if !told.notes.is_empty() {
            meta.insert("capture_notes".into(), json!(told.notes));
        }
        let lost = if short.is_empty() {
            vec![]
        } else {
            vec![Loss::new(
                0,
                format!("the scope gave less than it holds ({})", short.join("; ")),
                true,
            )]
        };
        Ok(Acquired {
            tick_hz: (tick.round() as u64, 1),
            channels: chans,
            meta,
            parts: None,
            lost,
            layout: "timeline".into(),
            temp_dir: None,
            samples: Some(n),
        })
    }
    fn close(self: Box<Self>) -> Result<()> {
        Ok(())
    }
}

impl ScopeDevice {
    /// Whether the request is what the scope is set to: its own settings are not changed from here.
    fn allows(&self, req: &Request, s: &State) -> Result<()> {
        req.check()?;
        let no = |what: String| Err(Error::Value(what));
        if req.mode != Mode::OneShot {
            return no("scope: one acquisition at a time (mode oneshot)".into());
        }
        if req.trigger.is_some() {
            return no("scope: its trigger is the one set on it: set it there, and leave --trigger out".into());
        }
        if req.threshold_v.is_some() || req.glitch_filter_ns.is_some() || !req.resolution.is_empty() {
            return no("scope: no threshold, glitch filter or reduced lines: its logic lines are set on it".into());
        }
        let ids = req.channels.iter().map(|c| &c.1).chain(req.analog.iter().map(|a| &a.1));
        if let Some(id) = ids.into_iter().find(|id| !s.on.contains(id)) {
            return no(format!(
                "{id}: not on at the scope (on: {}): turn it on there",
                s.on.join(", ")
            ));
        }
        let near = |of: Option<(f64, u64)>| of.filter(|o| (o.0 - req.rate_hz as f64).abs() <= o.0 * 0.01);
        let Some((rate, n)) = near(s.logic).or(near(s.analog)) else {
            let own = self.own(s)?.0;
            return no(format!(
                "{} Hz: the scope samples at {own} Hz as it is set: change its time base there, or leave --rate out",
                req.rate_hz
            ));
        };
        if req.samples > n && !s.thought {
            return no(format!(
                "{} samples: the scope keeps {n} at {rate} Hz as it is set: change its memory or time base there",
                req.samples
            ));
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "scope_tests.rs"]
mod tests;
