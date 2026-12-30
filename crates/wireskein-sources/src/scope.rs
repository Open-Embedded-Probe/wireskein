//! `scope:HOST[:PORT][?read=held]` - an oscilloscope over the network, by the commands (SCPI) its maker's programming
//! manual gives: RIGOL's (DS1000Z, MSO5000, DHO800/900 and those of the same commands) and Siglent's (SDS800X HD,
//! SDS1000X HD, SDS2000X Plus / HD and later).
//!
//! The scope keeps its own settings: which channels are on, their volts a division, the time base, the memory and the
//! trigger are set on it, and what WireSkein asks for follows (`settled`: its lines, rate and length, for what the
//! user leaves out). A capture is one acquisition (`SINGLE`), read out of its memory once it has stopped;
//! `?read=held` takes what it holds already, stopping it if it runs.

use crate::saleae::volts;
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};
use wireskein_capture::driver::{
    Caps, Ctl, Device, Driver, Found, Held, Hold, LineCap, MemoryCaps, Open, OptionCap, OptionKind, Progress,
    RateLimit, Stage,
};
use wireskein_capture::parts::{Chan, Data, Loss};
use wireskein_capture::{Acquired, Error, Mode, Request, Result};
use wireskein_io::waves::{Of, Wave};

/// How long an answer is waited for: one every model gives, and one only some do (then the connection is made anew,
/// so that a late answer is not taken for the next one's).
const ANSWER: Duration = Duration::from_secs(5);
const MAYBE: Duration = Duration::from_millis(800);
/// The most points read at a time (a DS1000Z's limit; the others take more).
const RIGOL_PIECE: u64 = 250_000;
/// The scope's screen is this many divisions wide (all of the models of these commands but Siglent's handhelds).
const DIVISIONS: f64 = 10.0;
const LOGIC: usize = 16;

/// Whose commands it speaks.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Maker {
    Rigol,
    Siglent,
}

/// An oscilloscope on the network.
#[derive(Debug, Clone, Copy, Default)]
pub struct Scope;

/// Where it is, and whether what it holds is wanted.
#[derive(Debug, Clone, PartialEq)]
pub struct Address {
    pub host: String,
    pub port: Option<u16>,
    pub held: bool,
}

pub fn parse_address(address: &str) -> Result<Address> {
    let (at, how) = address.split_once('?').unwrap_or((address, ""));
    let mut held = false;
    for o in how.split('&').filter(|o| !o.is_empty()) {
        held = match o {
            "read=held" => true,
            "read=new" => false,
            _ => {
                return Err(Error::Value(format!(
                    "scope:{address}: {o} is not known (read=held: what the scope holds now; read=new: one new acquisition)"
                )));
            }
        };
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
            "scope: give its address on the network, as scope:192.168.1.50 (its own menu shows it)".into(),
        ));
    }
    Ok(Address { host, port, held })
}

/// A number as a scope writes it: `1.00E+09`, `10M`, `1.00GSa/s`.
fn number(s: &str) -> Option<f64> {
    let s = s.trim();
    let is_part = |(k, c): &(usize, char)| {
        let after_e = *k > 0 && matches!(s.as_bytes()[k - 1], b'e' | b'E');
        c.is_ascii_digit() || *c == '.' || matches!(c, 'e' | 'E') || matches!(c, '+' | '-') && (*k == 0 || after_e)
    };
    let end = s.char_indices().take_while(is_part).last().map_or(0, |(k, _)| k + 1);
    let v: f64 = s[..end].parse().ok()?;
    let by = match s[end..].trim_start().chars().next() {
        Some('k' | 'K') => 1e3,
        Some('M') => 1e6,
        Some('G') => 1e9,
        _ => 1.0,
    };
    Some(v * by).filter(|v| v.is_finite())
}

