//! Readings from any other program: `readings:tcp:HOST:PORT`, or `readings:-`, WireSkein's own standard input
//! (`my-meter | wireskein capture --source readings:- ...`). The way in for a device WireSkein does not read itself -
//! by Bluetooth, by USB HID, by its maker's library - with a few lines of a script in any language, and no program of
//! the user's run by WireSkein.
//!
//! What it sends is lines of JSON (docs/extending.md §7). The first says what will come:
//!
//! ```json
//! {"format": "wireskein-readings/1", "title": "UT61E", "every_ms": 500, "lines": {"Voltage": "V"}}
//! ```
//!
//! and each line after it a reading of one or more of them, `null` for none (over range); `t`, when it was measured,
//! seconds by any clock of its own (else: when it came); `note`, something worth telling with its time:
//!
//! ```json
//! {"t": 12.5, "Voltage": 3.301}
//! {"note": "OCP"}
//! ```
//!
//! From there on it is a meter's recording (`meter.rs`): a line a quantity, each reading held until the next.

use crate::meter::{Definition, Frame, LinkDef, Meter, Said};
use serde_json::Value;
use std::sync::Mutex;
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::Duration;
use wireskein_capture::clock::Instant;
use wireskein_capture::{Device, Driver, Error, Found, Open, Result};
use wireskein_oep::transport::{self, Transport};

pub const FORMAT: &str = "wireskein-readings/1";

/// How long the first line may take.
const HEADER: Duration = Duration::from_secs(10);
/// No header is longer.
const MOST: usize = 65536;
/// Lines of readings at most.
const LINES: usize = 64;

fn bad(what: impl std::fmt::Display) -> Error {
    Error::Value(format!("readings: {what}"))
}

/// Opened to be asked what it has (`told`), and not captured from yet: a program says its header once.
static HELD: Mutex<Vec<(String, Meter)>> = Mutex::new(vec![]);

fn held() -> std::sync::MutexGuard<'static, Vec<(String, Meter)>> {
    HELD.lock().unwrap_or_else(|e| e.into_inner())
}

/// The first line: what will come.
fn header(text: &str) -> Result<Definition> {
    let no = |e: &str| {
        bad(format!(
            "its first line: {e}: {:?}",
            text.chars().take(120).collect::<String>()
        ))
    };
    let v: Value = serde_json::from_str(text).map_err(|_| no("not JSON"))?;
    match v["format"].as_str() {
        Some(FORMAT) => {}
        Some(_) => return Err(no(&format!("this version reads {FORMAT:?}"))),
        None => return Err(no(&format!("without \"format\": {FORMAT:?}"))),
    }
    let lines = v["lines"].as_object().filter(|l| (1..=LINES).contains(&l.len()));
    let lines = lines.ok_or_else(|| no("\"lines\": {NAME: UNIT}, one or more"))?;
    let mut out = vec![];
    for (name, unit) in lines {
        let fine = |c: char| c.is_alphanumeric() || "_-.+/".contains(c);
        if name.is_empty() || !name.chars().all(fine) || ["t", "note"].contains(&name.as_str()) {
            return Err(no(&format!(
                "a line's name is letters, digits, _ - . + /, not t or note: {name:?}"
            )));
        }
        let unit = unit.as_str().filter(|u| u.chars().count() <= 12);
        let unit = unit.ok_or_else(|| no(&format!("{name}: its unit, a text (\"V\", \"\")")))?;
        out.push((name.clone(), unit.to_string()));
    }
    let every_ms = match &v["every_ms"] {
        Value::Null => 1000,
        n => n
            .as_u64()
            .filter(|n| *n > 0)
            .ok_or_else(|| no("\"every_ms\": above 0"))?,
    };
    Ok(Definition {
        format: FORMAT.into(),
        title: v["title"].as_str().unwrap_or("another program").into(),
        every_ms,
        lines: out,
        start: vec![],
        stop: vec![],
        ask: vec![],
        link: LinkDef {
            baud: 1,
            frame: Frame::N8,
            dtr: true,
            rts: true,
        },
        text: None,
        modbus: None,
        packet: None,
        lcd: None,
        json: true,
        modes: Default::default(),
    })
}

/// A line after the first: its readings (None: it is none).
pub(crate) fn line(text: &str, lines: &[(String, String)]) -> Option<Vec<Said>> {
    let v: Value = serde_json::from_str(text).ok()?;
    let mut out = vec![];
    if let Some(t) = v.get("t") {
        out.push(Said::At(t.as_f64()?));
    }
    for (name, x) in v.as_object()? {
        match (name.as_str(), x) {
            ("t", _) => {}
            ("note", Value::String(n)) => out.push(Said::Note(n.clone())),
            _ if !lines.iter().any(|l| l.0 == *name) => return None,
            (_, Value::Null) => out.push(Said::Value(name.clone(), f64::NAN)),
            (_, Value::Bool(b)) => out.push(Said::Value(name.clone(), f64::from(u8::from(*b)))),
            (_, x) => out.push(Said::Value(name.clone(), x.as_f64()?)),
        }
    }
    Some(out)
}

