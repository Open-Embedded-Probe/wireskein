//! The connection to a scope: lines of text out, lines and blocks of bytes back. A LeCroy's are put in blocks of its own
//! (VICP), each after a header of 8 bytes: what it is, a version, a number, a spare one, how long it is.

use super::message::{self, Message};
use super::{Address, Way};
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};
use wireskein_capture::{Error, Result, talk};

/// How long an answer is waited for: one every model gives, one only some do (then the connection is made anew, so that
/// a late answer is not taken for the next one's), and the next of a block's bytes (a long memory takes a while to be
/// made ready).
pub(super) const ANSWER: Duration = Duration::from_secs(5);
const MAYBE: Duration = Duration::from_millis(800);
const BLOCK: Duration = Duration::from_secs(20);
/// How long nothing more comes once all of a packet has.
const QUIET: Duration = Duration::from_millis(300);
/// How long a port is tried for: all of them once, as a scope near by answers, then again with patience (a port shut
/// by a firewall says nothing).
const DIAL: [Duration; 2] = [Duration::from_millis(700), Duration::from_secs(2)];

/// The port of LeCroy's scopes, and of its header what WireSkein needs: data, the last of an answer; its version.
pub(super) const VICP: u16 = 1861;
const DATA: u8 = 0x80;
const END: u8 = 0x01;
const VERSION: u8 = 1;

/// What comes by VICP: the bytes whose block is not whole, how many of a block are still to come, and whether they are
/// data and an answer's last.
#[derive(Default)]
struct Frames {
    number: u8,
    raw: Vec<u8>,
    left: usize,
    what: u8,
}

impl Frames {
    /// A command as it is sent. The number is never 0.
    fn put(&mut self, line: &[u8]) -> Vec<u8> {
        self.number = self.number % 255 + 1;
        let head = [DATA | END, VERSION, self.number, 0];
        [&head, &(line.len() as u32).to_be_bytes()[..], line].concat()
    }
    /// The answers' own bytes out of what came, a newline after each one's last.
    fn take(&mut self, came: &[u8], got: &mut Vec<u8>) -> std::io::Result<()> {
        self.raw.extend_from_slice(came);
        let mut at = 0;
        loop {
            if self.left == 0 {
                let Some(h) = self.raw.get(at..at + 8) else { break };
                if h[1] != VERSION {
                    return Err(std::io::Error::new(ErrorKind::InvalidData, "it does not speak VICP"));
                }
                self.what = h[0];
                self.left = u32::from_be_bytes([h[4], h[5], h[6], h[7]]) as usize;
                at += 8;
            }
            let n = self.left.min(self.raw.len() - at);
            if self.what & DATA != 0 {
                got.extend_from_slice(&self.raw[at..at + n]);
            }
            (at, self.left) = (at + n, self.left - n);
            if self.left > 0 {
                break;
            }
            if self.what & (DATA | END) == DATA | END {
                got.push(b'\n');
            }
        }
        self.raw.drain(..at);
        Ok(())
    }
}

/// A number as a scope writes it: `1.00E+09`, `10M`, `1.00GSa/s`, `3.58ns`.
pub(super) fn number(s: &str) -> Option<f64> {
    // (Hantek's guide has `1.000e + 00`)
    let s = &s.trim().replace("e + ", "e+").replace("e - ", "e-");
    let is_part = |(k, c): &(usize, char)| {
        let after_e = *k > 0 && matches!(s.as_bytes()[k - 1], b'e' | b'E');
        c.is_ascii_digit() || *c == '.' || matches!(c, 'e' | 'E') || matches!(c, '+' | '-') && (*k == 0 || after_e)
    };
    let end = s.char_indices().take_while(is_part).last().map_or(0, |(k, _)| k + 1);
    let v: f64 = s[..end].parse().ok()?;
    let mut unit = s[end..].trim_start().chars();
    let by = match (unit.next(), unit.next()) {
        (Some('k' | 'K'), _) => 1e3,
        (Some('M'), _) => 1e6,
        (Some('G'), _) => 1e9,
        // (small ones only before seconds and volts: `pts` is no pico)
        (Some('m'), Some('s' | 'S' | 'v' | 'V')) => 1e-3,
        (Some('u' | 'U' | 'µ'), Some('s' | 'S' | 'v' | 'V')) => 1e-6,
        (Some('n' | 'N'), Some('s' | 'S' | 'v' | 'V')) => 1e-9,
        (Some('p' | 'P'), Some('s' | 'S')) => 1e-12,
        _ => 1.0,
    };
    Some(v * by).filter(|v| v.is_finite())
}

