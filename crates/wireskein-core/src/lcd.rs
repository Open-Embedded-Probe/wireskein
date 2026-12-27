//! A character display (an HD44780: 16 x 2, 20 x 4) behind an I2C port expander (a PCF8574, as the common backpack
//! boards wire it: P0 RS, P1 R/W, P2 E, P3 the backlight, P4 to P7 the display's D4 to D7), read from the expander's
//! transactions (Python's `_engine/lcd.py`): each fall of E latches four bits, two of them a byte, a command (RS low)
//! or a character.

use serde_json::{Map, Value, json};

use crate::devices::{Match, Tx};

pub(crate) const RS: u8 = 1;
const RW: u8 = 2;
const E: u8 = 4;
const LIGHT: u8 = 8;
const NIBBLES: usize = 8; // latched four bits, this many at least
const HELD: f64 = 0.9; // the share of them whose other lines hold through E's fall
const ROWS: [(u8, u8); 4] = [(0x00, 1), (0x14, 3), (0x40, 2), (0x54, 4)]; // where a row begins (a 20 x 4's third, fourth)

/// Four bits latched: from E's rise to its fall, and the port then.
pub(crate) struct Latch {
    pub s: Value,
    pub e: Value,
    pub port: u8,
}

/// A byte the display was sent, from which latch to which.
pub(crate) struct Sent {
    pub from: usize,
    pub to: usize,
    pub char: bool,
    pub value: u8,
}

/// What each fall of E latches, and how many of them held the other lines through it.
fn latched(txs: &[&Tx]) -> (Vec<Latch>, usize) {
    let (mut out, mut held, mut last, mut since) = (vec![], 0, None::<u8>, Value::Null);
    for t in txs.iter().filter(|t| t.read == Some(false) && t.ack) {
        for &b in &t.bytes {
            if let Some(port) = last.filter(|l| l & E != 0 && b & E == 0) {
                let (s, e) = (since.clone(), t.e.clone());
                out.push(Latch { s, e, port });
                held += ((port ^ b) & !(E | LIGHT) == 0) as usize;
            }
            if b & E != 0 && last.unwrap_or(0) & E == 0 {
                since = t.s.clone();
            }
            last = Some(b);
        }
    }
    (out, held)
}

/// The bytes, and how many latches made none: a command 3 alone is the start of the display's setting up (three of
/// them), a 2 after it what puts it on four lines; all else goes by twos.
pub(crate) fn bytes(got: &[u8]) -> (Vec<Sent>, usize) {
    let (mut out, mut odd, mut k, mut fresh) = (vec![], 0, 0, false);
    while let Some(&g) = got.get(k) {
        let (n, rs, from) = (g >> 4, g & RS, k);
        k += 1;
        if g & RW != 0 {
            continue; // (the busy flag asked for: no byte of the display's)
        }
        let next = got.get(k).copied();
        let mut sent = |to: usize, value: u8| {
            out.push(Sent {
                from,
                to,
                char: rs != 0,
                value,
            })
        };
        if rs == 0 && n == 3 && (fresh || next.is_some_and(|x| x & RS == 0 && x >> 4 == 3)) {
            fresh = true;
            sent(from, 0x30);
        } else if rs == 0 && n == 2 && fresh {
            fresh = false;
            sent(from, 0x20);
        } else if let Some(x) = next.filter(|x| x & RS == rs && x & RW == 0) {
            sent(k, n << 4 | x >> 4);
            k += 1;
        } else {
            odd += 1;
        }
    }
    (out, odd)
}

