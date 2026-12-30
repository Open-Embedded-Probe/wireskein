//! A WebSocket (RFC 6455) as a client, as much of one as a maker's own server on this computer or the local network
//! needs: no TLS, no extensions, a message at a time.

use std::io::{ErrorKind, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};
use wireskein_capture::talk;

/// The RFC's own example of a key and what a server makes of it: the key is not a secret, it tells a WebSocket server
/// from another one.
const KEY: &str = "dGhlIHNhbXBsZSBub25jZQ==";
const ACCEPT: &str = "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=";
/// The longest message taken.
const LONGEST: usize = 1 << 28;

const TEXT: u8 = 1;
const BINARY: u8 = 2;
const CLOSE: u8 = 8;
const PING: u8 = 9;
const PONG: u8 = 10;

#[derive(Debug, PartialEq)]
pub(crate) enum Message {
    Text(String),
    Binary(Vec<u8>),
}

#[derive(Debug)]
pub(crate) enum Broken {
    /// nothing answers there
    Unreachable(String),
    /// what answers is no such server, or breaks the protocol
    Other(String),
    /// it ended the connection
    Closed,
}

type Result<T> = std::result::Result<T, Broken>;

pub(crate) struct Socket {
    s: TcpStream,
    got: Vec<u8>,
    /// the pieces of a message come so far, and its kind
    part: Option<(u8, Vec<u8>)>,
    sent: u32,
}

impl Socket {
    pub(crate) fn connect(host: &str, port: u16, wait: Duration) -> Result<Socket> {
        let no = |e: std::io::Error| Broken::Unreachable(e.to_string());
        let mut last = std::io::Error::new(ErrorKind::NotFound, "no address of that name");
        let mut found = None;
        for at in (host, port).to_socket_addrs().map_err(no)? {
            match TcpStream::connect_timeout(&at, wait) {
                Ok(s) => {
                    found = Some(s);
                    break;
                }
                Err(e) => last = e,
            }
        }
        let s = found.ok_or_else(|| no(last))?;
        let _ = s.set_nodelay(true);
        let mut w = Socket {
            s,
            got: vec![],
            part: None,
            sent: 0,
        };
        let at = if host.contains(':') {
            format!("[{host}]")
        } else {
            host.to_string()
        };
        let ask = format!(
            "GET / HTTP/1.1\r\nHost: {at}:{port}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
             Sec-WebSocket-Key: {KEY}\r\nSec-WebSocket-Version: 13\r\n\r\n"
        );
        w.s.write_all(ask.as_bytes()).map_err(|_| Broken::Closed)?;
        let end = Instant::now() + wait.max(Duration::from_secs(2));
        let head = loop {
            if let Some(k) = w.got.windows(4).position(|x| x == b"\r\n\r\n") {
                break String::from_utf8_lossy(&w.got.drain(..k + 4).collect::<Vec<u8>>()).into_owned();
            }
            if w.got.len() > 1 << 16 || !w.more(end)? {
                return Err(Broken::Other("it does not answer as a WebSocket server".into()));
            }
        };
        let mut lines = head.lines();
        let is = lines.next().is_some_and(|l| l.split(' ').nth(1) == Some("101"));
        let accepted = lines
            .filter_map(|l| l.split_once(':'))
            .any(|(k, v)| k.trim().eq_ignore_ascii_case("sec-websocket-accept") && v.trim() == ACCEPT);
        if is && accepted {
            Ok(w)
        } else {
            Err(Broken::Other("it is no WebSocket server".into()))
        }
    }

