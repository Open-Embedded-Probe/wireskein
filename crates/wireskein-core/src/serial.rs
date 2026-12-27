//! What the messages on a UART say (Python's `_engine/analyzers/serial.py`): Modbus RTU's requests and answers
//! (`modbus`), a GPS's sentences (`nmea`), MIDI (`midi`). Each message with its first and last tick and in words.

use crate::pulse::hex;
use serde_json::{Value, json};

pub fn spaced(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect::<Vec<_>>().join(" ")
}

/// A message's last tick: its last character's (from `s`, `cs` ticks long).
pub fn last(s: i64, cs: f64) -> i64 {
    (s as f64 + cs) as i64 - 1
}

// ---------------- Modbus RTU ----------------

/// A message: its first tick, its last, its bytes with their CRC.
pub type Message<'a> = (i64, i64, &'a [u8]);

const MOST: usize = 16; // values written in a message's words at most

fn reads(f: u8) -> Option<&'static str> {
    Some(match f {
        1 => "coils",
        2 => "discrete inputs",
        3 => "holding registers",
        4 => "input registers",
        _ => return None,
    })
}

fn others(f: u8) -> String {
    match f {
        7 => "read exception status",
        8 => "diagnostics",
        11 => "read event counter",
        12 => "read event log",
        17 => "report server ID",
        20 => "read file record",
        21 => "write file record",
        24 => "read FIFO queue",
        43 => "read device identification",
        _ => return format!("function {f}"),
    }
    .into()
}

fn error(code: u8) -> String {
    let name = match code {
        1 => "illegal function",
        2 => "illegal data address",
        3 => "illegal data value",
        4 => "device failure",
        5 => "acknowledge",
        6 => "device busy",
        8 => "memory parity error",
        10 => "gateway path unavailable",
        11 => "gateway target does not answer",
        _ => return format!("error {code}"),
    };
    format!("error {code}, {name}")
}

fn w(p: &[u8], at: usize) -> usize {
    (p[at] as usize) << 8 | p[at + 1] as usize
}

fn span(what: &str, first: usize, n: usize) -> String {
    if n == 1 {
        format!("{} {first}", &what[..what.len() - 1])
    } else {
        format!("{what} {first} to {}", first + n - 1)
    }
}

fn list(v: &[usize]) -> String {
    let shown: Vec<String> = v.iter().take(MOST).map(|x| x.to_string()).collect();
    shown.join(", ") + if v.len() > MOST { ", ..." } else { "" }
}

fn words(b: &[u8]) -> Vec<usize> {
    b.as_chunks::<2>().0.iter().map(|x| w(x, 0)).collect()
}

fn bits(b: &[u8], n: usize) -> Vec<usize> {
    (0..n).map(|i| (b[i / 8] >> (i % 8) & 1) as usize).collect()
}

/// The bytes a read's answer has.
fn wanted(f: u8, p: &[u8]) -> usize {
    if f < 3 { w(p, 2).div_ceil(8) } else { 2 * w(p, 2) }
}

/// Whether a function's bytes have the shape of a request, and of an answer.
fn shape(f: u8, p: &[u8]) -> (bool, bool) {
    let n = p.len();
    let counted = |even: bool| n >= 2 && n == 1 + p[0] as usize && (!even || p[0].is_multiple_of(2));
    match f {
        1..=4 => {
            let most = if f < 3 { 2000 } else { 125 };
            (n == 4 && (1..=most).contains(&w(p, 2)), counted(f > 2))
        }
        5 | 6 => (n == 4, n == 4),
        15 | 16 => (
            n >= 6 && n == 5 + p[4] as usize && p[4] as usize == wanted(if f == 15 { 1 } else { 3 }, p),
            n == 4,
        ),
        22 => (n == 6, n == 6),
        23 => (
            n >= 11 && n == 9 + p[8] as usize && p[8] as usize == 2 * w(p, 6),
            n >= 3 && counted(true),
        ),
        _ => (false, false),
    }
}

