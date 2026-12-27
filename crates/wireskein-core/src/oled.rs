//! A small OLED display (an SSD1306, an SH1106 and their kind; 128 x 64, 128 x 32; Python's `_engine/oled.py`): its
//! commands, each with what they take, and the pixels it shows. On I2C a control byte tells which come, on SPI a line
//! of its own (`display`).

use std::collections::BTreeSet;

use serde_json::{Value, json};

use crate::devices::{Match, Tx};

const COMMANDS: usize = 4; // known commands, this many at least
const KNOWN: f64 = 0.9; // the share of the commands' bytes that are commands, at least
const SURE: usize = 4; // so many settings given a value that they can have: it is one of these displays

/// How many bytes a command takes after it.
fn takes(c: u8) -> usize {
    match c {
        0x26 | 0x27 => 6,
        0x29 | 0x2A => 5,
        0x21 | 0x22 | 0xA3 => 2,
        0x20 | 0x81 | 0x8D | 0xA8 | 0xAD | 0xD3 | 0xD5 | 0xD9..=0xDB => 1,
        _ => 0,
    }
}

/// Whether a setting's first value is one that it can have.
fn fits(c: u8, a: u8) -> bool {
    match c {
        0x20 => a < 3,
        0x21 => a < 128,
        0x22 => a < 8,
        0x26 | 0x27 | 0x29 | 0x2A => a == 0,
        0x8D => matches!(a, 0x10 | 0x14),
        0xA3 | 0xD3 => a < 64,
        0xA8 => (15..64).contains(&a),
        0xAD => matches!(a, 0x8A | 0x8B),
        0xDA => matches!(a, 0x02 | 0x12 | 0x22 | 0x32),
        0xDB => a < 0x41,
        _ => true,
    }
}

/// Whether so few of a byte's values are such a setting's that one of them says something.
fn telling(c: u8) -> bool {
    !matches!(c, 0x21 | 0x81 | 0xD5 | 0xD9)
}

/// What a command and its values say; None: it is none.
fn told(c: u8, a: &[u8]) -> Option<(&'static str, String)> {
    let plain = |k, text: &str| Some((k, text.to_string()));
    match c {
        0x20 => {
            let order = ["row by row", "column by column", "a page at a time"][a[0] as usize % 3];
            Some(("ORDER", format!("drawn {order}")))
        }
        0x21 => Some(("COLUMN", format!("columns {} to {}", a[0], a[1]))),
        0x22 => Some(("PAGE", format!("pages {} to {}", a[0], a[1]))),
        0x26 | 0x27 | 0x29 | 0x2A => {
            let to = if matches!(c, 0x26 | 0x29) { "right" } else { "left" };
            Some(("SCROLL", format!("scrolls {to}, pages {} to {}", a[1], a[3])))
        }
        0x2E => plain("SCROLL", "scrolling off"),
        0x2F => plain("SCROLL", "scrolling on"),
        0x81 => Some(("CONTRAST", format!("contrast {}", a[0]))),
        0x8D | 0xAD => {
            let on = if matches!(a[0], 0x14 | 0x8B) { "on" } else { "off" };
            Some(("PUMP", format!("charge pump {on}")))
        }
        0xA0 => plain("MIRROR", "left to right"),
        0xA1 => plain("MIRROR", "right to left"),
        0xA4 => plain("SHOW", "shows what is drawn"),
        0xA5 => plain("SHOW", "every pixel lit"),
        0xA6 => plain("INVERT", "not inverted"),
        0xA7 => plain("INVERT", "inverted"),
        0xA8 => Some(("ROWS", format!("{} rows", a[0] as u32 + 1))),
        0xAE => plain("DISPLAY", "display off"),
        0xAF => plain("DISPLAY", "display on"),
        0xC0 => plain("MIRROR", "top to bottom"),
        0xC8 => plain("MIRROR", "bottom to top"),
        0xD3 => Some(("OFFSET", format!("moved up {} rows", a[0]))),
        0xA3 | 0xD5 | 0xD9 | 0xDA | 0xDB => {
            let k = match c {
                0xA3 => "scroll area",
                0xD5 => "clock",
                0xD9 => "precharge",
                0xDA => "row wiring",
                _ => "row level",
            };
            Some(("SETUP", format!("{k} {}", hex(a))))
        }
        0xE3 => plain("NOP", "nothing"),
        0x00..=0x1F => {
            let half = if c < 0x10 { "low" } else { "high" };
            Some(("COLUMN", format!("column {half} {}", c & 15)))
        }
        0x30..=0x33 => Some(("SETUP", format!("pump voltage {}", c - 0x30))),
        0x40..=0x7F => Some(("LINE", format!("starts at row {}", c - 0x40))),
        0xB0..=0xB7 => Some(("PAGE", format!("page {}", c - 0xB0))),
        _ => None,
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("0x{x:02x}")).collect::<Vec<_>>().join(" ")
}

/// Bytes sent one after another as commands, or as the pixels shown (`data`), and where each is.
pub(crate) struct Run<'a> {
    pub data: bool,
    pub values: &'a [u8],
    pub at: At<'a>,
}

/// Where a run's bytes are.
pub(crate) enum At<'a> {
    /// In a transaction (its start and end, how many bytes it has), behind its control byte `k`: of bytes as long as
    /// each other after the address.
    Tx {
        s: &'a Value,
        e: &'a Value,
        n: usize,
        k: usize,
    },
    /// At a clock's edges, `word` of them a byte, from the first one on.
    Clock { t: &'a [i64], word: usize },
    /// From one tick to another: a command alone, or what goes with it together.
    Whole { s: i64, e: i64 },
}

