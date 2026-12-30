//! What was said between this computer and a device, kept as it is said: when a device cannot be used, it goes into a
//! report (`report`) from which WireSkein can be put right without the device.
//!
//! One record for the whole program, of bounded size: the first and the last of what was said since `begin`, a little
//! of what was before it, and what was found out once (`fact`: which files of a maker's library were tried). What
//! repeats (a question asked until its answer changes) is kept once, with how often. Of bytes their first `CUT` are
//! kept; all of them once `keep_all` is asked for (`--report`).

use crate::clock::Instant;
use crate::error::Error;
use serde_json::{Map, Value};
use std::collections::VecDeque;
use std::io::Write;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};

/// The bytes kept of one message, those of all of them where all are kept, and the characters of a line of text.
pub const CUT: usize = 1024;
const ALL: usize = 64 << 20;
const LONG: usize = 4096;
/// Entries kept: of the first and of the last each (where all are kept: of the last), before `begin`, of facts.
const MANY: usize = 4000;
const MANY_ALL: usize = 200_000;
const BEFORE: usize = 500;
const FACTS: usize = 500;
/// Bytes kept of the first and of the last each.
const HEAVY: usize = 2 << 20;
/// Pieces that come within this of one another, and of the first of them, are one message.
const NEXT_S: f64 = 0.05;
const ONE_S: f64 = 1.0;

/// What an entry is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    /// to the device
    Out,
    /// from it
    In,
    /// a function of a maker's library, and what it gave
    Call,
    Note,
}

impl Way {
    pub fn mark(self) -> &'static str {
        match self {
            Way::Out => ">",
            Way::In => "<",
            Way::Call => "call",
            Way::Note => "note",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// seconds since the record began, and of the last of what repeats or comes in pieces
    pub at: f64,
    pub until: f64,
    /// the kind of device
    pub of: String,
    pub way: Way,
    /// (`Call`, `Note`)
    pub text: String,
    /// (`Out`, `In`) as much as is kept of `bytes`
    pub data: Vec<u8>,
    pub bytes: usize,
    /// how often it was said again
    pub again: u32,
}

impl Entry {
    fn same(&self, o: &Entry) -> bool {
        let whole = |e: &Entry| e.bytes == e.data.len();
        self.way == o.way
            && self.bytes == o.bytes
            && whole(self)
            && whole(o)
            && self.of == o.of
            && self.text == o.text
            && self.data == o.data
    }
    fn weight(&self) -> usize {
        self.data.len() + self.text.len()
    }
    /// A line of it, as a person reads it.
    pub fn line(&self) -> String {
        let what = match self.way {
            Way::Out | Way::In => {
                let cut = match self.bytes > self.data.len().min(CUT) {
                    true => format!(" ... ({} bytes)", self.bytes),
                    false => String::new(),
                };
                format!("{}{cut}", self.data[..self.data.len().min(CUT)].escape_ascii())
            }
            _ => self.text.clone(),
        };
        let again = match self.again {
            0 => String::new(),
            n => format!("  [and {n} more times, until {:.3}]", self.until),
        };
        format!("{:10.3} {:9} {:4} {what}{again}", self.at, self.of, self.way.mark())
    }
}

/// What went wrong with a device: its source, the kind of error, what was said.
#[derive(Debug, Clone, PartialEq)]
pub struct Failure {
    pub source: String,
    pub kind: &'static str,
    pub text: String,
}

/// The record.
#[derive(Default)]
struct Record {
    t0: Option<Instant>,
    facts: Vec<Entry>,
    before: VecDeque<Entry>,
    head: VecDeque<Entry>,
    tail: VecDeque<Entry>,
    /// the bytes in `head` and in `tail`
    heavy: [usize; 2],
    /// entries of the middle that were let go
    left_out: u64,
    /// where all is kept: how many bytes more may be
    room: Option<usize>,
    secrets: Vec<String>,
    failure: Option<Failure>,
    /// written to as it is said: there still when a maker's library ends the program
    live: Option<std::fs::File>,
}

/// What a report is made of.
#[derive(Debug, Clone, Default)]
pub struct Said {
    pub facts: Vec<Entry>,
    pub before: Vec<Entry>,
    /// the first, and after those let go (`left_out`) the last
    pub first: Vec<Entry>,
    pub last: Vec<Entry>,
    pub left_out: u64,
    pub secrets: Vec<String>,
    pub failure: Option<Failure>,
}

fn clipped(s: &str) -> String {
    match s.char_indices().nth(LONG) {
        Some((k, _)) => format!("{} ... ({} bytes)", &s[..k], s.len()),
        None => s.to_string(),
    }
}

impl Record {
    fn now(&mut self) -> f64 {
        let now = Instant::now();
        let t0 = *self.t0.get_or_insert(now);
        now.saturating_duration_since(t0).as_secs_f64()
    }

