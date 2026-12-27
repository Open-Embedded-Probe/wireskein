//! Small one-colour liquid crystal displays (Python's `_engine/glcd.py`): the 84 x 48 of old phones (a PCD8544) and the
//! 128 x 64 modules (an ST7565, a UC1701 and their kind). Each command is a byte (a setting's value too), the pixels
//! come as data (`display` tells the runs).

use std::collections::BTreeSet;

use serde_json::{Value, json};

use crate::devices::Match;
use crate::oled::Run;

const COMMANDS: usize = 4; // known commands, this many at least
const KNOWN: f64 = 0.9; // the share of the commands that are known, at least
const SURE: usize = 4; // so many different kinds of settings that the others do not have: it is one of these

/// What a command says: its name, the words, the kind of setting it is where only these displays have it.
type Said = Option<(&'static str, String, Option<&'static str>)>;

/// Whether a command of an ST7565 has a value after it.
fn valued(c: u8) -> bool {
    matches!(c, 0x81 | 0xF8 | 0xFA)
}

/// What a command of an ST7565 says.
fn modules(c: u8, value: Option<u8>, _: &mut Option<bool>) -> Said {
    let plain = |k, text: &str| Some((k, text.to_string(), None));
    match (c, value) {
        (0x81, Some(v)) => (v < 64).then(|| ("CONTRAST", format!("contrast {v}"), Some("contrast"))),
        (0xF8, Some(v)) => (v < 4).then(|| ("SETUP", format!("booster {v}"), Some("booster"))),
        (_, Some(v)) => Some(("SETUP", format!("adjustment {v}"), None)),
        (0xA0, _) => plain("MIRROR", "left to right"),
        (0xA1, _) => plain("MIRROR", "right to left"),
        (0xA2, _) => Some(("SETUP", "bias 1/9".into(), Some("bias"))),
        (0xA3, _) => Some(("SETUP", "bias 1/7".into(), Some("bias"))),
        (0xA4, _) => plain("SHOW", "shows what is drawn"),
        (0xA5, _) => plain("SHOW", "every pixel dark"),
        (0xA6, _) => plain("INVERT", "not inverted"),
        (0xA7, _) => plain("INVERT", "inverted"),
        (0xAE, _) => plain("DISPLAY", "display off"),
        (0xAF, _) => plain("DISPLAY", "display on"),
        (0xC0, _) => plain("MIRROR", "top to bottom"),
        (0xC8, _) => plain("MIRROR", "bottom to top"),
        (0xE2, _) => Some(("RESET", "reset".into(), Some("reset"))),
        (0xE3, _) => plain("NOP", "nothing"),
        (0x00..=0x1F, _) => {
            let half = if c < 0x10 { "low" } else { "high" };
            Some(("COLUMN", format!("column {half} {}", c & 15), None))
        }
        (0x20..=0x27, _) => Some(("SETUP", format!("voltage ratio {}", c & 7), Some("ratio"))),
        (0x28..=0x2F, _) => {
            let parts = [(4, "booster"), (2, "regulator"), (1, "follower")];
            let on: Vec<&str> = parts.iter().filter(|(b, _)| c & b != 0).map(|p| p.1).collect();
            let on = if on.is_empty() { "off".into() } else { on.join(", ") };
            Some(("POWER", format!("power: {on}"), Some("power")))
        }
        (0x40..=0x7F, _) => Some(("LINE", format!("starts at row {}", c - 0x40), None)),
        (0xB0..=0xB8, _) => Some(("PAGE", format!("page {}", c - 0xB0), None)),
        _ => None,
    }
}

/// What a command of a PCD8544 says; the second set of them is chosen by a bit of the first (`more`).
fn phone(c: u8, _: Option<u8>, more: &mut Option<bool>) -> Said {
    if (0x20..0x28).contains(&c) {
        *more = Some(c & 1 != 0);
        let sleeps = if c & 4 != 0 { "sleeps" } else { "wakes up" };
        let down = if c & 2 != 0 { ", down first" } else { "" };
        let set = if c & 1 != 0 { "settings" } else { "drawing" };
        return Some(("SETUP", format!("{sleeps}, {set}{down}"), Some(set)));
    }
    match (c, (*more)?) {
        (0x80.., true) => Some(("CONTRAST", format!("contrast {}", c & 127), Some("contrast"))),
        (0x10..0x18, true) => Some(("SETUP", format!("bias {}", c & 7), Some("bias"))),
        (4..8, true) => Some(("SETUP", format!("temperature curve {}", c & 3), Some("temperature"))),
        (8 | 9 | 12 | 13, false) => {
            let text = match c {
                8 => "blank",
                9 => "every pixel dark",
                12 => "shows what is drawn",
                _ => "inverted",
            };
            Some(("SHOW", text.into(), Some("show")))
        }
        (0x40..0x46, false) => Some(("PAGE", format!("page {}", c & 7), None)),
        (0x80..0xD4, false) => Some(("COLUMN", format!("column {}", c & 127), None)),
        _ => None,
    }
}

/// A kind: its name, what a command says, whether one has a value after it.
type Kind = (
    &'static str,
    fn(u8, Option<u8>, &mut Option<bool>) -> Said,
    fn(u8) -> bool,
);
const KINDS: [Kind; 2] = [("PCD8544", phone, |_| false), ("ST7565 / UC1701", modules, valued)];

fn read(runs: &[Run], (name, tell, valued): Kind) -> Option<Match> {
    let mut out: Vec<Value> = vec![];
    let (mut known, mut unknown, mut pixels, mut run_of) = (0, 0, 0, 0);
    let (mut sure, mut more) = (BTreeSet::new(), None);
    let mut part: Option<(Value, u8)> = None; // a command whose value is still to come: its start, its byte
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
            let (at, c, value) = match part.take() {
                Some((at, c)) => (at, c, Some(x)),
                None if valued(x) => {
                    part = Some((r.start(i), x));
                    continue;
                }
                None => (r.start(i), x, None),
            };
            let Some((command, text, own)) = tell(c, value, &mut more) else {
                unknown += 1;
                let text = format!("0x{c:02x}") + &value.map(|v| format!(" 0x{v:02x}")).unwrap_or_default();
                let code = format!("0x{c:02x}");
                out.push(json!({"s": at, "e": r.end(i), "command": code, "known": false, "text": text}));
                continue;
            };
            known += 1;
            sure.extend(own);
            out.push(json!({"s": at, "e": r.end(i), "command": command, "text": text}));
        }
    }
    if known < COMMANDS || (known as f64) < KNOWN * (known + unknown) as f64 || sure.len() < SURE {
        return None;
    }
    Some(Match {
        device: name.into(),
        level: "identified",
        evidence: crate::pulse::obj(vec![
            ("known_commands", json!(known)),
            ("unknown_commands", json!(unknown)),
            ("pixel_bytes", json!(pixels)),
        ]),
        messages: out,
    })
}

/// What is sent, where it surely works one of these displays.
pub(crate) fn said(runs: &[Run]) -> Option<Match> {
    KINDS.into_iter().find_map(|k| read(runs, k))
}