fn request(f: u8, p: &[u8]) -> String {
    let (a, v) = (w(p, 0), w(p, 2));
    match f {
        5 => format!("write coil {a} {}", if p[2] != 0 { "on" } else { "off" }),
        6 => format!("write register {a} = {v}"),
        15 => format!("write {} = {}", span("coils", a, v), list(&bits(&p[5..], v))),
        16 => format!("write {} = {}", span("registers", a, v), list(&words(&p[5..]))),
        22 => format!("mask register {a}: and 0x{v:04x}, or 0x{:04x}", w(p, 4)),
        23 => format!(
            "read {}, write {} = {}",
            span("registers", a, v),
            span("registers", w(p, 4), w(p, 6)),
            list(&words(&p[9..]))
        ),
        _ => format!("read {}", span(reads(f).unwrap_or("registers"), a, v)),
    }
}

fn answer(f: u8, p: &[u8], asked: Option<&[u8]>) -> String {
    if f == 23 || reads(f).is_some() {
        let what = reads(f).unwrap_or("registers");
        let asked = asked.filter(|a| wanted(f, a) == p[0] as usize);
        let v = if f < 3 {
            bits(&p[1..], asked.map_or(8 * p[0] as usize, |a| w(a, 2)))
        } else {
            words(&p[1..])
        };
        let what = asked.map_or(what.to_string(), |a| span(what, w(a, 0), w(a, 2)));
        return format!("{what} = {}", list(&v));
    }
    let a = w(p, 0);
    if f == 22 {
        return format!("register {a} masked");
    }
    let what = if matches!(f, 5 | 15) { "coils" } else { "registers" };
    format!("{} written", span(what, a, if f > 6 { w(p, 2) } else { 1 }))
}

fn refused(b: &[u8]) -> bool {
    b[1] & 0x80 != 0 && b.len() == 5
}

/// Messages in words. A request and an answer may look alike (a write of one register is answered by itself): what else
/// the line carries tells, else the one after a request is its answer.
pub fn modbus(ms: &[Message]) -> Vec<Value> {
    let body = |b: &'_ [u8]| -> std::ops::Range<usize> { 2..b.len() - 2 };
    let shapes: Vec<(bool, bool)> = (ms.iter())
        .map(|(_, _, b)| {
            if refused(b) {
                (false, true)
            } else {
                shape(b[1], &b[body(b)])
            }
        })
        .collect();
    let (asks, answers) = (shapes.contains(&(true, false)), shapes.contains(&(false, true)));
    // (the last request, while it is not answered)
    let mut asked: Option<(u8, u8, &[u8])> = None;
    let mut out = vec![];
    for (&(s, e, b), &(req, ans)) in ms.iter().zip(&shapes) {
        let (unit, f, p) = (b[0], b[1], &b[body(b)]);
        let mut it = json!({"s": s, "e": e, "unit": unit, "function": f & 0x7F});
        let mine = asked.filter(|a| (a.0, a.1) == (unit, f & 0x7F)).map(|a| a.2);
        let mut answered = false;
        let said = if refused(b) {
            answered = true;
            it["kind"] = "answer".into();
            it["error"] = p[0].into();
            error(p[0])
        } else if req || ans {
            answered = if !(req && ans) {
                ans
            } else if f < 3 {
                mine.is_some_and(|m| wanted(f, m) == p[0] as usize)
            } else if asks == answers {
                mine == Some(p)
            } else {
                answers
            };
            it["kind"] = if answered { "answer" } else { "request" }.into();
            if answered { answer(f, p, mine) } else { request(f, p) }
        } else if p.is_empty() {
            others(f)
        } else {
            format!("{}: {}", others(f), spaced(p))
        };
        if answered {
            asked = None;
        } else if req {
            asked = Some((unit, f, p));
        }
        it["bytes"] = hex(b).into();
        it["text"] = format!("unit {unit}: {said}").into();
        out.push(it);
    }
    out
}

// ---------------- NMEA 0183 ----------------

fn digits(x: &str) -> bool {
    !x.is_empty() && x.bytes().all(|c| c.is_ascii_digit())
}

fn number(x: &str) -> Option<f64> {
    (x.matches('.').count() <= 1 && digits(&x.replacen('.', "", 1)))
        .then(|| x.parse().ok())
        .flatten()
}

