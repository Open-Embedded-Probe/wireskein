//! Parts on I2C that are spoken to in frames or commands of their own, not registers: an NFC reader (PN532), a chip that
//! keeps keys (ATECC608, ATSHA204), a satellite receiver (u-blox), a bridge to 1-Wire (DS2482). A frame's check tells
//! the part; the Python engine has none of them.

use serde_json::{Map, Value, json};

use crate::devices::{Match, Tx};
use crate::modules::{Said, name, with};
use crate::pulse::hex;

/// What a part says and is told, as its reader finds it.
#[derive(Default)]
pub(crate) struct Told {
    pub(crate) messages: Vec<Value>,
    pub(crate) passed: usize,
    pub(crate) failed: usize,
}

impl Told {
    /// A message of a transaction, `what` it carries ("frame", "command"), its values where it gives any.
    pub(crate) fn say(&mut self, t: &Tx, what: &str, text: String, values: Vec<Value>) {
        let does = if t.read == Some(true) { "read" } else { "write" };
        let mut m = json!({"s": t.s, "e": t.e, does: what, "value": hex(&t.bytes), "text": text});
        if !values.is_empty() {
            m["values"] = values.into();
        }
        self.messages.push(m);
    }

    /// The part, where a check held and next to none failed.
    pub(crate) fn checked(self, device: &str, addr: i64) -> Option<Match> {
        if self.passed == 0 || self.failed * 4 > self.passed {
            return None;
        }
        let mut evidence = Map::new();
        evidence.insert("crc_passed".into(), json!(self.passed));
        evidence.insert("crc_failed".into(), json!(self.failed));
        Some(self.of(device, "identified", addr, evidence))
    }

    pub(crate) fn of(self, device: &str, level: &'static str, addr: i64, mut evidence: Map<String, Value>) -> Match {
        evidence.insert("address".into(), json!(addr));
        Match {
            device: device.into(),
            level,
            evidence,
            messages: self.messages,
        }
    }
}

pub(crate) fn own(addr: i64, txs: &[Tx]) -> impl Iterator<Item = &Tx> {
    txs.iter()
        .filter(move |t| t.addr == addr && t.ack && !t.bytes.is_empty())
}

/// NXP's NFC reader: the frames it has on a UART; what is read begins with whether it is ready.
pub(crate) fn pn532(device: &str, addr: i64, txs: &[Tx]) -> Option<Match> {
    let mut told = Told::default();
    let mut frames = 0;
    for t in own(addr, txs) {
        let read = t.read == Some(true);
        let frame = match (read, &t.bytes[..]) {
            (true, [0, ..]) => {
                told.say(t, "status", "not ready".into(), vec![]);
                continue;
            }
            (true, [1]) => {
                told.say(t, "status", "ready".into(), vec![]);
                continue;
            }
            (true, [1, rest @ ..]) => rest,
            (true, _) => return None,
            (false, b) => b,
        };
        // (before a frame zeros may stand, one of them its own)
        let at = frame.iter().position(|b| *b != 0).unwrap_or(0).saturating_sub(2);
        match crate::modules::pn532(&frame[at..]) {
            Some(Said(_, text, values)) => {
                frames += 1;
                told.passed += 1;
                told.say(t, "frame", text, values);
            }
            // (an answer read a part at a time)
            None if read => told.say(t, "frame", with("part of an answer", frame), vec![]),
            None => return None,
        }
    }
    if frames == 0 {
        return None;
    }
    told.checked(device, addr)
}

/// The check of Microchip's key chips: CRC-16 of 0x8005, each byte its lowest bit first, sent low byte first.
fn key_crc(b: &[u8]) -> [u8; 2] {
    let mut c = 0u16;
    for byte in b {
        for k in 0..8 {
            let turn = (byte >> k & 1) as u16 != c >> 15;
            c = (c << 1) ^ if turn { 0x8005 } else { 0 };
        }
    }
    c.to_le_bytes()
}