/// A rate from the time between samples, which comes as a rounded number: of one that is short but for a float's last
/// digits (51.2 ns) its own, else to six places (0.3333333 ns: 3 GHz).
pub(crate) fn rate_of(interval: f64) -> Result<f64> {
    let places = |v: f64, n: usize| format!("{v:.n$e}").parse::<f64>().unwrap_or(v);
    let short = places(interval, 4);
    let r = if (interval / short - 1.0).abs() < 2e-7 {
        places(1.0 / short, 11)
    } else {
        places(1.0 / interval, 5)
    };
    if !(r.is_finite() && r > 0.0) {
        return Err(Error::Protocol(format!(
            "the scope gives {interval} s between its samples"
        )));
    }
    Ok(r)
}

/// The most of an answer taken at once: of a stream what comes, of a message as much as there may be.
const ROOM: [usize; 2] = [1 << 16, if cfg!(test) { 100_000 } else { 4 << 20 }];

/// What carries it.
enum Wire {
    /// a stream, and a LeCroy's blocks on it
    Net(TcpStream, Option<Frames>),
    Message(Box<dyn Message>),
}

/// The connection, its answers read as they come.
pub(super) struct Link {
    /// where it is, as a message says it
    name: String,
    /// (of the network's)
    pub(super) port: Option<u16>,
    pub(super) way: Way,
    wire: Wire,
    got: Vec<u8>,
    room: Vec<u8>,
    /// a question by message whose answer has not come to its end: nothing else is to be read
    asked: bool,
}

impl Drop for Link {
    fn drop(&mut self) {
        // (an answer left half read would be the next program's)
        if let (true, Wire::Message(m)) = (self.asked, &mut self.wire) {
            m.clear();
        }
    }
}