impl Run<'_> {
    /// Where its byte i starts (its first behind a control byte: with that).
    pub fn start(&self, i: usize) -> Value {
        match self.at {
            At::Tx { s, e, n, k } => within(s, e, n, if i > 0 { k + 1 + i } else { k }),
            At::Clock { t, word } => json!(t[word * i]),
            At::Whole { s, .. } => json!(s),
        }
    }

    /// Where its byte i ends.
    pub fn end(&self, i: usize) -> Value {
        match self.at {
            At::Tx { s, e, n, k } => match within(s, e, n, k + 2 + i).as_i64() {
                Some(x) if k + 2 + i < n && e.is_i64() => json!(x - 1),
                _ => e.clone(),
            },
            At::Clock { t, word } => json!(t[word * i + word - 1]),
            At::Whole { e, .. } => json!(e),
        }
    }
}

/// Where a transaction's byte i starts, of `n`; its first with what is before it.
fn within(s: &Value, e: &Value, n: usize, i: usize) -> Value {
    match (s.as_i64(), e.as_i64()) {
        (Some(s), Some(e)) if i > 0 => json!(s + (e - s) * (i as i64 + 1) / (n as i64 + 1)),
        _ => s.clone(),
    }
}

/// What an address is written, behind control bytes; None: there is none, no such display.
fn runs(addr: i64, txs: &[Tx]) -> Option<Vec<Run<'_>>> {
    let mut out = vec![];
    for t in txs.iter().filter(|t| t.addr == addr && t.read == Some(false) && t.ack) {
        let (mut b, n) = (&t.bytes[..], t.bytes.len());
        while let Some((&control, rest)) = b.split_first() {
            if control & 0x3F != 0 {
                return None;
            }
            let long = if control & 0x80 != 0 {
                rest.len().min(1)
            } else {
                rest.len()
            };
            let (k, (values, after)) = (n - b.len(), rest.split_at(long));
            b = after;
            if !values.is_empty() {
                out.push(Run {
                    data: control & 0x40 != 0,
                    values,
                    at: At::Tx { s: &t.s, e: &t.e, n, k },
                });
            }
        }
    }
    Some(out)
}

/// One address's transactions, where they work such a display.
pub(crate) fn read(addr: i64, txs: &[Tx]) -> Option<Match> {
    let mut m = said(&runs(addr, txs)?)?;
    m.evidence.insert("address".into(), json!(addr));
    Some(m)
}

/// What is sent, where it works such a display.
pub(crate) fn said(runs: &[Run]) -> Option<Match> {
    let mut out: Vec<Value> = vec![];
    let (mut known, mut unknown, mut sure, mut pixels, mut run_of) = (0, 0, 0, 0, 0);
    let mut codes = BTreeSet::new();
    let mut part: Option<(Value, u8, Vec<u8>)> = None; // a command whose values are still to come: its start, code, values
    for r in runs {
        if r.data {
            part = None;
            pixels += r.values.len();
            if out.last().is_none_or(|m| m["command"] != "PIXELS") {
                run_of = 0;
                out.push(json!({"s": r.start(0), "command": "PIXELS"}));
            }
            run_of += r.values.len();
            let last = out.last_mut().expect("just put in");
            last["e"] = r.end(r.values.len() - 1);
            last["count"] = json!(run_of);
            last["text"] = json!(format!("pixels, {run_of} bytes"));
            continue;
        }
        for (i, &x) in r.values.iter().enumerate() {
            let (at, c, a) = match part.take() {
                None => (r.start(i), x, vec![]),
                Some((at, c, mut a)) => {
                    a.push(x);
                    (at, c, a)
                }
            };
            if a.len() < takes(c) {
                part = Some((at, c, a));
                continue;
            }
            match told(c, &a).filter(|_| a.first().is_none_or(|&x| fits(c, x))) {
                None => {
                    unknown += 1;
                    let all: Vec<u8> = std::iter::once(c).chain(a).collect();
                    out.push(
                        json!({"s": at, "e": r.end(i), "command": format!("0x{c:02x}"), "known": false,
                                    "text": hex(&all)}),
                    );
                }
                Some((command, text)) => {
                    known += 1;
                    sure += (codes.insert(c) && !a.is_empty() && telling(c)) as usize;
                    out.push(json!({"s": at, "e": r.end(i), "command": command, "text": text}));
                }
            }
        }
    }
    let share = known as f64 >= KNOWN * (known + unknown) as f64;
    if known < COMMANDS || !share || (pixels == 0 && sure < SURE) {
        return None;
    }
    // (any small number is a column's)
    if sure < SURE && !out.iter().any(|m| m["command"] == "PAGE") {
        return None;
    }
    let device = if [0x8D, 0x21, 0x22].iter().any(|c| codes.contains(c)) {
        "SSD1306"
    } else if codes.contains(&0xAD) {
        "SH1106"
    } else {
        "SSD1306 / SH1106"
    };
    Some(Match {
        device: device.into(),
        level: if sure >= SURE { "identified" } else { "consistent" },
        evidence: crate::pulse::obj(vec![
            ("known_commands", json!(known)),
            ("unknown_commands", json!(unknown)),
            ("pixel_bytes", json!(pixels)),
        ]),
        messages: out,
    })
}