/// This process's standard input as a link: read on a thread of its own, which ends with it.
fn stdin() -> Transport {
    let (tx, rx) = channel();
    std::thread::spawn(move || {
        use std::io::Read;
        let mut from = std::io::stdin().lock();
        let mut buf = [0u8; 4096];
        while let Ok(n) = from.read(&mut buf) {
            if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
    });
    Transport::from_rx(rx)
}

fn connect(address: &str) -> Result<Meter> {
    let link = match (address, address.strip_prefix("tcp:")) {
        ("-", _) => stdin(),
        (_, Some(to)) => {
            let no = || bad(format!("{address}: tcp:HOST:PORT"));
            let (host, port) = to.rsplit_once(':').ok_or_else(no)?;
            transport::open_tcp(host, port.parse().map_err(|_| no())?)?
        }
        _ => {
            return Err(bad(
                "from where: readings:tcp:HOST:PORT, or readings:- (this program's standard input)",
            ));
        }
    };
    over(link.noted("readings"), address)
}

/// The meter that `link`'s first line tells of.
fn over(link: Transport, address: &str) -> Result<Meter> {
    let (mut early, t0) = (vec![], Instant::now());
    let end = loop {
        if let Some(k) = early.iter().position(|b| *b == b'\n') {
            break k;
        }
        if early.len() > MOST {
            return Err(bad(format!("{address}: no line of JSON comes first ({FORMAT})")));
        }
        match link.rx.recv_timeout(Duration::from_millis(100)) {
            Ok(b) => early.extend(b),
            Err(RecvTimeoutError::Timeout) if t0.elapsed() < HEADER => {}
            Err(RecvTimeoutError::Timeout) => {
                return Err(Error::Timeout(format!(
                    "readings: {address}: nothing came for {} s",
                    HEADER.as_secs()
                )));
            }
            Err(RecvTimeoutError::Disconnected) => {
                return Err(Error::Connection(format!(
                    "readings: {address}: it ended before its first line"
                )));
            }
        }
    };
    let first: Vec<u8> = early.drain(..=end).collect();
    let def = header(String::from_utf8_lossy(&first).trim())?;
    Ok(Meter {
        link,
        name: FORMAT.into(),
        def,
        port: if address == "-" {
            "standard input".into()
        } else {
            address.into()
        },
        early,
    })
}

/// What `address` says it will send; it is kept open for the capture that follows.
pub(crate) fn told(address: &str) -> Result<Definition> {
    let m = connect(address)?;
    let def = m.def.clone();
    held().push((address.into(), m));
    Ok(def)
}

pub struct Readings;

impl Driver for Readings {
    fn kind(&self) -> &'static str {
        "readings"
    }
    fn about(&self) -> &'static str {
        "readings another program sends as lines of JSON (wireskein-readings/1), over TCP or by standard input: a device read by a script of your own"
    }
    fn list(&self) -> Result<Vec<Found>> {
        Ok(vec![])
    }
    fn open(&self, address: &str, _how: &Open) -> Result<Box<dyn Device>> {
        let mut h = held();
        if let Some(k) = h.iter().position(|(a, _)| a == address) {
            return Ok(Box::new(h.remove(k).1));
        }
        drop(h);
        Ok(Box::new(connect(address)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wireskein_capture::{Chan, Ctl, Request};

    const FIRST: &str = "{\"format\": \"wireskein-readings/1\", \"title\": \"mine\", \"every_ms\": 100, \
                         \"lines\": {\"Voltage\": \"V\", \"Light\": \"lx\", \"Door\": \"\"}}\n";

    fn of(text: String) -> Result<Meter> {
        let (tx, rx) = channel();
        for piece in text.as_bytes().chunks(37) {
            tx.send(piece.to_vec()).unwrap();
        }
        drop(tx);
        over(Transport::from_rx(rx), "tcp:test:1")
    }

    #[test]
    fn a_program_that_says_its_own_times() {
        let mut text = FIRST.to_string();
        // (by a clock that began long ago; one over range, one line of something else)
        text += "{\"t\": 1000.0, \"Voltage\": 1.5, \"Light\": 300}\n{\"t\": 1000.1, \"Voltage\": 2.5}\nhello\n";
        text +=
            "{\"t\": 1000.2, \"Voltage\": null, \"Door\": true}\n{\"t\": 1000.3, \"Voltage\": 4, \"note\": \"x\"}\n";
        let mut m = of(text).unwrap();
        let mut req = Request::new(vec![], 100, 1000);
        let lines = ["Voltage", "Light", "Door"];
        req.analog = lines.iter().map(|l| (l.to_string(), l.to_string(), None)).collect();
        let got = m.capture(&req, &Ctl::default()).unwrap();
        let line = |k: usize| match &got.channels[k] {
            Chan::Analog(a) => {
                let v: Vec<f32> = a
                    .data
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|b| f32::from_le_bytes(*b))
                    .collect();
                (a.name.clone(), a.unit, v)
            }
            _ => panic!(),
        };
        let (name, unit, v) = line(0);
        // it ended there: 0.3 s and the last reading, not the ten seconds asked for
        assert!((31..60).contains(&v.len()), "{}", v.len());
        assert_eq!((name.as_str(), unit), ("Voltage", "V"));
        let at = v.iter().position(|x| *x == 1.5).unwrap();
        assert!(
            (v[at + 5], v[at + 15], v[at + 25].is_nan()) == (1.5, 2.5, true),
            "{v:?}"
        );
        assert_eq!(v[at + 30], 4.0);
        assert_eq!(line(1).1, "lx");
        assert_eq!((line(2).0.as_str(), line(2).2[at + 25]), ("Door", 1.0));
        assert_eq!(got.meta["probe"]["notes"][0][1], "x");
        assert!(got.lost.is_empty());
    }

    #[test]
    fn a_first_line_with_a_mistake_says_which() {
        for (from, to, why) in [
            ("readings/1", "readings/9", "this version reads"),
            ("\"Voltage\"", "\"my volts\"", "a line's name"),
            ("\"V\"", "5", "its unit"),
            ("100", "0", "every_ms"),
            ("{\"format\"", "hello", "not JSON"),
        ] {
            let e = of(FIRST.replacen(from, to, 1)).err().unwrap().to_string();
            assert!(e.contains(why), "{e}");
        }
        assert!(of("{".into()).err().unwrap().to_string().contains("ended before"));
    }
}