/// A number without the zeros before it.
fn plain(x: &str) -> String {
    let y = x.trim_start_matches('0');
    if y.starts_with(|c: char| c.is_ascii_digit()) {
        y.into()
    } else if x.starts_with('0') {
        format!("0{y}")
    } else {
        x.into()
    }
}

fn clock(x: &str) -> Option<String> {
    let t = x.get(..6).filter(|t| digits(t) && x.is_ascii())?;
    Some(format!("{}:{}:{}", &t[..2], &t[2..4], &t[4..]))
}

/// Latitude and longitude (degrees and minutes run together, 4807.038) in degrees.
fn place(f: &[&str]) -> Option<String> {
    let one = |v: &str, side: &str| {
        let x = number(v).filter(|_| ["N", "S", "E", "W"].contains(&side))?;
        let whole = (x / 100.0).trunc();
        Some(format!("{:.5} {side}", whole + (x - 100.0 * whole) / 60.0))
    };
    Some(format!("{} {}", one(f[0], f[1])?, one(f[2], f[3])?))
}

/// A sentence in words: where, when, how sure; one not known, as it is.
pub fn nmea(body: &str) -> String {
    let mut f: Vec<&str> = body.split(',').collect();
    let kind = if f[0].chars().count() == 5 {
        f[0].char_indices().nth(2).map_or("", |(i, _)| &f[0][i..])
    } else {
        ""
    };
    if f.len() < 15 {
        f.resize(15, "");
    }
    let with = |place: &Option<String>, v: &str, unit: &str| {
        if place.is_some() && !v.is_empty() {
            format!(", {} {unit}", plain(v))
        } else {
            String::new()
        }
    };
    let or_none = |p: &Option<String>| p.clone().unwrap_or("no fix".into());
    match (kind, clock(f[1])) {
        ("GGA", Some(at)) => {
            let p = (!matches!(f[6], "" | "0")).then(|| place(&f[2..6])).flatten();
            let n = Some(plain(f[7])).filter(|n| !n.is_empty()).unwrap_or("0".into());
            format!("GGA {at} {}, {n} satellites{}", or_none(&p), with(&p, f[9], "m"))
        }
        ("RMC", Some(at)) => {
            let d = f[9];
            let day = if d.len() == 6 && digits(d) {
                format!("20{}-{}-{} ", &d[4..], &d[2..4], &d[..2])
            } else {
                String::new()
            };
            let p = (f[2] == "A").then(|| place(&f[3..7])).flatten();
            format!("RMC {day}{at} {}{}", or_none(&p), with(&p, f[7], "knots"))
        }
        ("GSV", _) if !f[3].is_empty() => format!("GSV {} of {}, {} satellites in view", f[2], f[1], plain(f[3])),
        ("GSA", _) if f[2] == "1" => "GSA no fix".into(),
        ("GSA", _) if matches!(f[2], "2" | "3") => format!("GSA {}D fix", f[2]),
        ("VTG", _) if !f[7].is_empty() => format!("VTG {} km/h", plain(f[7])),
        _ => body.into(),
    }
}

// ---------------- MIDI ----------------

const MIDI_BAUD: f64 = 31250.0;
const MIDI_OFF: f64 = 0.03;
pub const MIDI_LEAST: f64 = 0.8; // of the messages, whole ones at least
const NOTES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];

pub fn is_midi(baud: f64) -> bool {
    (baud / MIDI_BAUD - 1.0).abs() <= MIDI_OFF
}

fn control(n: u8) -> Option<&'static str> {
    Some(match n {
        0 => "bank",
        1 => "modulation",
        2 => "breath",
        4 => "foot",
        5 => "portamento time",
        6 => "data entry",
        7 => "volume",
        8 => "balance",
        10 => "pan",
        11 => "expression",
        32 => "bank, low",
        64 => "sustain",
        65 => "portamento",
        66 => "sostenuto",
        67 => "soft pedal",
        98 => "NRPN, low",
        99 => "NRPN, high",
        100 => "RPN, low",
        101 => "RPN, high",
        120 => "all sound off",
        121 => "reset controllers",
        123 => "all notes off",
        _ => return None,
    })
}