/// A rate from the time between samples, which comes as a rounded number: to six places.
fn rate_of(interval: f64) -> Result<f64> {
    let r = 1.0 / interval;
    if !(r.is_finite() && r > 0.0) {
        return Err(Error::Protocol(format!(
            "the scope gives {interval} s between its samples"
        )));
    }
    let unit = 10f64.powi(r.log10().floor() as i32 - 5);
    Ok((r / unit).round() * unit)
}

/// The connection, its answers read as they come.
struct Link {
    to: (String, u16),
    s: TcpStream,
    got: Vec<u8>,
}

fn dial(host: &str, port: u16, wait: Duration) -> std::io::Result<TcpStream> {
    let mut last = std::io::Error::new(ErrorKind::NotFound, "no address of that name");
    for at in (host, port).to_socket_addrs()? {
        match TcpStream::connect_timeout(&at, wait) {
            Ok(s) => {
                let _ = s.set_nodelay(true);
                return Ok(s);
            }
            Err(e) => last = e,
        }
    }
    Err(last)
}

impl Link {
    /// To the address's port, or to those the makers use (Siglent's 5025, RIGOL's 5555).
    fn to(at: &Address) -> Result<Link> {
        let ports = at.port.map_or(vec![5025, 5555], |p| vec![p]);
        let mut why = String::new();
        for port in &ports {
            match dial(&at.host, *port, Duration::from_secs(3)) {
                Ok(s) => {
                    return Ok(Link {
                        to: (at.host.clone(), *port),
                        s,
                        got: vec![],
                    });
                }
                Err(e) => why = e.to_string(),
            }
        }
        let ports: Vec<String> = ports.iter().map(|p| p.to_string()).collect();
        Err(Error::Connection(format!(
            "scope:{}: no answer on port {} ({why}): is it on the network, with its LAN control on?",
            at.host,
            ports.join(" or ")
        )))
    }
    fn lost(&self, e: std::io::Error) -> Error {
        Error::Connection(format!("the scope at {}: {e}", self.to.0))
    }
    fn say(&mut self, command: &str) -> Result<()> {
        let line = format!("{command}\n");
        self.s.write_all(line.as_bytes()).map_err(|e| self.lost(e))
    }
    /// More of what it sends, waited for until `end`: false when nothing came by then.
    fn more(&mut self, end: Instant) -> Result<bool> {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(false);
        }
        self.s.set_read_timeout(Some(left)).map_err(|e| self.lost(e))?;
        let mut b = [0u8; 1 << 16];
        match self.s.read(&mut b) {
            Ok(0) => Err(self.lost(ErrorKind::UnexpectedEof.into())),
            Ok(n) => {
                self.got.extend_from_slice(&b[..n]);
                Ok(true)
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => Ok(false),
            Err(e) if e.kind() == ErrorKind::Interrupted => Ok(true),
            Err(e) => Err(self.lost(e)),
        }
    }
    /// The answer of a line to `query`; None: none came in `wait`.
    fn answer(&mut self, query: &str, wait: Duration) -> Result<Option<String>> {
        self.say(query)?;
        let end = Instant::now() + wait;
        loop {
            // (a block's end may leave a newline of its own)
            while self.got.first().is_some_and(|b| matches!(b, b'\n' | b'\r')) {
                self.got.remove(0);
            }
            if let Some(k) = self.got.iter().position(|b| *b == b'\n') {
                let line: Vec<u8> = self.got.drain(..=k).collect();
                return Ok(Some(String::from_utf8_lossy(&line).trim().to_string()));
            }
            if !self.more(end)? {
                return Ok(None);
            }
        }
    }
    fn ask(&mut self, query: &str) -> Result<String> {
        let got = self.answer(query, ANSWER)?;
        got.ok_or_else(|| Error::Timeout(format!("the scope at {} did not answer {query}", self.to.0)))
    }
    fn number(&mut self, query: &str) -> Result<f64> {
        let s = self.ask(query)?;
        number(&s).ok_or_else(|| Error::Protocol(format!("the scope answers {query} with {s:?}, no number")))
    }
    /// An answer only some models give (None: it stays silent, and the connection is made anew).
    fn maybe(&mut self, query: &str) -> Result<Option<String>> {
        let got = self.answer(query, MAYBE)?;
        if got.is_none() {
            self.s = dial(&self.to.0, self.to.1, Duration::from_secs(3)).map_err(|e| self.lost(e))?;
            self.got.clear();
        }
        Ok(got)
    }
    /// A block (`#9000001000` and its bytes): how many there are is `bytes` of the number in its header, which some
    /// give in points.
    fn block(&mut self, query: &str, bytes: impl Fn(u64) -> Result<u64>) -> Result<Vec<u8>> {
        self.say(query)?;
        let silent = |l: &Link| {
            Error::Timeout(format!(
                "the scope at {} did not answer {query}: a model of other commands than this reads?",
                l.to.0
            ))
        };
        let mut head = None;
        loop {
            if head.is_none()
                && let Some(k) = self.got.iter().position(|b| *b == b'#')
                && let Some(digits) = self.got.get(k + 1).map(|d| d.wrapping_sub(b'0') as usize)
            {
                if !(1..=9).contains(&digits) {
                    return Err(Error::Protocol(format!(
                        "the scope answers {query} with no block of data"
                    )));
                }
                if let Some(n) = self.got.get(k + 2..k + 2 + digits) {
                    let n = std::str::from_utf8(n).ok().and_then(|n| n.trim().parse().ok());
                    let n = n.ok_or_else(|| Error::Protocol(format!("{query}: a block of no length")))?;
                    head = Some((k + 2 + digits, bytes(n)? as usize));
                }
            }
            if let Some((from, n)) = head
                && self.got.len() > from + n
            {
                let data = self.got[from..from + n].to_vec();
                self.got.drain(..from + n);
                // what ends it is a newline or two: anything else, and what was read is not what was thought
                let end = Instant::now() + Duration::from_millis(10);
                while self.more(end)? {}
                if self.got.iter().any(|b| !matches!(b, b'\n' | b'\r')) {
                    return Err(Error::Protocol(format!(
                        "the scope sends more for {query} than the {n} bytes expected"
                    )));
                }
                self.got.clear();
                return Ok(data);
            }
            if !self.more(Instant::now() + ANSWER)? {
                return Err(silent(self));
            }
        }
    }
}