    /// More bytes, waited for until `end`: false when none came by then.
    fn more(&mut self, end: Instant) -> Result<bool> {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(false);
        }
        self.s.set_read_timeout(Some(left)).map_err(|_| Broken::Closed)?;
        let mut b = [0u8; 1 << 16];
        match self.s.read(&mut b) {
            Ok(0) => Err(Broken::Closed),
            Ok(n) => {
                self.got.extend_from_slice(&b[..n]);
                Ok(true)
            }
            Err(e) if matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut) => Ok(false),
            Err(e) if e.kind() == ErrorKind::Interrupted => Ok(true),
            Err(_) => Err(Broken::Closed),
        }
    }

    fn send(&mut self, kind: u8, b: &[u8]) -> Result<()> {
        // (a client's bytes are masked, by a mask that is not the same each time)
        self.sent = self.sent.wrapping_add(1);
        let mask = self.sent.wrapping_mul(0x9E37_79B9).to_be_bytes();
        let mut f = vec![0x80 | kind];
        match b.len() {
            n @ 0..=125 => f.push(0x80 | n as u8),
            n @ 126..=0xFFFF => {
                f.push(0x80 | 126);
                f.extend((n as u16).to_be_bytes());
            }
            n => {
                f.push(0x80 | 127);
                f.extend((n as u64).to_be_bytes());
            }
        }
        f.extend(mask);
        f.extend(b.iter().zip(mask.iter().cycle()).map(|(x, m)| x ^ m));
        self.s.write_all(&f).map_err(|_| Broken::Closed)
    }
    pub(crate) fn say(&mut self, text: &str) -> Result<()> {
        talk::sent("ikalogic", text.as_bytes());
        self.send(TEXT, text.as_bytes())
    }

    /// The frame at the head of what came: its last bit, its kind and its bytes, once it is whole.
    fn frame(&mut self) -> Result<Option<(bool, u8, Vec<u8>)>> {
        let g = &self.got;
        let (Some(&a), Some(&b)) = (g.first(), g.get(1)) else {
            return Ok(None);
        };
        if a & 0x70 != 0 || b & 0x80 != 0 {
            return Err(Broken::Other("its frames are not a server's".into()));
        }
        let (from, len) = match b {
            126 => (4, g.get(2..4).map(|x| x.iter().fold(0u64, |n, x| n << 8 | *x as u64))),
            127 => (10, g.get(2..10).map(|x| x.iter().fold(0u64, |n, x| n << 8 | *x as u64))),
            n => (2, Some(n as u64)),
        };
        let Some(len) = len else { return Ok(None) };
        if len > LONGEST as u64 {
            return Err(Broken::Other(format!("a message of {len} bytes")));
        }
        let to = from + len as usize;
        if g.len() < to {
            return Ok(None);
        }
        let b = g[from..to].to_vec();
        self.got.drain(..to);
        Ok(Some((a & 0x80 != 0, a & 0x0F, b)))
    }

    /// The next message; None: none in `wait`.
    pub(crate) fn next(&mut self, wait: Duration) -> Result<Option<Message>> {
        let end = Instant::now() + wait;
        loop {
            while let Some((last, kind, b)) = self.frame()? {
                match kind {
                    CLOSE => return Err(Broken::Closed),
                    PING => self.send(PONG, &b)?,
                    PONG => {}
                    0..=2 => {
                        let (kind, whole) = match (kind, self.part.take()) {
                            (0, Some((k, mut p))) => {
                                p.extend_from_slice(&b);
                                (k, p)
                            }
                            (TEXT | BINARY, None) => (kind, b),
                            _ => return Err(Broken::Other("its messages come in no order".into())),
                        };
                        if whole.len() > LONGEST {
                            return Err(Broken::Other("a message without an end".into()));
                        }
                        if last {
                            talk::came("ikalogic", &whole);
                        }
                        if !last {
                            self.part = Some((kind, whole));
                        } else if kind == TEXT {
                            let text = String::from_utf8(whole);
                            return text
                                .map(|t| Some(Message::Text(t)))
                                .map_err(|_| Broken::Other("a text that is none".into()));
                        } else {
                            return Ok(Some(Message::Binary(whole)));
                        }
                    }
                    k => return Err(Broken::Other(format!("a frame of kind {k}"))),
                }
            }
            if !self.more(end)? {
                return Ok(None);
            }
        }
    }
}

impl Drop for Socket {
    fn drop(&mut self) {
        let _ = self.send(CLOSE, &1000u16.to_be_bytes());
    }
}