fn real_time(x: u8) -> Option<&'static str> {
    Some(match x {
        0xF8 => "clock",
        0xFA => "start",
        0xFB => "continue",
        0xFC => "stop",
        0xFE => "active sensing",
        0xFF => "reset",
        _ => return None,
    })
}

/// The data bytes a message has after its first.
fn follow(x: u8) -> usize {
    match x {
        0xF6 => 0,
        0xF1 | 0xF3 | 0xC0..=0xDF => 1,
        _ => 2,
    }
}

fn midi_said(b: &[u8]) -> String {
    let (k, d) = (b[0], &b[1..]);
    let both = |d: &[u8]| d[0] as i64 | (d[1] as i64) << 7;
    match k {
        0xF0 => {
            let said = if d.is_empty() {
                String::new()
            } else {
                format!(": {}", spaced(&d[..d.len().min(MOST)]))
            };
            let more = if d.len() > MOST { " ..." } else { "" };
            return format!("system exclusive, {} bytes{said}{more}", d.len());
        }
        0xF1 => return format!("time code {:02x}", d[0]),
        0xF2 => return format!("song position {}", both(d)),
        0xF3 => return format!("song {}", d[0]),
        0xF6 => return "tune request".into(),
        _ => {}
    }
    let note = format!("{}{}", NOTES[d[0] as usize % 12], d[0] as i64 / 12 - 1);
    let said = match k >> 4 {
        8 => format!("{note} off"),
        9 if d[1] == 0 => format!("{note} off"),
        9 => format!("{note} on, velocity {}", d[1]),
        10 => format!("{note} pressure {}", d[1]),
        11 => {
            let name = control(d[0]).map_or(String::new(), |n| format!(" ({n})"));
            format!("control {}{name} = {}", d[0], d[1])
        }
        12 => format!("program {}", d[0]),
        13 => format!("pressure {}", d[0]),
        _ => format!("pitch bend {:+}", both(d) - 8192),
    };
    format!("ch {} {said}", (k & 15) + 1)
}

/// MIDI's messages in a line's bytes (`st`: their ticks, `cs`: a character's): each in words, and how many bytes fit
/// none. A message like the one before may leave its first byte out; a clock may come inside another.
pub fn midi(v: &[u8], st: &[i64], cs: f64) -> (Vec<Value>, usize) {
    let (mut out, mut bad): (Vec<(i64, Value)>, usize) = (vec![], 0);
    let (mut cur, mut first, mut running, mut seen): (Vec<u8>, i64, u8, bool) = (vec![], 0, 0, false);
    let mut told = |s: i64, k: usize, b: &[u8], text: String| {
        let mut m = json!({"s": s, "e": last(st[k], cs), "bytes": hex(b), "text": text});
        if b[0] < 0xF0 {
            m["channel"] = ((b[0] & 15) + 1).into();
        }
        out.push((s, m));
    };
    for (k, &x) in v.iter().enumerate() {
        if x >= 0xF8 {
            match real_time(x) {
                Some(name) => told(st[k], k, &[x], name.into()),
                None => bad += 1,
            }
            continue;
        }
        if x == 0xF7 {
            if cur.first() == Some(&0xF0) {
                let said = midi_said(&cur);
                cur.push(x);
                told(first, k, &cur, said);
            } else {
                bad += usize::from(seen);
            }
            cur.clear();
            running = 0;
            continue;
        }
        if x >= 0x80 {
            bad += usize::from(!cur.is_empty());
            (seen, first, running) = (true, st[k], if x < 0xF0 { x } else { 0 });
            cur = vec![x];
            if matches!(x, 0xF4 | 0xF5) {
                bad += 1;
                cur.clear();
            }
        } else if !cur.is_empty() {
            cur.push(x);
        } else if running != 0 {
            cur = vec![running, x];
            first = st[k];
        } else {
            // (before the first: a message begun before the recording)
            bad += usize::from(seen);
            continue;
        }
        if cur.first().is_some_and(|&c| c != 0xF0 && cur.len() == 1 + follow(c)) {
            told(first, k, &cur, midi_said(&cur));
            cur.clear();
        }
    }
    out.sort_by_key(|m| m.0);
    (out.into_iter().map(|m| m.1).collect(), bad)
}