    fn begin(&mut self) {
        let old = std::mem::take(&mut self.head)
            .into_iter()
            .chain(std::mem::take(&mut self.tail));
        self.before.extend(old);
        let over = self.before.len().saturating_sub(BEFORE);
        self.before.drain(..over);
        self.heavy = [0; 2];
        self.left_out = 0;
        self.failure = None;
    }

    /// As much of `b` as is kept.
    fn part<'a>(&mut self, b: &'a [u8], there: usize) -> &'a [u8] {
        match &mut self.room {
            Some(room) if *room >= b.len() => {
                *room -= b.len();
                b
            }
            _ => &b[..b.len().min(CUT.saturating_sub(there))],
        }
    }

    fn bytes(&mut self, of: &str, way: Way, b: &[u8]) {
        let at = self.now();
        let side = usize::from(!self.tail.is_empty());
        // (a piece of what is coming in)
        let there = self.recent().back().map_or(0, |l| {
            let goes_on = way == Way::In && l.way == Way::In && l.again == 0 && l.of == of;
            let soon = at - l.until <= NEXT_S && at - l.at <= ONE_S;
            if goes_on && soon { l.data.len() + 1 } else { 0 }
        });
        if there > 0 {
            let data = self.part(b, there - 1).to_vec();
            self.heavy[side] += data.len();
            if let Some(l) = self.recent().back_mut() {
                // (never a piece after one that was cut)
                if l.data.len() == l.bytes {
                    l.data.extend_from_slice(&data);
                }
                l.bytes += b.len();
                l.until = at;
            }
            if let Some(f) = &mut self.live {
                let _ = writeln!(f, "{:>26} {}", "", b[..b.len().min(CUT)].escape_ascii());
            }
            return;
        }
        let data = self.part(b, 0).to_vec();
        self.push(Entry {
            at,
            until: at,
            of: of.into(),
            way,
            text: String::new(),
            data,
            bytes: b.len(),
            again: 0,
        });
    }

    fn text(&mut self, of: &str, way: Way, text: &str) -> Entry {
        let at = self.now();
        Entry {
            at,
            until: at,
            of: of.into(),
            way,
            text: clipped(text),
            data: vec![],
            bytes: 0,
            again: 0,
        }
    }

    /// Where the last ones are.
    fn recent(&mut self) -> &mut VecDeque<Entry> {
        if self.tail.is_empty() {
            &mut self.head
        } else {
            &mut self.tail
        }
    }

    fn push(&mut self, e: Entry) {
        if let Some(f) = &mut self.live {
            let _ = writeln!(f, "{}", e.line());
        }
        let side = usize::from(!self.tail.is_empty());
        let (at, q) = (e.at, self.recent());
        let n = q.len();
        if n >= 1 && q[n - 1].same(&e) {
            q[n - 1].again += 1;
            q[n - 1].until = at;
            return;
        }
        // (a question and its answer, both as before)
        if n >= 3 && q[n - 2].same(&e) && q[n - 1].same(&q[n - 3]) && q[n - 1].again == 0 {
            let asked = q.pop_back().map_or(at, |a| a.at);
            q[n - 3].again += 1;
            q[n - 3].until = asked;
            q[n - 2].again += 1;
            q[n - 2].until = at;
            let gone = q[n - 3].weight();
            self.heavy[side] = self.heavy[side].saturating_sub(gone);
            return;
        }
        let (many, heavy) = match self.room {
            Some(_) => (MANY_ALL, usize::MAX),
            None => (MANY, HEAVY),
        };
        let w = e.weight();
        if self.tail.is_empty() && self.head.len() < MANY && self.heavy[0] + w <= heavy {
            self.heavy[0] += w;
            self.head.push_back(e);
            return;
        }
        self.heavy[1] += w;
        self.tail.push_back(e);
        while self.tail.len() > many || self.heavy[1] > heavy && self.tail.len() > 1 {
            let gone = self.tail.pop_front().map_or(0, |e| e.weight());
            self.heavy[1] = self.heavy[1].saturating_sub(gone);
            self.left_out += 1;
        }
    }

    fn said(&self) -> Said {
        Said {
            facts: self.facts.clone(),
            before: self.before.iter().cloned().collect(),
            first: self.head.iter().cloned().collect(),
            last: self.tail.iter().cloned().collect(),
            left_out: self.left_out,
            secrets: self.secrets.clone(),
            failure: self.failure.clone(),
        }
    }
}