/// Microchip's chips that keep keys: a command, and its answer where it is read.
pub(crate) fn key_chip(device: &str, addr: i64, txs: &[Tx]) -> Option<Match> {
    const COMMANDS: [(u32, &str); 26] = [
        (0x02, "read"),
        (0x08, "MAC"),
        (0x11, "HMAC"),
        (0x12, "write"),
        (0x15, "digest of a key"),
        (0x16, "nonce"),
        (0x17, "lock"),
        (0x1B, "random number"),
        (0x1C, "derive a key"),
        (0x20, "update extra"),
        (0x24, "counter"),
        (0x28, "check a MAC"),
        (0x30, "which revision"),
        (0x40, "make or give a key"),
        (0x41, "sign"),
        (0x43, "ECDH"),
        (0x45, "verify"),
        (0x46, "write a private key"),
        (0x47, "SHA"),
        (0x51, "AES"),
        (0x56, "derive (KDF)"),
        (0x77, "self test"),
        (0x80, "secure boot"),
        (0x01, "pause"),
        (0x06, "generate a digest"),
        (0x2C, "sign a digest"),
    ];
    const STATUS: [(u32, &str); 9] = [
        (0x00, "ok"),
        (0x01, "does not match"),
        (0x03, "a command it does not take"),
        (0x05, "ECC fault"),
        (0x07, "self test failed"),
        (0x0F, "cannot do it"),
        (0x11, "awake"),
        (0xEE, "about to fall asleep"),
        (0xFF, "a command not whole"),
    ];
    let whole = |b: &[u8]| {
        let n = b[0] as usize;
        (n >= 4 && b.len() >= n).then(|| (n, b[n - 2..n] == key_crc(&b[..n - 2])))
    };
    let mut told = Told::default();
    let mut device = device.to_string();
    // the command last given; the answer read so far
    let (mut asked, mut answer) = (None::<u8>, vec![]);
    for t in own(addr, txs) {
        if t.read == Some(true) {
            // (its number of bytes may be read first, the rest after it)
            let rest = !answer.is_empty();
            answer.extend_from_slice(&t.bytes);
            if answer.iter().all(|b| *b == 0xFF) {
                answer.clear();
                told.say(t, "answer", "not ready".into(), vec![]);
                continue;
            }
            let Some((n, good)) = whole(&answer) else {
                if rest || answer[0] < 4 {
                    return None;
                }
                told.say(t, "answer", format!("{} bytes to read", answer[0]), vec![]);
                continue;
            };
            told.passed += good as usize;
            told.failed += !good as usize;
            let d = &answer[1..n - 2];
            let text = match (d, asked) {
                _ if !good => format!("its check does not hold: {}", hex(d)),
                ([k], _) => name(*k as u32, &STATUS, "status"),
                (&[a, b, c, r], Some(0x30)) => {
                    let of = match (a, b, c) {
                        (0, 0, 0x60) => Some("ATECC608"),
                        (0, 0, 0x50) => Some("ATECC508A"),
                        (0, 0, 0x10) => Some("ATECC108"),
                        (0, 2, 0) => Some("ATSHA204"),
                        _ => None,
                    };
                    if let Some(of) = of {
                        device = of.into();
                    }
                    format!("revision {}", hex(&[a, b, c, r]))
                }
                _ => format!("answer: {}", hex(d)),
            };
            answer.clear();
            told.say(t, "answer", text, vec![]);
            continue;
        }
        answer.clear();
        match t.bytes[..] {
            // (a byte alone; the wake's zeros too, sent as an address)
            [0, ..] => told.say(t, "command", "read from the start again".into(), vec![]),
            [1] => told.say(t, "command", "sleep".into(), vec![]),
            [2] => told.say(t, "command", "idle".into(), vec![]),
            [3, ref c @ ..] if c.len() >= 7 => {
                let (n, good) = whole(c)?;
                told.passed += good as usize;
                told.failed += !good as usize;
                asked = Some(c[1]);
                let what = name(c[1] as u32, &COMMANDS, "command");
                let at = u16::from_le_bytes([c[3], c[4]]);
                let text = match c[1] {
                    0x02 | 0x12 => {
                        let zone = ["the configuration", "its once-written zone", "the data"];
                        let zone = zone.get((c[2] & 3) as usize).unwrap_or(&"a zone");
                        let bytes = if c[2] & 0x80 != 0 { 32 } else { 4 };
                        format!("{what} {bytes} bytes of {zone} at 0x{at:04x}")
                    }
                    _ => with(what, &c[5..n - 2]),
                };
                told.say(t, "command", text, vec![]);
            }
            _ => return None,
        }
    }
    told.checked(&device, addr)
}

