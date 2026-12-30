//! The connection to a scope: lines of text out, lines and blocks of bytes back. A LeCroy's are put in blocks of its own
//! (VICP), each after a header of 8 bytes: what it is, a version, a number, a spare one, how long it is.

use super::Address;
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};
use wireskein_capture::{Error, Result};

/// How long an answer is waited for: one every model gives, one only some do (then the connection is made anew, so that
/// a late answer is not taken for the next one's), and the next of a block's bytes (a long memory takes a while to be
/// made ready).
pub(super) const ANSWER: Duration = Duration::from_secs(5);
const MAYBE: Duration = Duration::from_millis(800);
const BLOCK: Duration = Duration::from_secs(20);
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
    let s = s.trim();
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

/// A rate from the time between samples, which comes as a rounded number: to six places.
pub(crate) fn rate_of(interval: f64) -> Result<f64> {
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
pub(super) struct Link {
    pub(super) to: (String, u16),
    s: TcpStream,
    got: Vec<u8>,
    /// (a LeCroy's)
    frames: Option<Frames>,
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
    /// LeCroy).
    pub(super) fn to(at: &Address) -> Result<Link> {
        let ports = at.port.map_or(vec![5025, 5555, 4000, VICP], |p| vec![p]);
        let mut why = String::new();
        for wait in DIAL {
            for port in &ports {
                match dial(&at.host, *port, wait) {
                    Ok(s) => {
                        return Ok(Link {
                            to: (at.host.clone(), *port),
                            s,
                            got: vec![],
                            frames: (at.vicp || *port == VICP).then(Frames::default),
                        });
                    }
                    Err(e) => why = e.to_string(),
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
        self.frames.is_some()
    }
    fn lost(&self, e: std::io::Error) -> Error {
        Error::Connection(format!("the scope at {}: {e}", self.to.0))
    }
    pub(super) fn say(&mut self, command: &str) -> Result<()> {
        let line = format!("{command}\n").into_bytes();
        let line = match &mut self.frames {
            Some(f) => f.put(&line),
            None => line,
        };
        self.s.write_all(&line).map_err(|e| self.lost(e))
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
                match &mut self.frames {
                    Some(f) => f.take(&b[..n], &mut self.got).map_err(|e| self.lost(e))?,
                    None => self.got.extend_from_slice(&b[..n]),
                }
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
        got.ok_or_else(|| Error::Timeout(format!("the scope at {} did not answer {query}", self.to.0)))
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
            self.s = dial(&self.to.0, self.to.1, Duration::from_secs(3)).map_err(|e| self.lost(e))?;
            self.got.clear();
            self.frames = self.frames.is_some().then(Frames::default);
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
                l.to.0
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
                let end = Instant::now() + Duration::from_millis(10);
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