static RECORD: Mutex<Option<Record>> = Mutex::new(None);

struct Held(MutexGuard<'static, Option<Record>>);
impl Held {
    fn on(&mut self) -> &mut Record {
        self.0.get_or_insert_with(Record::default)
    }
}
fn held() -> Held {
    Held(RECORD.lock().unwrap_or_else(|e| e.into_inner()))
}

/// Something new is asked of a device: what was said before is kept only in part.
pub fn begin() {
    held().on().begin();
}

/// From here on every byte is kept (up to 64 MB), or its beginning only, as at first.
pub fn keep_all(all: bool) {
    held().on().room = all.then_some(ALL);
}

/// Written to `file` too as it is said (None: no more).
pub fn live(file: Option<&Path>) -> std::io::Result<()> {
    let f = file.map(std::fs::File::create).transpose()?;
    held().on().live = f;
    Ok(())
}

/// Bytes sent to a device.
pub fn sent(of: &str, b: &[u8]) {
    held().on().bytes(of, Way::Out, b);
}

/// Bytes that came from it.
pub fn came(of: &str, b: &[u8]) {
    held().on().bytes(of, Way::In, b);
}

/// A function of a maker's library called, and what it gave.
pub fn call(of: &str, text: &str) {
    let mut h = held();
    let e = h.on().text(of, Way::Call, text);
    h.on().push(e);
}

pub fn note(of: &str, text: &str) {
    let mut h = held();
    let e = h.on().text(of, Way::Note, text);
    h.on().push(e);
}

/// What is found out once and holds for the whole program.
pub fn fact(of: &str, text: &str) {
    let mut h = held();
    let e = h.on().text(of, Way::Note, text);
    let facts = &mut h.on().facts;
    if facts.len() < FACTS && !facts.iter().any(|f| f.of == e.of && f.text == e.text) {
        facts.push(e);
    }
}

/// A serial number, or another word that tells one device from all others: not to be written into a report.
pub fn secret(word: &str) {
    let w = word.trim();
    // (some say their name, or nothing)
    let is =
        w.len() >= 4 && !w.contains(' ') && w.contains(|c: char| c.is_ascii_digit()) && !w.chars().all(|c| c == '0');
    let mut h = held();
    let all = &mut h.on().secrets;
    if is && all.len() < 256 && !all.iter().any(|s| s == w) {
        all.push(w.into());
    }
}

/// The serial numbers among what a device says of itself.
pub fn secrets_of(facts: &Map<String, Value>) {
    for (k, v) in facts {
        if (k.contains("serial") || k == "unit_id")
            && let Some(s) = v.as_str()
        {
            secret(s);
        }
    }
}

/// What a device ended in. One that is no fault of the device's or WireSkein's (a request that cannot be, a trigger
/// that did not come, the demo device) is noted, and does not make a report by itself.
pub fn failed(source: &str, e: &Error) {
    let kind = match e {
        Error::Value(_) => "value",
        Error::NotFound(_) => "not found",
        Error::Timeout(_) => "timeout",
        Error::Io(_) => "io",
        Error::Connection(_) => "connection",
        Error::Protocol(_) => "protocol",
        Error::Runtime(_) => "runtime",
    };
    let text = e.to_string();
    let of = source.split(':').next().unwrap_or_default();
    note(of, &format!("{source}: failed ({kind}): {text}"));
    let no_trigger = matches!(e, Error::Timeout(_)) && text.contains("trigger");
    if of != "demo" && !matches!(e, Error::Value(_)) && !no_trigger {
        held().on().failure.get_or_insert(Failure {
            source: source.into(),
            kind,
            text,
        });
    }
}

/// A device of a kind WireSkein does not know yet: a report of it is wanted, for it to be known.
pub fn unknown(source: &str, text: &str) {
    held().on().failure.get_or_insert(Failure {
        source: source.into(),
        kind: "unknown",
        text: text.into(),
    });
}

/// Whether there is a failure a report is to be made of.
pub fn failure() -> Option<Failure> {
    held().on().failure.clone()
}

/// What was said, so far.
pub fn said() -> Said {
    held().on().said()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(r: &mut Record, s: &str) {
        let e = r.text("x", Way::Note, s);
        r.push(e);
    }

    #[test]
    fn what_repeats_is_kept_once() {
        let mut r = Record::default();
        note(&mut r, "start");
        for _ in 0..5 {
            r.bytes("x", Way::Out, b"TRIG?\n");
            r.bytes("x", Way::In, b"WAIT\n");
        }
        r.bytes("x", Way::Out, b"TRIG?\n");
        r.bytes("x", Way::In, b"STOP\n");
        let s: Vec<(String, u32)> = r
            .head
            .iter()
            .map(|e| (format!("{}{}", e.text, e.data.escape_ascii()), e.again))
            .collect();
        let want = [
            ("start", 0),
            ("TRIG?\\n", 4),
            ("WAIT\\n", 4),
            ("TRIG?\\n", 0),
            ("STOP\\n", 0),
        ];
        assert_eq!(s, want.map(|(t, n)| (t.to_string(), n)));
        for _ in 0..3 {
            note(&mut r, "same");
        }
        assert_eq!(r.head.back().map(|e| e.again), Some(2));
    }

    #[test]
    fn pieces_are_one_message_and_only_its_beginning_is_kept() {
        let mut r = Record::default();
        r.bytes("x", Way::Out, b"DATA?\n");
        let block: Vec<u8> = (0..3000u32).map(|k| k as u8).collect();
        for p in block.chunks(700) {
            r.bytes("x", Way::In, p);
        }
        let got = r.head.back().unwrap();
        assert_eq!((got.bytes, r.head.len()), (3000, 2));
        assert_eq!(got.data, block[..CUT]);
        // all of it, when that is asked for
        let mut r = Record {
            room: Some(5000),
            ..Record::default()
        };
        for p in block.chunks(700) {
            r.bytes("x", Way::In, p);
        }
        assert_eq!(r.head.back().unwrap().data, block);
        // (and no more than there is room for)
        r.bytes("x", Way::Out, b"DATA?\n");
        r.bytes("x", Way::In, &block);
        assert_eq!((r.head[2].data.len(), r.head[2].bytes), (CUT, 3000));
    }

    #[test]
    fn a_long_talk_keeps_its_two_ends() {
        let mut r = Record::default();
        for k in 0..3 * MANY {
            note(&mut r, &format!("{k}"));
        }
        assert_eq!((r.head.len(), r.tail.len(), r.left_out), (MANY, MANY, MANY as u64));
        assert_eq!(
            (r.head[0].text.as_str(), r.tail.back().unwrap().text.as_str()),
            ("0", "11999")
        );
        r.begin();
        note(&mut r, "new");
        let s = r.said();
        assert_eq!(
            (s.before.len(), s.first.len(), s.last.len(), s.left_out),
            (BEFORE, 1, 0, 0)
        );
        assert_eq!(s.before.last().unwrap().text, "11999");
        // heavy ones: fewer
        let mut r = Record::default();
        for k in 0..3000 {
            r.bytes("x", Way::Out, &[k as u8; CUT]);
            r.bytes("x", Way::In, &[!k as u8; CUT]);
        }
        assert!(r.heavy.iter().all(|h| *h <= HEAVY) && r.left_out > 0, "{:?}", r.heavy);
    }
}