/// A u-blox receiver: how much it has to say (register 0xfd) and that as it comes (0xff), NMEA's sentences and its own
/// frames; what it is told is in its own frames.
pub(crate) fn satellites(device: &str, addr: i64, txs: &[Tx]) -> Option<Match> {
    let mut told = Told::default();
    let (mut register, mut stream) = (0xFFu8, vec![]);
    for t in own(addr, txs) {
        if t.read != Some(true) {
            match t.bytes[..] {
                [r @ (0xFD..=0xFF)] => {
                    register = r;
                    let text = if r == 0xFF { "what it says" } else { "how much there is" };
                    told.say(t, "register", text.into(), vec![]);
                }
                _ => match crate::modules::ublox(&t.bytes) {
                    Some(Said(_, text, values)) => {
                        told.passed += 1;
                        told.say(t, "frame", text, values);
                    }
                    None => return None,
                },
            }
            continue;
        }
        let mut b = &t.bytes[..];
        if register < 0xFF {
            let n = (0xFF - register) as usize;
            if let (2, [h, l, ..]) = (n, b) {
                let n = u16::from_be_bytes([*h, *l]);
                told.say(t, "length", format!("{n} bytes to read"), vec![]);
            }
            b = &b[n.min(b.len())..];
            if b.is_empty() {
                // (read on, it goes on to the stream)
                register = 0xFF;
                continue;
            }
        }
        register = 0xFF;
        // (nothing to say: all ones)
        let (before, mut said) = (stream.len(), vec![]);
        stream.extend_from_slice(b);
        let mut values = vec![];
        let mut at = 0;
        while at < stream.len() {
            match sentence(&stream[at..]) {
                Taken::Said(Said(n, text, v)) => {
                    at += n;
                    told.passed += 1;
                    said.push(text);
                    values = if v.is_empty() { values } else { v };
                }
                Taken::Broken(n) => {
                    at += n;
                    told.failed += 1;
                }
                Taken::Nothing => at += 1,
                Taken::More => break,
            }
        }
        stream.drain(..at);
        let text = match said.len() {
            0 if before == 0 && b.iter().all(|x| *x == 0xFF) => "nothing to say".into(),
            0 => format!("{} bytes", b.len()),
            _ => said.join(" | "),
        };
        told.say(t, "stream", text, values);
    }
    told.checked(device, addr)
}

/// What stands at the start of a receiver's stream.
enum Taken {
    Said(Said),
    /// so many bytes whose check does not hold
    Broken(usize),
    /// no sentence starts here
    Nothing,
    /// a sentence that is not whole yet
    More,
}

fn sentence(b: &[u8]) -> Taken {
    match b {
        [0xB5, 0x62, ..] | [0xB5] => match crate::modules::ublox(b) {
            Some(s) => Taken::Said(s),
            None if b.len() < 6 => Taken::More,
            None => {
                let n = 8 + u16::from_le_bytes([b[4], b[5]]) as usize;
                if n <= b.len() {
                    Taken::Broken(2)
                } else if n <= 1024 {
                    Taken::More
                } else {
                    Taken::Nothing
                }
            }
        },
        [b'$', rest @ ..] => {
            let Some(n) = rest.iter().position(|c| !matches!(c, b' '..=b'~') || *c == b'*') else {
                return if rest.len() > 90 { Taken::Nothing } else { Taken::More };
            };
            let sum = match &rest[n..] {
                [b'*', h, l, ..] => std::str::from_utf8(&[*h, *l])
                    .ok()
                    .and_then(|x| u8::from_str_radix(x, 16).ok()),
                [b'*', ..] => return Taken::More,
                _ => return Taken::Nothing,
            };
            if sum != Some(rest[..n].iter().fold(0, |a, c| a ^ c)) {
                return Taken::Broken(1);
            }
            let body: String = rest[..n].iter().map(|c| *c as char).collect();
            Taken::Said(Said(n + 4, crate::serial::nmea(&body), vec![]))
        }
        _ => Taken::Nothing,
    }
}