fn command(v: u8) -> Value {
    let on = |bit: u8, yes: &'static str, no: &'static str| if v & bit != 0 { yes } else { no };
    match v {
        0x80.. => {
            let a = v & 0x7F;
            let (start, row) = ROWS.into_iter().rfind(|x| x.0 <= a).unwrap_or((0, 1));
            json!({"command": "CURSOR", "address": a, "text": format!("row {row}, column {}", a - start + 1)})
        }
        0x40.. => {
            let a = v & 0x3F;
            json!({"command": "GLYPH", "address": a, "text": format!("character {} drawn", a >> 3)})
        }
        0x20.. => {
            json!({"command": "SETUP", "text": format!("{} data lines, {}", on(0x10, "8", "4"), on(8, "2 rows", "1 row"))})
        }
        0x10.. => {
            let text = format!("{} moved {}", on(8, "display", "cursor"), on(4, "right", "left"));
            json!({"command": "SHIFT", "text": text})
        }
        0x08.. if v & 4 == 0 => json!({"command": "DISPLAY", "text": "display off"}),
        0x08.. => {
            let text = format!("display on{}{}", on(2, ", cursor", ""), on(1, ", blinking", ""));
            json!({"command": "DISPLAY", "text": text})
        }
        0x04.. => {
            let text = format!(
                "text goes {}{}",
                on(2, "right", "left"),
                on(1, ", the display moving", "")
            );
            json!({"command": "ENTRY", "text": text})
        }
        0x02.. => json!({"command": "HOME", "text": "cursor home"}),
        _ => json!({"command": "CLEAR", "text": "clear"}),
    }
}

/// A character of the display's (its own eight drawn ones, and what is not ASCII's, by number).
fn shown(b: u8) -> String {
    match b {
        0x5C => "\u{a5}".into(),
        0x7E => "\u{2192}".into(),
        0x7F => "\u{2190}".into(),
        0xDF => "\u{b0}".into(),
        0x20..=0x7D => char::from(b).to_string(),
        _ => format!("<{b:02x}>"),
    }
}

/// One expander's transactions, where they work a display: the text of a row in one message.
pub(crate) fn read(device: &str, addr: i64, txs: &[Tx]) -> Option<Match> {
    let mine: Vec<&Tx> = txs.iter().filter(|t| t.addr == addr).collect();
    let (got, held) = latched(&mine);
    if got.len() < NIBBLES || (held as f64) < HELD * got.len() as f64 {
        return None;
    }
    let said = told(&got)?;
    Some(Match {
        device: device.into(),
        level: "identified",
        evidence: crate::pulse::obj(vec![
            ("known_commands", json!(said.bytes)),
            ("unknown_commands", json!(said.odd)),
            ("address", json!(addr)),
        ]),
        messages: said.messages.into_iter().map(Value::Object).collect(),
    })
}

/// What latched levels say, where they work a display.
pub(crate) struct Told {
    pub bytes: usize,
    /// those that are not the one before again
    pub new: usize,
    /// latches that made none
    pub odd: usize,
    /// the text of a row in one message
    pub messages: Vec<Map<String, Value>>,
}

impl Told {
    /// How many characters were shown or drawn.
    pub fn shown(&self) -> usize {
        let bytes = |m: &Map<String, Value>| m.get("bytes")?.as_str().map(|b| b.len() / 2);
        self.messages.iter().filter_map(bytes).sum()
    }
}

pub(crate) fn told(got: &[Latch]) -> Option<Told> {
    let ports: Vec<u8> = got.iter().map(|g| g.port).collect();
    // (a recording may begin between a byte's halves)
    let strange = |s: &&Sent| s.value == 0 || s.char && !(0x20..0x7E).contains(&s.value);
    let ((said, odd), skipped) = [0, 1]
        .into_iter()
        .map(|k| (bytes(&ports[k..]), k))
        .min_by_key(|((said, odd), _)| (*odd, said.iter().filter(strange).count()))?;
    tell(said, odd, &got[skipped..])
}