/// What the scope is set to now.
#[derive(Debug, Clone, PartialEq, Default)]
struct State {
    /// the lines that are on: `CH1`, `D3`
    on: Vec<String>,
    /// samples a second and how many it keeps, of the analog channels and of the logic lines (None: none on)
    analog: Option<(f64, u64)>,
    logic: Option<(f64, u64)>,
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
        Some('8') => 8,
        _ => 4,
    }
}

fn is_on(s: &str) -> bool {
    matches!(s.trim().to_ascii_uppercase().as_str(), "ON" | "1")
}

struct ScopeDevice {
    at: Address,
    maker: Maker,
    model: String,
    serial: String,
    firmware: String,
}

impl Driver for Scope {
    fn kind(&self) -> &'static str {
        "scope"
    }
    fn about(&self) -> &'static str {
        "a RIGOL or Siglent oscilloscope on the network: scope:HOST, scope:HOST?read=held for what it holds now"
    }
    fn list(&self) -> Result<Vec<Found>> {
        Ok(vec![])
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
    let maker = of.next().unwrap_or_default().to_ascii_uppercase();
    let maker = if maker.contains("RIGOL") {
        Maker::Rigol
    } else if maker.contains("SIGLENT") {
        Maker::Siglent
    } else {
        return Err(Error::Value(format!(
            "scope:{}: it is {who:?}, and only RIGOL's and Siglent's commands are known (save its recording as a file and open that)",
            at.host
        )));
    };
    let mut next = || of.next().unwrap_or_default();
    Ok(ScopeDevice {
        at: Address {
            port: Some(l.to.1),
            ..at
        },
        maker,
        model: next(),
        serial: next(),
        firmware: next(),
    })
}

