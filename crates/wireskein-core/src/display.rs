//! A display on SPI (Python's `_engine/display.py`): the line that tells its commands from what goes with them (D/C, RS,
//! A0) or, on three wires, a bit before each byte; what it is told is written in words. Three kinds: a colour display of
//! the MIPI command set (an ILI9341, an ST7789, an ST7735, a GC9A01), a small OLED (`oled`), an e-paper (an SSD1680 and
//! its kind).

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value, json};

use crate::devices::Match;
use crate::oled::{At, Run};

const COMMANDS: usize = 4; // known commands, this many at least
const KNOWN: f64 = 0.8; // the share of the commands that are known, with as many bytes as they take, at least
const SURE: usize = 3; // so many different ones that take bytes, each with as many: it is one of these displays
const SHOWN: usize = 8; // a setting's bytes written, at most
const MAKERS: u8 = 0xB0; // the MIPI command set: from here on the commands of the chip's maker

/// A command: how many bytes it takes (none told: any), its name, what it says.
type Command = (&'static [usize], &'static str, &'static str);

fn mipi_command(c: u8) -> Option<Command> {
    Some(match c {
        0x00 => (&[0], "NOP", "nothing"),
        0x01 => (&[0], "RESET", "reset"),
        0x04 => (&[], "READ", "read its ID"),
        0x09 => (&[], "READ", "read its status"),
        0x0A => (&[], "READ", "read its power mode"),
        0x10 => (&[0], "SLEEP", "sleeps"),
        0x11 => (&[0], "SLEEP", "wakes up"),
        0x12 => (&[0], "SHOW", "a part of the screen"),
        0x13 => (&[0], "SHOW", "the whole screen"),
        0x20 => (&[0], "INVERT", "not inverted"),
        0x21 => (&[0], "INVERT", "inverted"),
        0x26 => (&[1], "SETUP", "gamma curve"),
        0x28 => (&[0], "DISPLAY", "display off"),
        0x29 => (&[0], "DISPLAY", "display on"),
        0x2A => (&[4], "COLUMN", "columns"),
        0x2B => (&[4], "ROW", "rows"),
        0x2C | 0x3C => (&[], "PIXELS", "pixels"),
        0x2D => (&[], "SETUP", "colour table"),
        0x2E => (&[], "READ", "read its pixels"),
        0x30 => (&[4], "SHOW", "shows rows"),
        0x33 => (&[6], "SCROLL", "scroll area"),
        0x34 => (&[0], "SYNC", "frame signal off"),
        0x35 => (&[1], "SYNC", "frame signal on"),
        0x36 => (&[1], "MIRROR", "orientation"),
        0x37 => (&[2], "SCROLL", "scrolled by"),
        0x38 => (&[0], "COLOUR", "all colours"),
        0x39 => (&[0], "COLOUR", "8 colours"),
        0x3A => (&[1], "COLOUR", "colours"),
        0x51 => (&[1], "BRIGHTNESS", "brightness"),
        0x53 => (&[1], "SETUP", "brightness control"),
        0x55 => (&[1], "SETUP", "backlight saving"),
        _ => return None,
    })
}

/// The same of an e-paper of the SSD16xx (Solomon Systech).
fn epaper_command(c: u8) -> Option<Command> {
    Some(match c {
        0x01 => (&[3], "SETUP", "rows"),
        0x03 => (&[1], "SETUP", "gate voltage"),
        0x04 => (&[1, 3], "SETUP", "source voltages"),
        0x0C => (&[3, 4], "SETUP", "soft start"),
        0x10 => (&[1], "SLEEP", "deep sleep"),
        0x11 => (&[1], "ORDER", "order drawn"),
        0x12 => (&[0], "RESET", "reset"),
        0x18 => (&[1], "SETUP", "temperature sensor"),
        0x1A => (&[1, 2], "SETUP", "temperature"),
        0x20 => (&[0], "REFRESH", "refresh"),
        0x21 => (&[1, 2], "SETUP", "refresh setting"),
        0x22 => (&[1], "SETUP", "refresh steps"),
        0x24 => (&[], "PIXELS", "black and white pixels"),
        0x26 => (&[], "PIXELS", "red or old pixels"),
        0x2C => (&[1], "SETUP", "VCOM"),
        0x32 => (&[], "SETUP", "waveform table"),
        0x37 => (&[], "SETUP", "display option"),
        0x3C => (&[1], "SETUP", "border"),
        0x44 => (&[2, 4], "COLUMN", "columns"),
        0x45 => (&[4], "ROW", "rows"),
        0x4E => (&[1, 2], "COLUMN", "column"),
        0x4F => (&[2], "ROW", "row"),
        0x74 => (&[1], "SETUP", "analog block"),
        0x7E => (&[1], "SETUP", "digital block"),
        _ => return None,
    })
}

fn hex(b: &[u8]) -> String {
    let shown: Vec<String> = b.iter().take(SHOWN).map(|x| format!("0x{x:02x}")).collect();
    shown.join(" ") + if b.len() > SHOWN { " ..." } else { "" }
}

fn be(a: &[u8]) -> u32 {
    (a[0] as u32) << 8 | a[1] as u32
}

fn le(a: &[u8]) -> u32 {
    a[0] as u32 | (a[1] as u32) << 8
}

/// What a command says: whether it is one of the set with what it takes (None: its maker's), its name, the words.
type Said = (Option<bool>, String, String);

fn setting(fits: Option<bool>, c: u8, a: &[u8]) -> Said {
    let with = if a.is_empty() {
        String::new()
    } else {
        format!(": {}", hex(a))
    };
    (fits, format!("0x{c:02x}"), format!("setting 0x{c:02x}{with}"))
}

/// What was set before (a command's: how many columns, how many rows, bits a pixel).
type State = BTreeMap<u8, i64>;

/// a: the first bytes a command takes; count: how many it takes.
fn mipi(c: u8, a: &[u8], count: usize, state: &mut State) -> Said {
    let Some((n, name, text)) = mipi_command(c) else {
        return setting(if c >= MAKERS { None } else { Some(false) }, c, a);
    };
    let mut fits = n.is_empty() || n.contains(&count);
    let text = match c {
        0x2A | 0x2B | 0x30 if fits => {
            let (x, y) = (be(a), be(&a[2..]));
            fits = x <= y;
            state.insert(c, y as i64 - x as i64 + 1);
            format!("{text} {x} to {y}")
        }
        0x2C | 0x3C => {
            // (18 bits a pixel go as three bytes)
            let bits = match state.get(&0x3A) {
                Some(18) => 24,
                Some(&b) => b,
                None => 16,
            };
            match (state.get(&0x2A), state.get(&0x2B)) {
                (Some(w), Some(h)) if c == 0x2C && *w > 0 && *h > 0 && count as i64 == w * h * bits / 8 => {
                    format!("{w} x {h} pixels")
                }
                _ => format!("pixels, {count} bytes"),
            }
        }
        0x3A if fits => {
            let bits = match a[0] & 7 {
                3 => Some(12),
                5 => Some(16),
                6 => Some(18),
                7 => Some(24),
                _ => None,
            };
            fits = bits.is_some();
            state.insert(c, bits.unwrap_or(16));
            match bits {
                Some(b) => format!("{text} of {b} bits"),
                None => format!("{text} {}", hex(a)),
            }
        }
        0x36 if fits => {
            let ways = [
                (0x20, "rows and columns swapped"),
                (0x40, "right to left"),
                (0x80, "bottom to top"),
            ];
            let way: Vec<&str> = ways.iter().filter(|(b, _)| a[0] & b != 0).map(|(_, w)| *w).collect();
            let way = if way.is_empty() {
                "as it is".to_string()
            } else {
                way.join(", ")
            };
            format!("{text}: {way}{}", if a[0] & 8 != 0 { ", BGR" } else { "" })
        }
        0x37 if fits => format!("{text} {}", be(a)),
        0x51 if fits => format!("{text} {}", a[0]),
        _ if !a.is_empty() && name != "READ" => format!("{text} {}", hex(a)),
        _ => text.to_string(),
    };
    (Some(fits), name.into(), text)
}

fn epaper(c: u8, a: &[u8], count: usize, _: &mut State) -> Said {
    let Some((n, name, text)) = epaper_command(c) else {
        return setting(Some(false), c, a);
    };
    let fits = n.is_empty() || n.contains(&count);
    // (a place is told low byte first)
    let text = match c {
        0x01 if fits => format!("{} rows", le(a) + 1),
        0x44 if fits && count == 2 => format!("{text} {} to {}", 8 * a[0] as u32, 8 * a[1] as u32 + 7),
        0x45 if fits => format!("{text} {} to {}", le(a), le(&a[2..])),
        0x4E if fits && count == 1 => format!("{text} {}", 8 * a[0] as u32),
        0x4F if fits => format!("{text} {}", le(a)),
        _ if name == "PIXELS" => format!("{text}, {count} bytes"),
        _ if !a.is_empty() => format!("{text} {}", hex(a)),
        _ => text.to_string(),
    };
    (Some(fits), name.into(), text)
}

/// What a display is told whose commands are a byte each and what they take comes as data.
#[derive(Default)]
struct Told {
    known: usize,
    unknown: usize,
    pixels: usize,
    /// the different ones that take bytes
    sure: BTreeSet<u8>,
    codes: BTreeSet<u8>,
    messages: Vec<Value>,
}

fn told(runs: &[Run], kind: fn(u8, &[u8], usize, &mut State) -> Said) -> Told {
    // (each command: its byte, start and end, what it takes: the first bytes, how many)
    let mut sent: Vec<(u8, Value, Value, Vec<u8>, usize)> = vec![];
    for r in runs {
        if !r.data {
            for (i, &x) in r.values.iter().enumerate() {
                sent.push((x, r.start(i), r.end(i), vec![], 0));
            }
        } else if let Some((_, _, e, a, n)) = sent.last_mut() {
            *e = r.end(r.values.len() - 1);
            a.extend(r.values.iter().take((SHOWN + 1).saturating_sub(a.len())));
            *n += r.values.len();
        }
    }
    let (mut t, mut state) = (Told::default(), State::new());
    for (c, s, e, a, n) in sent {
        let (fits, name, text) = kind(c, &a, n, &mut state);
        let mut m = json!({"s": s, "e": e, "command": name, "text": text});
        t.codes.insert(c);
        match fits {
            Some(true) => {
                t.known += 1;
                if n > 0 && name != "PIXELS" && name != "READ" {
                    t.sure.insert(c);
                }
            }
            Some(false) => {
                t.unknown += 1;
                m["known"] = json!(false);
            }
            None => {}
        }
        if name == "PIXELS" {
            m["count"] = json!(n);
            t.pixels += n;
        }
        t.messages.push(m);
    }
    t
}

/// What is sent, where it works one of these displays.
fn said(runs: &[Run]) -> Option<Match> {
    let mut best: Option<(bool, Told)> = None;
    for paper in [false, true] {
        let t = told(runs, if paper { epaper } else { mipi });
        let enough = t.known as f64 >= KNOWN * (t.known + t.unknown) as f64;
        if t.known < COMMANDS || !enough || (t.pixels == 0 && t.sure.len() < SURE) {
            continue;
        }
        let more = |b: &Told| (t.sure.len(), t.known) > (b.sure.len(), b.known);
        if best.as_ref().is_none_or(|(_, b)| more(b)) {
            best = Some((paper, t));
        }
    }
    let sure = best.as_ref().is_some_and(|(_, t)| t.sure.len() >= SURE);
    if !sure && let Some(small) = crate::oled::said(runs) {
        return Some(small);
    }
    let (paper, t) = best?;
    let own = |codes: &[u8]| codes.iter().any(|c| t.codes.contains(c));
    let device = if paper {
        "SSD1680"
    } else if own(&[0xCB, 0xCF, 0xED]) {
        "ILI9341"
    } else if own(&[0xBB, 0xC6, 0xD0]) {
        "ST7789"
    } else {
        "MIPI display"
    };
    Some(Match {
        device: device.into(),
        level: if sure { "identified" } else { "consistent" },
        evidence: crate::pulse::obj(vec![
            ("known_commands", json!(t.known)),
            ("unknown_commands", json!(t.unknown)),
            ("pixel_bytes", json!(t.pixels)),
        ]),
        messages: t.messages,
    })
}

/// A transfer: its first tick, a line's bytes, the levels that tell them apart (a byte each).
type Sent = (i64, Vec<u8>, Vec<u8>);

fn level(b: &[u8]) -> bool {
    b.iter().all(|&v| v == 0 || v == 0xFF)
}

/// The runs of a line's bytes that another tells apart, all along each byte; None: it does not. t: the sampling edges'
/// ticks, `word` of them a byte.
fn runs_of<'a>(sent: &'a [Sent], t: &'a [i64], word: usize) -> Option<Vec<Run<'a>>> {
    let mut out: Vec<Run> = vec![];
    for (s, b, d) in sent {
        let t = &t[t.partition_point(|x| x < s)..];
        if b.len() != d.len() || !level(d) || word * b.len() > t.len() {
            return None;
        }
        let mut a = 0;
        for same in d.chunk_by(|x, y| x == y) {
            out.push(Run {
                data: same[0] == 0xFF,
                values: &b[a..a + same.len()],
                at: At::Clock {
                    t: &t[word * a..],
                    word,
                },
            });
            a += same.len();
        }
    }
    (out.iter().any(|r| r.data) && out.iter().any(|r| !r.data)).then_some(out)
}

/// An SPI bus's transfers (its layers and params), where they work one of these displays.
pub(crate) fn read(layers: &Map<String, Value>, params: &Map<String, Value>) -> Option<Match> {
    let tr = layers.get("transfers")?.as_array()?;
    let first = tr.first()?.as_object()?;
    // (three wires: `claim::first_bit_dc`)
    let three = params.contains_key("dc");
    let bits = params.get("word_bits").and_then(|v| v.as_u64()).unwrap_or(8);
    let msb = params.get("bit_order").and_then(|v| v.as_str()).unwrap_or("msb") == "msb";
    if !three && (bits != 8 || !msb) {
        return None;
    }
    let mut lines: Vec<&str> = first.keys().map(String::as_str).collect();
    lines.retain(|k| *k != "s" && *k != "e" && !(three && *k == "dc"));
    let hex = |x: &Value, l: &str| -> Option<Vec<u8>> {
        let h = x.get(l).and_then(|v| v.as_str()).unwrap_or("");
        (0..h.len() / 2)
            .map(|i| u8::from_str_radix(h.get(2 * i..2 * i + 2)?, 16).ok())
            .collect()
    };
    let (mut tells, word) = if three { (vec!["dc"], 9) } else { (lines.clone(), 8) };
    tells.retain(|l| tr.iter().all(|x| hex(x, l).is_some_and(|b| level(&b))));
    if tells.is_empty() {
        return None;
    }
    let ticks = layers.get("bits")?.get("t")?.as_array()?;
    let t: Vec<i64> = ticks.iter().map(|x| x.as_i64()).collect::<Option<_>>()?;
    for dc in tells {
        for &line in lines.iter().filter(|l| **l != dc) {
            let sent: Option<Vec<Sent>> = tr
                .iter()
                .map(|x| Some((x.get("s")?.as_i64()?, hex(x, line)?, hex(x, dc)?)))
                .collect();
            let Some(sent) = sent else { continue };
            let Some(mut m) = runs_of(&sent, &t, word).and_then(|r| said(&r)) else {
                continue;
            };
            m.evidence.insert("command_pin".into(), json!(line));
            if !three {
                m.evidence.insert("dc_pin".into(), json!(dc));
            }
            return Some(m);
        }
    }
    None
}