fn no_number(query: &str, s: &str) -> Error {
    Error::Protocol(format!("the scope answers {query} with {s:?}, no number"))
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
    /// To the address's port, or to those the makers use (5025 most of them, 5555 RIGOL, 4000 Tektronix, 1861
    /// LeCroy); or to the instrument on USB.
    pub(super) fn to(at: &Address) -> Result<Link> {
        let link = |port, way, wire| Link {
            name: at.host.clone(),
            port,
            way,
            wire,
            got: vec![],
            room: vec![],
            asked: false,
        };
        let by = match &at.way {
            Way::Net => None,
            Way::Usb(serial) => Some(message::one(serial)?.at),
            Way::Message(by) => Some(by.clone()),
        };
        if let Some(by) = by {
            talk::note("scope", &format!("by {by:?}"));
            let m = message::open(&by)?;
            return Ok(link(None, Way::Message(by), Wire::Message(m)));
        }
        let ports = at.port.map_or(vec![5025, 5555, 4000, VICP], |p| vec![p]);
        let mut why = String::new();
        for wait in DIAL {
            for port in &ports {
                match dial(&at.host, *port, wait) {
                    Ok(s) => {
                        talk::note("scope", &format!("port {port}: connected"));
                        let frames = (at.vicp || *port == VICP).then(Frames::default);
                        return Ok(link(Some(*port), Way::Net, Wire::Net(s, frames)));
                    }
                    Err(e) => {
                        talk::note("scope", &format!("port {port}: {e}"));
                        why = e.to_string();
                    }
                }
            }
        }
        let ports: Vec<String> = ports.iter().map(|p| p.to_string()).collect();
        Err(Error::Connection(format!(
            "scope:{}: no answer on port {} ({why}): is it on the network, with its LAN control on?",
            at.host,
            ports.join(" or ")
        )))
    }
    /// Whether it is spoken to by VICP.
    pub(super) fn framed(&self) -> bool {
        matches!(self.wire, Wire::Net(_, Some(_)))
    }
    fn lost(&self, e: std::io::Error) -> Error {
        Error::Connection(format!("the scope at {}: {e}", self.name))
    }
    pub(super) fn say(&mut self, command: &str) -> Result<()> {
        let line = format!("{command}\n").into_bytes();
        talk::sent("scope", &line);
        self.asked = command.contains('?');
        let sent = match &mut self.wire {
            Wire::Net(s, Some(f)) => s.write_all(&f.put(&line)),
            Wire::Net(s, None) => s.write_all(&line),
            Wire::Message(m) => m.write(&line),
        };
        sent.map_err(|e| self.lost(e))
    }
    /// More of what it sends, waited for until `end`: false when nothing came by then.
    fn more(&mut self, end: Instant) -> Result<bool> {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(false);
        }
        let before = self.got.len();
        let came = match &mut self.wire {
            Wire::Net(s, frames) => {
                self.room.resize(ROOM[0], 0);
                let came = s.set_read_timeout(Some(left)).and_then(|()| s.read(&mut self.room));
                match (came, frames) {
                    (Ok(0), _) => Err(ErrorKind::UnexpectedEof.into()),
                    (Ok(n), Some(f)) => f.take(&self.room[..n], &mut self.got),
                    (Ok(n), None) => {
                        self.got.extend_from_slice(&self.room[..n]);
                        Ok(())
                    }
                    (Err(e), _) => Err(e),
                }
            }
            // (an instrument asked for more than there is takes it ill)
            Wire::Message(_) if !self.asked => return Ok(false),
            Wire::Message(m) => {
                self.room.resize(ROOM[1], 0);
                m.read(&mut self.room, left).map(|(n, end)| {
                    self.got.extend_from_slice(&self.room[..n]);
                    if end {
                        // (some end theirs without a newline)
                        self.got.push(b'\n');
                        self.asked = false;
                    }
                })
            }
        };
        match came {
            Ok(()) => {
                talk::came("scope", self.got.get(before..).unwrap_or_default());
                Ok(true)
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => Ok(false),
            Err(e) if e.kind() == ErrorKind::Interrupted => Ok(true),
            Err(e) => Err(self.lost(e)),
        }
    }
    /// The answer of a line to `query`; None: none came in `wait`.
    pub(super) fn answer(&mut self, query: &str, wait: Duration) -> Result<Option<String>> {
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
    pub(super) fn ask(&mut self, query: &str) -> Result<String> {
        let got = self.answer(query, ANSWER)?;
        got.ok_or_else(|| Error::Timeout(format!("the scope at {} did not answer {query}", self.name)))
    }
    pub(super) fn number(&mut self, query: &str) -> Result<f64> {
        let s = self.ask(query)?;
        number(&s).ok_or_else(|| no_number(query, &s))
    }
    /// The answer without what it is an answer to, which some write before it (`C1:VDIV 5.00E-01V`).
    pub(super) fn bare(&mut self, query: &str) -> Result<String> {
        let s = self.ask(query)?;
        Ok(s.rsplit(' ').next().unwrap_or_default().to_string())
    }
    /// The number in such an answer.
    pub(super) fn bare_number(&mut self, query: &str) -> Result<f64> {
        let s = self.bare(query)?;
        number(&s).ok_or_else(|| no_number(query, &s))
    }
    /// An answer only some models give (None: it stays silent, and the connection is made anew).
    pub(super) fn maybe(&mut self, query: &str) -> Result<Option<String>> {
        let got = self.answer(query, MAYBE)?;
        if got.is_none() {
            talk::note("scope", "no answer");
            let again = match &mut self.wire {
                Wire::Net(s, frames) => {
                    let port = self.port.unwrap_or_default();
                    dial(&self.name, port, Duration::from_secs(3)).map(|new| {
                        *s = new;
                        *frames = frames.is_some().then(Frames::default);
                    })
                }
                Wire::Message(m) => {
                    m.clear();
                    Ok(())
                }
            };
            again.map_err(|e| self.lost(e))?;
            self.got.clear();
            self.asked = false;
        }
        Ok(got)
    }
    /// A block (`#9000001000` and its bytes): how many there are is `bytes` of the number in its header, which some
    /// give in points.
    pub(super) fn block(&mut self, query: &str, bytes: impl Fn(u64) -> Result<u64>) -> Result<Vec<u8>> {
        self.after(query, None, bytes).map(|got| got.1)
    }
    /// A block with words of its own before it, which end with `mark`: the words, and the block.
    pub(super) fn headed(&mut self, query: &str, mark: &str) -> Result<(String, Vec<u8>)> {
        self.after(query, Some(mark), Ok)
    }
    /// One packet of an answer in packets that begin with `#9` and do not say how long they are: what comes until it is
    /// quiet, with the newlines it ends with.
    pub(super) fn unsaid(&mut self, query: &str) -> Result<Vec<u8>> {
        self.say(query)?;
        let net = matches!(self.wire, Wire::Net(..));
        loop {
            while self.got.first().is_some_and(|b| matches!(b, b'\n' | b'\r')) {
                self.got.remove(0);
            }
            if self.got.len() >= 2 && !self.got.starts_with(b"#9") {
                return Err(Error::Protocol(format!(
                    "the scope answers {query} with no packet of samples"
                )));
            }
            let some = if net { self.got.len() >= 2 } else { !self.asked };
            if some && !(net && self.more(Instant::now() + QUIET)?) {
                return Ok(std::mem::take(&mut self.got));
            }
            if !some && !self.more(Instant::now() + BLOCK)? {
                return Err(Error::Timeout(format!(
                    "the scope at {} did not answer {query} to its end",
                    self.name
                )));
            }
        }
    }
    /// One packet of an answer in packets, each of which begins with `#9` and nine digits of a length (Hantek's): with
    /// those. What the length counts its guide does not say: of the first two what comes until it is quiet is taken,
    /// and `over`, how many bytes came beyond it, holds for the rest.
    pub(super) fn packet(&mut self, query: &str, over: &mut Vec<usize>) -> Result<Vec<u8>> {
        self.say(query)?;
        let net = matches!(self.wire, Wire::Net(..));
        let mut long = None;
        loop {
            while self.got.first().is_some_and(|b| matches!(b, b'\n' | b'\r')) {
                self.got.remove(0);
            }
            if long.is_none() && self.got.len() >= 11 {
                let n = std::str::from_utf8(&self.got[2..11])
                    .ok()
                    .and_then(|n| n.trim().parse::<usize>().ok());
                let n = n.filter(|_| self.got.starts_with(b"#9"));
                long =
                    Some(n.ok_or_else(|| {
                        Error::Protocol(format!("the scope answers {query} with no packet of samples"))
                    })?);
            }
            let need = long.map(|n| n + if over.len() > 1 { over[1] } else { 0 });
            let whole = if net {
                need.is_some_and(|n| self.got.len() >= n)
            } else {
                !self.asked
            };
            if whole {
                break;
            }
            if !self.more(Instant::now() + BLOCK)? {
                return Err(Error::Timeout(format!(
                    "the scope at {} did not answer {query} to its end",
                    self.name
                )));
            }
        }
        let long = long.ok_or_else(|| Error::Protocol(format!("the scope answers {query} with no samples")))?;
        if net && over.len() < 2 {
            while self.more(Instant::now() + QUIET)? {}
        }
        let mut got = std::mem::take(&mut self.got);
        over.push(got.len().saturating_sub(long));
        // (a newline that ends a message is no sample, nor the one put after it over USB: beyond a header's length)
        let beyond = |n: usize| [0, 11, 29, 128].contains(&n);
        let more = got.len().saturating_sub(long);
        let ends = got.iter().rev().take_while(|b| **b == b'\n').count().min(more).min(2);
        if !beyond(more)
            && let Some(k) = (1..=ends).find(|k| beyond(more - k))
        {
            got.truncate(got.len() - k);
        }
        Ok(got)
    }
    fn after(
        &mut self,
        query: &str,
        mark: Option<&str>,
        bytes: impl Fn(u64) -> Result<u64>,
    ) -> Result<(String, Vec<u8>)> {
        self.say(query)?;
        // (its beginning is looked for only until it is found: of what came, from here on)
        let mut words = mark.is_none().then_some(0);
        let silent = |l: &Link| {
            Error::Timeout(format!(
                "the scope at {} did not answer {query}: a model of other commands than this reads?",
                l.name
            ))
        };
        let mut head = None;
        loop {
            if let (None, Some(m)) = (words, mark) {
                let at = self.got.windows(m.len()).position(|w| w == m.as_bytes());
                words = at.map(|k| k + m.len());
            }
            if head.is_none()
                && let Some(from) = words
                && let Some(k) = self.got[from..].iter().position(|b| *b == b'#').map(|k| from + k)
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
                let said = String::from_utf8_lossy(&self.got[..words.unwrap_or(0)]).into_owned();
                self.got.drain(..from + n);
                // what ends it is a newline or two: anything else, and what was read is not what was thought
                // (a message's end is known, and waited for)
                let wait = match self.wire {
                    Wire::Net(..) => Duration::from_millis(10),
                    Wire::Message(_) => ANSWER,
                };
                let end = Instant::now() + wait;
                while self.more(end)? {}
                if self.got.iter().any(|b| !matches!(b, b'\n' | b'\r')) {
                    return Err(Error::Protocol(format!(
                        "the scope sends more for {query} than the {n} bytes expected"
                    )));
                }
                self.got.clear();
                return Ok((said, data));
            }
            if !self.more(Instant::now() + BLOCK)? {
                return Err(silent(self));
            }
        }
    }
}