/// `told` of the bytes themselves, each from which of the latches to which.
pub(crate) fn tell(said: Vec<Sent>, odd: usize, got: &[Latch]) -> Option<Told> {
    let n = said.len();
    let again = said
        .windows(2)
        .filter(|w| (w[0].char, w[0].value) == (w[1].char, w[1].value))
        .count();
    if odd as f64 > (1.0 - HELD) * n as f64 || said.iter().any(|s| !s.char && s.value == 0) {
        return None;
    }
    let mut out: Vec<Map<String, Value>> = vec![];
    let (mut drawing, mut row) = (false, vec![]);
    for x in said {
        let (s, e) = (got[x.from].s.clone(), got[x.to].e.clone());
        if !x.char {
            let mut m = command(x.value).as_object()?.clone();
            drawing = m["command"] == "GLYPH";
            m.insert("s".into(), s);
            m.insert("e".into(), e);
            out.push(m);
            continue;
        }
        let kind = if drawing { "PIXELS" } else { "TEXT" };
        if out.last().is_none_or(|m| m["command"] != kind) {
            row.clear();
            out.push(crate::pulse::obj(vec![("s", s), ("command", kind.into())]));
        }
        row.push(x.value);
        let m = out.last_mut()?;
        m.insert("e".into(), e);
        m.insert("bytes".into(), crate::pulse::hex(&row).into());
        let text = if drawing {
            "pixels".to_string()
        } else {
            format!("\"{}\"", row.iter().map(|&b| shown(b)).collect::<String>())
        };
        m.insert("text".into(), text.into());
    }
    let says = |m: &Map<String, Value>| ["TEXT", "CURSOR", "SETUP"].iter().any(|k| m["command"] == *k);
    out.iter().any(says).then_some(Told {
        bytes: n,
        new: n - again,
        odd,
        messages: out,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The expander's writes of the display's bytes, each half put out, then with E high, then with E low.
    fn port(said: &[(u8, u8)], init: bool) -> Vec<Tx> {
        let mut halves: Vec<u8> = if init { vec![0x30, 0x30, 0x30, 0x20] } else { vec![] };
        for &(rs, b) in said {
            halves.extend([b & 0xF0 | rs, b << 4 | rs]);
        }
        let ports = halves.iter().flat_map(|h| [h | LIGHT, h | LIGHT | E, h | LIGHT]);
        let tx = |(k, b): (usize, u8)| Tx {
            s: json!(10 * k),
            e: json!(10 * k + 9),
            addr: 0x27,
            read: Some(false),
            ack: true,
            bytes: vec![b],
        };
        ports.enumerate().map(tx).collect()
    }

    fn texts(txs: &[Tx]) -> Vec<String> {
        let m = read("HD44780", 0x27, txs).unwrap();
        m.messages.iter().map(|m| m["text"].as_str().unwrap().into()).collect()
    }

    #[test]
    fn what_a_display_is_sent() {
        let mut said = vec![(0, 0x28), (0, 0x0C), (0, 0x01), (0, 0x06), (0, 0x80)];
        said.extend(b"21.5\xdfC".map(|b| (1, b)));
        said.push((0, 0xC4));
        said.extend(b"Hello".map(|b| (1, b)));
        said.extend([(0, 0xD4), (1, 1)]);
        assert_eq!(
            texts(&port(&said, true))[3..],
            [
                "4 data lines, 1 row",
                "4 data lines, 2 rows",
                "display on",
                "clear",
                "text goes right",
                "row 1, column 1",
                "\"21.5\u{b0}C\"",
                "row 2, column 5",
                "\"Hello\"",
                "row 4, column 1",
                "\"<01>\""
            ]
        );
    }

    #[test]
    fn a_recording_begun_between_a_byte_s_halves() {
        let said: Vec<(u8, u8)> = b"the quick brown fox".iter().map(|&b| (1, b)).collect();
        assert_eq!(texts(&port(&said, false)[3..]), ["\"he quick brown fox\""]);
    }

    #[test]
    fn a_port_that_works_no_display() {
        let mut txs = port(&[(1, b'a'); 30], false);
        for (k, t) in txs.iter_mut().enumerate() {
            t.bytes = vec![1 << (k % 8)];
        }
        assert!(read("HD44780", 0x27, &txs).is_none());
    }
}