/// Maxim's bridge to 1-Wire: what it does on that bus, a byte or a bit at a time.
pub(crate) fn onewire_bridge(device: &str, addr: i64, txs: &[Tx]) -> Option<Match> {
    const ROM: [(u32, &str); 5] = [
        (0x33, "read ROM"),
        (0x55, "match ROM"),
        (0xCC, "skip ROM"),
        (0xEC, "search alarms"),
        (0xF0, "search ROM"),
    ];
    let mut told = Told::default();
    // (`from`: what a read gives; `first`: the next byte is the first after a reset)
    let (mut from, mut first, mut resets, mut sent) = (0xF0u8, false, 0, 0);
    for t in own(addr, txs) {
        if t.read == Some(true) {
            let b = *t.bytes.last().expect("not empty");
            let text = match from {
                0xF0 if b & 1 != 0 => "busy".into(),
                0xF0 if first && b & 4 != 0 => "its line is held low".into(),
                0xF0 if first && b & 2 != 0 => "somebody is there".into(),
                0xF0 if first => "nobody answers".into(),
                0xF0 => "ready".into(),
                0xE1 => format!("0x{b:02x}"),
                _ => format!("set to 0x{b:02x}"),
            };
            let what = if from == 0xE1 { "data" } else { "status" };
            told.say(t, what, text, vec![]);
            continue;
        }
        let text = match t.bytes[..] {
            [0xF0] => "reset".into(),
            [0xD2, c] if c >> 4 == !c & 0xF => format!("set up: 0x{:x}", c & 0xF),
            [0xE1, p @ (0xF0 | 0xE1 | 0xC3 | 0xD2)] => {
                from = p;
                told.say(t, "command", "read from there".into(), vec![]);
                continue;
            }
            [0xC3, c] if (0..8).any(|k| c == 0xF0 - 0xF * k) => format!("channel {}", c & 7),
            [0xB4] => {
                resets += 1;
                first = true;
                from = 0xF0;
                told.say(t, "command", "1-Wire: reset".into(), vec![]);
                continue;
            }
            [0xA5, b] => {
                sent += 1;
                match ROM.iter().find(|r| first && r.0 == b as u32) {
                    Some((_, said)) => format!("1-Wire: {said}"),
                    None => format!("1-Wire: write 0x{b:02x}"),
                }
            }
            [0x96] => "1-Wire: read a byte".into(),
            [0x87, b] if b & 0x7F == 0 => format!("1-Wire: a bit, {}", b >> 7),
            [0x78, b] if b & 0x7F == 0 => "1-Wire: the next bit of a search".into(),
            _ => return None,
        };
        (from, first) = (0xF0, false);
        told.say(t, "command", text, vec![]);
    }
    if resets == 0 || sent == 0 {
        return None;
    }
    let evidence = json!({"known_commands": told.messages.len(), "unknown_commands": 0});
    let evidence = evidence.as_object().expect("an object").clone();
    Some(told.of(device, "consistent", addr, evidence))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn txs(addr: i64, of: &[(bool, &[u8])]) -> Vec<Tx> {
        let one = |(k, (read, b)): (usize, &(bool, &[u8]))| Tx {
            s: json!(k * 10),
            e: json!(k * 10 + 9),
            addr,
            read: Some(*read),
            ack: true,
            bytes: b.to_vec(),
        };
        of.iter().enumerate().map(one).collect()
    }

    fn texts(m: &Match) -> Vec<&str> {
        m.messages.iter().map(|m| m["text"].as_str().unwrap()).collect()
    }

    #[test]
    fn an_nfc_reader_s_frames() {
        let card = [
            1, 0, 0, 0xFF, 0x0C, 0xF4, 0xD5, 0x4B, 1, 1, 0, 4, 8, 4, 0xDE, 0xAD, 0xBE, 0xEF, 0x85, 0, 0,
        ];
        let sum = card[6..18].iter().fold(0u8, |a, b| a.wrapping_add(*b));
        let mut card = card.to_vec();
        card[18] = 0u8.wrapping_sub(sum);
        let t = txs(
            0x24,
            &[
                (false, &[0, 0, 0xFF, 2, 0xFE, 0xD4, 2, 0x2A, 0]),
                (true, &[0]),
                (true, &[1]),
                (true, &[1, 0, 0, 0xFF, 0, 0xFF, 0]),
                (true, &[1, 0, 0, 0xFF, 6, 0xFA, 0xD5, 3, 0x32, 1, 6, 7, 0xE8, 0]),
                (true, &card),
            ],
        );
        let m = pn532("PN532", 0x24, &t).unwrap();
        assert_eq!(m.level, "identified");
        let said = texts(&m);
        assert_eq!(
            said,
            [
                "firmware version",
                "not ready",
                "ready",
                "ACK",
                "PN532, firmware 1.6",
                "card de ad be ef"
            ]
        );
        assert_eq!(m.messages[5]["values"][0]["value"], "deadbeef");
        // another part there: registers
        assert!(pn532("PN532", 0x24, &txs(0x24, &[(false, &[0x0F]), (true, &[1])])).is_none());
    }

    #[test]
    fn a_key_chip_s_commands() {
        let with_crc = |b: &[u8]| [b, &key_crc(b)].concat();
        // (its answers as its data sheet gives them: awake, and a command done)
        assert_eq!(with_crc(&[4, 0x11]), [4, 0x11, 0x33, 0x43]);
        assert_eq!(with_crc(&[4, 0]), [4, 0, 3, 0x40]);
        let ask = |b: &[u8]| [&[3][..], &with_crc(b)].concat();
        let (info, random) = (ask(&[7, 0x30, 0, 0, 0]), ask(&[7, 0x1B, 0, 0, 0]));
        let config = ask(&[7, 2, 0x80, 0, 0]);
        let revision = with_crc(&[7, 0, 0, 0x60, 2]);
        let number = with_crc(&[&[35][..], &[0x5A; 32]].concat());
        let t = txs(
            0x60,
            &[
                (true, &[4, 0x11, 0x33, 0x43]),
                (false, &info),
                (true, &[0xFF; 7]),
                (true, &revision),
                (false, &random),
                (true, &number[..1]),
                (true, &number[1..]),
                (false, &config),
                (false, &[1]),
            ],
        );
        let m = key_chip("ATECC608 / ATSHA204", 0x60, &t).unwrap();
        assert_eq!((m.device.as_str(), m.level), ("ATECC608", "identified"));
        let said = texts(&m);
        assert_eq!(said[..4], ["awake", "which revision", "not ready", "revision 00006002"]);
        assert_eq!(said[4..6], ["random number", "35 bytes to read"]);
        assert!(said[6].starts_with("answer: 5a5a"), "{said:?}");
        assert_eq!(said[7..], ["read 32 bytes of the configuration at 0x0000", "sleep"]);
        // a DAC at its address
        assert!(key_chip("ATECC608", 0x60, &txs(0x60, &[(false, &[0x0F, 0xFF])])).is_none());
    }

    #[test]
    fn a_receiver_s_sentences_over_i2c() {
        let line = b"$GNGLL,4717.11,N,00833.91,E,092321.00,A,A*";
        let sum = line[1..line.len() - 1].iter().fold(0u8, |a, b| a ^ b);
        let line = [&line[..], format!("{sum:02X}\r\n").as_bytes()].concat();
        let rate = [0xB5, 0x62, 6, 8, 0, 0, 0x0E, 0x30];
        let n = [0, line.len() as u8];
        let t = txs(
            0x42,
            &[
                (false, &rate),
                (false, &[0xFD]),
                (true, &n),
                (true, &line[..32]),
                (true, &line[32..]),
                (true, &[0xFF; 8]),
            ],
        );
        let m = satellites("u-blox", 0x42, &t).unwrap();
        assert_eq!(m.level, "identified");
        let said = texts(&m);
        assert_eq!(
            said[1..4],
            [
                "how much there is",
                &format!("{} bytes to read", line.len()),
                "32 bytes"
            ]
        );
        assert!(said[0].contains("RATE") && said[4].contains("GNGLL"), "{said:?}");
        assert_eq!(said[5], "nothing to say");
        // others there: registers
        assert!(satellites("u-blox", 0x42, &txs(0x42, &[(false, &[0x0F]), (true, &[0x3D])])).is_none());
        assert!(satellites("u-blox", 0x42, &txs(0x42, &[(true, &[0xFF, 0xFF])])).is_none());
    }

    #[test]
    fn a_bridge_to_1_wire() {
        let t = txs(
            0x18,
            &[
                (false, &[0xF0]),
                (false, &[0xD2, 0xE1]),
                (false, &[0xB4]),
                (true, &[3]),
                (true, &[2]),
                (false, &[0xA5, 0xCC]),
                (true, &[0]),
                (false, &[0xA5, 0x44]),
                (false, &[0x96]),
                (false, &[0xE1, 0xE1]),
                (true, &[0x91]),
            ],
        );
        let m = onewire_bridge("DS2482", 0x18, &t).unwrap();
        assert_eq!(m.level, "consistent");
        assert_eq!(
            texts(&m),
            [
                "reset",
                "set up: 0x1",
                "1-Wire: reset",
                "busy",
                "somebody is there",
                "1-Wire: skip ROM",
                "ready",
                "1-Wire: write 0x44",
                "1-Wire: read a byte",
                "read from there",
                "0x91"
            ]
        );
        assert!(onewire_bridge("DS2482", 0x18, &txs(0x18, &[(false, &[0x0F]), (true, &[0x33])])).is_none());
    }
}