/// What a scope is set to, as a capture's own options say it: its logic lines, its analog ones, its rate and how many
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
    let Some(address) = source.strip_prefix("scope:") else {
        return Ok(None);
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
        let mut s = State::default();
        for n in 1..=channels(&self.model) {
            let on = match self.maker {
                Maker::Rigol => l.ask(&format!(":CHANnel{n}:DISPlay?"))?,
                Maker::Siglent => l.ask(&format!(":CHANnel{n}:SWITch?"))?,
            };
            if is_on(&on) {
                s.on.push(format!("CH{n}"));
            }
        }
        let rate = l.number(":ACQuire:SRATe?")?;
        let any = !s.on.is_empty();
        match self.maker {
            Maker::Rigol => {
                let deep = l.ask(":ACQuire:MDEPth?")?;
                let n = match number(&deep) {
                    Some(n) => n,
                    // (AUTO: as long as the screen)
                    None => rate * l.number(":TIMebase:SCALe?")? * DIVISIONS,
                };
                let of = (rate, n.round() as u64);
                s.analog = any.then_some(of);
                if l.maybe(":LA:STATe?")?.is_some_and(|x| is_on(&x)) {
                    s.on.extend((0..LOGIC).map(|d| format!("D{d}")));
                    s.logic = Some(of);
                }
            }
            Maker::Siglent => {
                let n = l.number(":ACQuire:POINts?")?;
                s.analog = any.then_some((rate, n.round() as u64));
                if l.maybe(":DIGital?")?.is_some_and(|x| is_on(&x)) {
                    for d in 0..LOGIC {
                        if is_on(&l.ask(&format!(":DIGital:D{d}?"))?) {
                            s.on.push(format!("D{d}"));
                        }
                    }
                    let of = (
                        l.number(":DIGital:SRATe?")?,
                        l.number(":DIGital:POINts?")?.round() as u64,
                    );
                    s.logic = Some(of);
                }
            }
        }
        Ok(s)
    }

    fn stopped(&self, l: &mut Link) -> Result<bool> {
        Ok(l.ask(":TRIGger:STATus?")?.eq_ignore_ascii_case("stop"))
    }

    /// Stopped, and known to be (a connection closed on the command's heels may lose it).
    fn stop(&self, l: &mut Link) -> Result<()> {
        l.say(match self.maker {
            Maker::Rigol => ":STOP",
            Maker::Siglent => ":TRIGger:STOP",
        })?;
        let t0 = Instant::now();
        while !self.stopped(l)? {
            if t0.elapsed() > ANSWER {
                return Err(Error::Timeout(format!("the scope at {} does not stop", self.at.host)));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    }

    /// The scope stopped, with what is wanted in its memory.
    fn acquire(&self, l: &mut Link, seconds: f64, req: &Request, ctl: &Ctl) -> Result<()> {
        let t0 = Instant::now();
        if self.at.held {
            if !self.stopped(l)? {
                self.stop(l)?;
            }
            return Ok(());
        }
        l.say(match self.maker {
            Maker::Rigol => ":SINGle",
            Maker::Siglent => ":TRIGger:MODE SINGle",
        })?;
        // it was stopped before, perhaps: a stop counts once it has been seen to run, or has had the time to
        let settle = 0.5 + seconds;
        let mut ran = false;
        loop {
            std::thread::sleep(Duration::from_millis(50));
            let el = t0.elapsed().as_secs_f64();
            if !self.stopped(l)? {
                ran = true;
            } else if ran || el > settle {
                return Ok(());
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
    volts: Vec<f64>,
    levels: Vec<u8>,
    /// how many the scope was to have
    of: u64,
}

/// What reading tells as it goes.
struct Told<'a> {
    ctl: &'a Ctl,
    t0: Instant,
    bytes: u64,
    of: u64,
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

/// A RIGOL's line out of its memory. `groups`: the logic lines' bytes read already, eight lines together.
fn rigol(
    l: &mut Link,
    id: &str,
    n: u64,
    groups: &mut HashMap<usize, (f64, f64, Vec<u8>)>,
    told: &mut Told,
) -> Result<Line> {
    let logic: Option<usize> = id.strip_prefix('D').and_then(|d| d.parse().ok());
    if let Some((first, rate, b)) = logic.and_then(|d| groups.get(&(d / 8))) {
        return Ok(Line {
            first: *first,
            rate: *rate,
            volts: vec![],
            levels: b.iter().map(|x| x >> (logic.unwrap_or(0) % 8) & 1).collect(),
            of: n,
        });
    }
    let source = id.replace("CH", "CHANnel");
    for c in [
        format!(":WAVeform:SOURce {source}"),
        ":WAVeform:MODE RAW".into(),
        ":WAVeform:FORMat BYTE".into(),
    ] {
        l.say(&c)?;
    }
    let words = l.ask(":WAVeform:PREamble?")?;
    let p: Vec<f64> = words.split(',').filter_map(number).collect();
    let &[_, _, _, _, dx, x0, xref, dy, y0, yref] = &p[..] else {
        return Err(Error::Protocol(format!(
            "the scope's :WAVeform:PREamble? is not of ten numbers: {words}"
        )));
    };
    let mut b: Vec<u8> = vec![];
    while (b.len() as u64) < n {
        let at = b.len() as u64;
        l.say(&format!(":WAVeform:STARt {}", at + 1))?;
        l.say(&format!(":WAVeform:STOP {}", (at + RIGOL_PIECE).min(n)))?;
        let got = l.block(":WAVeform:DATA?", Ok)?;
        if got.is_empty() {
            break;
        }
        told.on(got.len())?;
        b.extend(got);
    }
    b.truncate(n as usize);
    let (first, rate) = (x0 + xref * dx, rate_of(dx)?);
    Ok(match logic {
        Some(d) => {
            let levels = b.iter().map(|x| x >> (d % 8) & 1).collect();
            groups.insert(d / 8, (first, rate, b));
            Line {
                first,
                rate,
                volts: vec![],
                levels,
                of: n,
            }
        }
        None => Line {
            first,
            rate,
            volts: b.iter().map(|x| (*x as f64 - y0 - yref) * dy).collect(),
            levels: vec![],
            of: n,
        },
    })
}

/// A Siglent's line out of its memory.
fn siglent(l: &mut Link, id: &str, n: u64, told: &mut Told) -> Result<Line> {
    let logic = id.starts_with('D');
    l.say(&format!(":WAVeform:SOURce {}", id.replace("CH", "C")))?;
    l.say(":WAVeform:INTerval 1")?;
    l.say(":WAVeform:STARt 0")?;
    if !logic {
        l.say(":WAVeform:WIDTh BYTE")?;
    }
    let described = |l: &mut Link| -> Result<Vec<u8>> {
        let d = l.block(":WAVeform:PREamble?", Ok)?;
        if d.len() < 346 || !d.starts_with(b"WAVEDESC") {
            return Err(Error::Protocol("the scope's :WAVeform:PREamble? is no WAVEDESC".into()));
        }
        Ok(d)
    };
    let mut d = described(l)?;
    let f32_at = |d: &[u8], k: usize| f32::from_le_bytes(d[k..k + 4].try_into().expect("4 bytes")) as f64;
    let i16_at = |d: &[u8], k: usize| i16::from_le_bytes(d[k..k + 2].try_into().expect("2 bytes"));
    let (gain, offset, per_div) = (f32_at(&d, 156), f32_at(&d, 160), f32_at(&d, 164));
    let (dx, probe) = (f32_at(&d, 176), f32_at(&d, 328));
    let delay = f64::from_le_bytes(d[180..188].try_into().expect("8 bytes"));
    let wide = !logic && i16_at(&d, 172) > 8;
    if wide {
        l.say(":WAVeform:WIDTh WORD")?;
        d = described(l)?;
    }
    let high_first = i16_at(&d, 34) == 1;
    let screen = l.number(":TIMebase:SCALe?")? * DIVISIONS;
    let piece = (l.number(":WAVeform:MAXPoint?")? as u64 / 8 * 8).max(8);
    let mut line = Line {
        first: delay - screen / 2.0,
        rate: rate_of(dx)?,
        volts: vec![],
        levels: vec![],
        of: n,
    };
    let (gain, offset) = (gain * probe / per_div, offset * probe);
    let mut at = 0;
    while at < n {
        let points = piece.min(n - at);
        l.say(&format!(":WAVeform:STARt {at}"))?;
        l.say(&format!(":WAVeform:POINt {points}"))?;
        // (its header counts points or bytes: fewer than asked for is what there is)
        let size = |points: u64| {
            if logic {
                points.div_ceil(8)
            } else {
                points * (1 + wide as u64)
            }
        };
        let whole = size(points);
        let b = l.block(":WAVeform:DATA?", |said| {
            Ok(if said == points || said == whole {
                whole
            } else if said < whole {
                size(said).min(whole)
            } else {
                return Err(Error::Protocol(format!(
                    "the scope sends {said} for the {points} samples asked for"
                )));
            })
        })?;
        if b.is_empty() {
            break;
        }
        told.on(b.len())?;
        if logic {
            let bits = b.iter().flat_map(|x| (0..8).map(move |k| x >> k & 1));
            line.levels.extend(bits.take(points as usize));
        } else if wide {
            line.volts.extend(b.as_chunks::<2>().0.iter().map(|w| {
                let code = if high_first {
                    i16::from_be_bytes(*w)
                } else {
                    i16::from_le_bytes(*w)
                };
                code as f64 * gain - offset
            }));
        } else {
            line.volts.extend(b.iter().map(|x| *x as i8 as f64 * gain - offset));
        }
        if (b.len() as u64) < whole {
            break;
        }
        at += points;
    }
    Ok(line)
}

impl Device for ScopeDevice {
    fn facts(&self) -> Map<String, Value> {
        let maker = match self.maker {
            Maker::Rigol => "RIGOL",
            Maker::Siglent => "Siglent",
        };
        let mut m = Map::new();
        m.insert("driver".into(), json!("scope"));
        m.insert("model".into(), json!(format!("{maker} {}", self.model)));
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
        self.acquire(&mut l, own as f64 / rate, req, ctl)?;
        // (the memory may be as long as the trigger left it: asked again)
        let s = if self.at.held { s } else { self.state(&mut l)? };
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
        };
        let mut groups = HashMap::new();
        let mut read = |l: &mut Link, id: &str| -> Result<Line> {
            let n = points(id)?;
            let got = match self.maker {
                Maker::Rigol => rigol(l, id, n, &mut groups, &mut told)?,
                Maker::Siglent => siglent(l, id, n, &mut told)?,
            };
            if got.volts.is_empty() && got.levels.is_empty() {
                return Err(Error::Runtime(format!("the scope holds nothing for {id}")));
            }
            Ok(got)
        };
        // the clock is the first line's, its first sample the start: a logic line's where there is one
        let mut chans = vec![];
        let mut short: Vec<String> = vec![];
        let mut clock: Option<(f64, f64, u64)> = None;
        for (k, (name, id)) in logic.iter().chain(&analog).enumerate() {
            let line = read(&mut l, id)?;
            let have = line.levels.len().max(line.volts.len()) as u64;
            let (first, tick, n) = *clock.get_or_insert_with(|| {
                let want = req.samples as f64 / req.rate_hz.max(1) as f64 * line.rate;
                (line.first, line.rate, have.min(want.round().max(1.0) as u64))
            });
            if have < line.of {
                short.push(format!("{id}: {have} of {} samples", line.of));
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
        if req.samples > n {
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
