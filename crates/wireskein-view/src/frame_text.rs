//! What a bus's item reads as in its lane: as one writes it for that bus ("0x120 19 80 no ACK", "W phy 26 reg 27
//! 0x5699"), not its fields' names. The rows of the window and of an export keep every field by its name.

use crate::names;
use serde_json::Value;

fn num(it: &Value, k: &str) -> Option<i64> {
    it.get(k).and_then(|v| v.as_i64())
}

fn word<'a>(it: &'a Value, k: &str) -> Option<&'a str> {
    it.get(k).and_then(|v| v.as_str()).filter(|s| !s.is_empty())
}

fn is(it: &Value, k: &str, v: bool) -> bool {
    it.get(k) == Some(&Value::Bool(v))
}

/// Bytes in hex two by two: "1980" as "19 80".
fn pairs(hex: &str) -> String {
    if !hex.is_ascii() {
        return hex.into();
    }
    let two: Vec<&str> = (0..hex.len())
        .step_by(2)
        .map(|i| &hex[i..(i + 2).min(hex.len())])
        .collect();
    two.join(" ")
}

/// The bytes one LED of a strip takes, by what a sending to it holds (its bytes in hex): three, or four where that is
/// no whole number of three (red, green, blue and white). None: neither, no LED strip's.
pub(crate) fn led_bytes(hex: &str) -> Option<usize> {
    let n = hex.len() / 2;
    [3, 4]
        .into_iter()
        .find(|&k| n > 0 && hex.is_ascii() && n.is_multiple_of(k))
}

fn bytes(it: &Value, k: &str) -> Option<String> {
    word(it, k).map(pairs)
}

const SHOWN: usize = 32; // the words written of a parallel bus's, at most

/// Words of `size` bytes in hex, the first of them, and how many there are where that is not all.
fn some_words(hex: &str, size: usize, what: &str) -> String {
    if !hex.is_ascii() {
        return hex.into();
    }
    let n = hex.len() / 2 / size;
    let two = |w: &[u8]| String::from_utf8_lossy(w).into_owned();
    let first: Vec<String> = hex.as_bytes().chunks(2 * size).take(SHOWN).map(two).collect();
    let first = first.join(" ");
    if n > SHOWN {
        format!("{first} \u{2026} ({n} {what})")
    } else {
        first
    }
}

/// A hex string's bytes.
fn raw(it: &Value, k: &str) -> Vec<u8> {
    let h = word(it, k).filter(|h| h.is_ascii()).unwrap_or("");
    let two = h.as_bytes().as_chunks::<2>().0.iter();
    two.filter_map(|x| u8::from_str_radix(std::str::from_utf8(x).ok()?, 16).ok())
        .collect()
}

fn hex(it: &Value, k: &str, digits: usize) -> Option<String> {
    num(it, k).map(|v| format!("0x{v:0digits$x}"))
}

/// What a display was sent in a transfer, its commands told from what goes with them by its line D/C (`dc`, 00 with a
/// command's byte): "2A: 00 00 00 07 / 2B: 00 00", no more of it than `most` bytes.
pub(crate) fn commands_apart(sent: &str, dc: &str, most: usize) -> String {
    let mut t = String::new();
    let mut before = None;
    if !sent.is_ascii() || !dc.is_ascii() {
        return sent.into();
    }
    for (b, d) in sent.as_bytes().chunks(2).zip(dc.as_bytes().chunks(2)).take(most) {
        let b = String::from_utf8_lossy(b);
        let command = d == b"00";
        t += match (before, command) {
            (None, _) => "",
            (Some(true), false) => ": ",
            (Some(false), true) => " / ",
            _ => " ",
        };
        t += &if command { b.to_uppercase() } else { b.to_string() };
        before = Some(command);
    }
    t
}

/// The text and its short form; None for a protocol, or an item of it, not known here (`analysis::item_text` writes it).
pub fn frame_text(it: &Value, protocol: &str) -> Option<(String, String)> {
    let mut p: Vec<String> = vec![];
    let mut short = None;
    match protocol {
        "can" => {
            // (one an error flag broke has no length nor data, and its identifier only where that came before)
            let broken = is(it, "ok", false) && word(it, "error").is_some();
            let id = num(it, "id");
            if !broken {
                id.and(it.get("dlc"))?;
            }
            let wide = num(it, "ide") == Some(1) || is(it, "ide", true) || is(it, "ext", true);
            if let Some(id) = id {
                p.push(if wide {
                    format!("0x{id:08x}")
                } else {
                    format!("0x{id:03x}")
                });
                short = Some(p[0][2..].to_string());
            }
            if is(it, "fd", true) {
                p.push("FD".into());
            }
            if is(it, "rtr", true) || num(it, "rtr") == Some(1) {
                p.push("RTR".into());
            }
            p.extend(bytes(it, "data"));
            // (a car's diagnostics: what is asked and answered)
            if let Some(t) = word(it, "text") {
                p.push(format!("({t})"));
                short = Some(t.into());
            }
            if is(it, "ack", false) {
                p.push("no ACK".into());
            }
        }
        "lin" => {
            p.push(hex(it, "id", 2)?);
            p.extend(bytes(it, "data"));
            // (the two identifiers kept for the master's requests and their answers)
            let said = match (num(it, "id")?, raw(it, "data").first()) {
                (0x3C, Some(0)) => Some("go to sleep"),
                (0x3C, _) => Some("diagnostic request"),
                (0x3D, _) => Some("diagnostic answer"),
                _ => None,
            };
            p.extend(said.map(|t| format!("({t})")));
            if is(it, "answered", false) {
                p.push("no answer".into());
            }
        }
        "dmx512" => {
            let start = num(it, "start_code")?;
            if let Some(t) = names::rdm(&raw(it, "data")).filter(|_| start == 0xCC) {
                p.push(t);
                short = Some("RDM".into());
            } else {
                p.push(format!("SC {start:02x}:"));
                p.extend(bytes(it, "data"));
                short = Some("DMX".into());
            }
        }
        "mdio" => {
            let op = word(it, "op")?;
            p.push(op.into());
            p.push(format!("phy {}", num(it, "phy")?));
            if let Some(r) = num(it, "reg") {
                p.push(format!("reg {r}"));
                short = Some(format!("{op}{r}"));
            }
            if let Some(d) = num(it, "dev") {
                p.push(format!("dev {d}"));
                p.extend(hex(it, "addr", 4).map(|a| format!("[{a}]")));
            }
            let nobody = is(it, "answered", false);
            p.extend(if nobody {
                Some("no answer".into())
            } else {
                hex(it, "data", 4)
            });
            let named = num(it, "reg").and_then(names::phy_register);
            p.extend(named.map(|n| format!("({n})")));
        }
        "ps2" => {
            if is(it, "host", true) {
                p.push("host:".into());
            }
            p.push(hex(it, "data", 2)?);
            if let Some(t) = word(it, "text") {
                p.push(t.into());
                // (a key let go of, in a box of a few letters)
                short = Some(t.replace(" released", "\u{2191}"));
            }
        }
        "usb" => {
            // (a packet, or a transaction: its token, its data, its handshake)
            p.push(word(it, "token").or(word(it, "pid"))?.into());
            short = Some(p[0].clone());
            if let (Some(a), Some(e)) = (num(it, "addr"), num(it, "endp")) {
                p.push(format!("{a}.{e}"));
            }
            p.extend(num(it, "frame").map(|f| f.to_string()));
            let setup = it.get("setup").and_then(|s| word(s, "request"));
            p.extend(setup.map(String::from));
            p.extend(bytes(it, "data"));
            p.extend(word(it, "handshake").map(String::from));
        }
        "usb_pd" => {
            let sop = word(it, "sop")?;
            if sop != "SOP" {
                p.push(sop.into());
            }
            p.extend(word(it, "type").map(|t| t.replace('_', " ")));
            for o in it.get("objects").and_then(|o| o.as_array()).into_iter().flatten() {
                p.extend(o.as_u64().map(|o| format!("0x{o:08x}")));
            }
        }
        "i2s" => {
            if let Some(slots) = it.get("slots").and_then(|s| s.as_array()) {
                p.extend(slots.iter().map(|s| s.to_string()));
            } else {
                it.get("left").or(it.get("right"))?;
                for (k, name) in [("left", "L"), ("right", "R")] {
                    p.extend(num(it, k).map(|v| format!("{name} {v}")));
                }
            }
        }
        "spdif" => {
            p.push(word(it, "preamble")?.into());
            p.push(num(it, "audio")?.to_string());
        }
        "jtag" => {
            let t = word(it, "type")?;
            p.push(format!("{t} {} bits", num(it, "bits")?));
            short = Some(t.into());
            for (k, name) in [("tdi", "TDI"), ("tdo", "TDO")] {
                p.extend(word(it, k).map(|v| format!("{name} 0x{v}")));
            }
        }
        "onewire" => {
            // (one the recording ended before a device could answer has none)
            if !is(it, "complete", false) {
                it.get("presence")?;
            }
            p.push("RESET".into());
            // (in words, where its bytes are known)
            if let Some(t) = word(it, "text") {
                p.push(t.into());
                let v = &it["values"][0];
                short = v["value"]
                    .as_f64()
                    .map(|x| format!("{x} {}", v["unit"].as_str().unwrap_or("")));
            } else if is(it, "presence", false) {
                p.push("no device".into());
            } else {
                p.extend(bytes(it, "data"));
            }
        }
        "cec" => {
            let (a, b) = (num(it, "initiator")?, num(it, "destination")?);
            short = Some(format!("{a}\u{2192}{b}"));
            let (a, b) = (names::cec_device(a, true), names::cec_device(b, false));
            p.push(format!("{a} \u{2192} {b}"));
            if let Some(n) = num(it, "opcode") {
                let said = names::cec_message(n, &raw(it, "data"));
                p[0] += ":";
                p.push(said.unwrap_or_else(|| format!("{n:02x} {}", bytes(it, "data").unwrap_or_default())));
            }
        }
        "swim" => {
            p.push(word(it, "cmd")?.into());
            p.extend(hex(it, "addr", 4));
            p.extend(bytes(it, "data"));
        }
        // (one not read whole: how much of it was)
        "dali" if it.get("data").is_none() => p.push(format!("{} bits", num(it, "bits")?)),
        "dali" => {
            let v = num(it, "data")?;
            if word(it, "kind")? == "backward" {
                p.push(format!("answer 0x{v:02x}"));
                short = Some(format!("0x{v:02x}"));
            } else if let Some((name, has)) = num(it, "addr_byte")
                .filter(|_| word(it, "to") == Some("special"))
                .and_then(names::dali_special)
            {
                p.push(name.into());
                p.extend(has.then(|| format!("0x{v:02x}")));
            } else {
                let to = word(it, "to").unwrap_or("?");
                p.push(match num(it, "address") {
                    Some(a) => format!("{to} {a}:"),
                    None => format!("{to}:"),
                });
                p.push(match word(it, "selector") {
                    Some("arc_power") if v == 255 => "stop fading".into(),
                    Some("arc_power") => format!("level {v}"),
                    Some("command") => names::dali_command(v).unwrap_or_else(|| format!("0x{v:02x}")),
                    _ => format!("0x{v:02x}"),
                });
            }
        }
        "dcc" => {
            let b = bytes(it, "bytes")?;
            let sent = raw(it, "bytes");
            let address = num(it, "address");
            // (a long address takes two bytes; the last is the check's)
            let at = 1 + is(it, "long", true) as usize;
            // (one the recording cut: its last byte is no check's)
            let said = address
                .filter(|_| !is(it, "complete", false))
                .and(sent.get(at..sent.len().saturating_sub(1)))
                .and_then(names::dcc_instruction);
            if word(it, "address") == Some("idle") {
                p.push("idle".into());
            } else if let (Some(a), Some(t)) = (address, said) {
                p.push(format!("loco {a}: {t}"));
            } else {
                p.extend(address.map(|a| format!("{a}:")));
                p.push(b);
            }
        }
        "sent" => {
            let data = it.get("data")?.as_array()?;
            p.push(format!("status {}", num(it, "status")?));
            p.push(
                data.iter()
                    .filter_map(|d| d.as_u64())
                    .map(|d| format!("{d:x}"))
                    .collect(),
            );
        }
        "j1850" => p.push(bytes(it, "bytes")?),
        "wiegand" => match (num(it, "facility"), num(it, "card")) {
            (Some(f), Some(c)) => p.push(format!("{f}, {c}")),
            _ => p.push(format!("0x{}", word(it, "value")?)),
        },
        "sdmmc" => {
            let dir = word(it, "dir")?;
            match num(it, "index").filter(|_| dir == "CMD" || dir == "RSP") {
                Some(i) if dir == "CMD" => {
                    p.push(format!("CMD{i}"));
                    short = Some(p[0].clone());
                    p.extend(names::sd_command(i).map(String::from));
                }
                Some(i) => {
                    p.push(format!("RSP CMD{i}"));
                    short = Some(format!("RSP {i}"));
                }
                None => p.push(dir.into()),
            }
            for k in ["arg", "ocr", "reg0", "reg1", "reg2", "reg3"] {
                p.extend(hex(it, k, if k == "reg3" { 6 } else { 8 }));
            }
            p.extend(is(it, "answered", false).then(|| "no answer".into()));
        }
        // (a reading of the second input says so; the first's gains do not change what it is of)
        "caliper" | "sht1x" | "joybus" | "hub75" | "ssi" | "i3c" => p.push(word(it, "text")?.into()),
        "hx711" => {
            p.extend(word(it, "input").filter(|i| i.starts_with('B')).map(|_| "B:".into()));
            p.push(num(it, "value")?.to_string());
        }
        // a motor's command: how fast (0 to 2047; under 48 a command of its own, but 0: stop)
        "dshot" => p.push(num(it, "throttle")?.to_string()),
        // (a remote's: held down it says that alone)
        "ir_nec" => {
            if is(it, "repeat", true) {
                p.push("repeat".into());
            } else if !is(it, "complete", false) {
                p.push(format!(
                    "addr {}",
                    hex(it, "addr", if is(it, "ext", true) { 4 } else { 2 })?
                ));
                p.extend(hex(it, "cmd", 2).map(|c| format!("cmd {c}")));
                p.extend(is(it, "cmd_ok", false).then(|| "ERROR".into()));
                short = hex(it, "cmd", 2);
            }
        }
        "ook" => p.push(word(it, "value")?.into()),
        "hd44780" => p.push(word(it, "text")?.into()),
        // an EEPROM's command, or the chip busy after one
        "microwire" => {
            // (a command that is none says that alone)
            if let Some(op) = word(it, "op") {
                let at = hex(it, "addr", 2);
                let end = if it.get("data").is_some() { ":" } else { "" };
                p.push(match &at {
                    Some(a) => format!("{op} {a}{end}"),
                    None => format!("{op}{end}"),
                });
                short = Some(at.map_or(op.into(), |a| format!("{} {a}", &op[..1])));
                let words = num(it, "words").unwrap_or(1).max(1) as usize;
                p.extend(word(it, "data").map(|d| some_words(d, (d.len() / 2 / words).max(1), "words")));
            }
        }
        // (a display's: a command, or what goes with it: a screen's pixels are many)
        "lcd8080" => {
            if let Some(v) = word(it, "value") {
                let command = is(it, "command", true);
                p.push(if command {
                    format!("CMD {}", v.to_uppercase())
                } else {
                    v.into()
                });
                short = command.then(|| format!("C {}", v.to_uppercase()));
            } else if let Some(c) = word(it, "command") {
                p.push(format!("CMD {}", c.to_uppercase()));
                short = Some(format!("C {}", c.to_uppercase()));
            } else {
                p.push(some_words(word(it, "data")?, 1, "bytes"));
            }
        }
        // (a word, or a transfer of them)
        "parallel" => match word(it, "value") {
            Some(v) => p.push(v.into()),
            None => {
                let (d, n) = (word(it, "data")?, num(it, "words")?.max(1) as usize);
                p.push(some_words(d, (d.len() / 2 / n).max(1), "words"));
            }
        },
        "dht" => {
            let of = |k: &str| it.get(k).and_then(|v| v.as_f64());
            p.push(format!("{} \u{b0}C", of("t")?));
            p.push(format!("{} %", of("rh")?));
        }
        // an LED strip's LED (its bytes in the order sent), and a sending to the strip
        "rgb_led" => {
            let data = word(it, "data")?;
            if it.get("led").is_some() {
                short = Some(data.into());
            } else if let Some(k) = led_bytes(data) {
                let n = data.len() / 2 / k;
                p.push(format!("{n} LED{}", if n == 1 { "" } else { "s" }));
                short = Some(p[0].clone());
            }
            p.push(pairs(data));
        }
        // (a chip's with no address: `analysis::turned_row`)
        "i2c" if it.get("addr").is_none() => {
            let data = word(it, "data")?;
            p.push(pairs(data));
            short = data.get(..2).map(String::from);
        }
        // a serial flash's selection, and each part of it where it lies (a plain SPI's transfer has neither)
        "spi" if it.get("cmd").is_some() => {
            p.push(word(it, "text")?.into());
            short = if is(it, "answered", false) {
                word(it, "cmd").map(|c| format!("{c} \u{d7}"))
            } else {
                word(it, "cmd").map(String::from)
            };
        }
        "spi" if it.get("lines").is_some() => {
            p.push(word(it, "name")?.into());
            short = Some(word(it, "command").unwrap_or("...").to_uppercase());
            p.extend(word(it, "address").map(|a| format!("0x{a}")));
            p.extend(bytes(it, "data"));
        }
        // a display's byte that is a command, and a transfer to it (`analysis::display_rows`)
        "spi" if is(it, "command", true) => {
            let v = num(it, "value")?;
            p.push(format!("CMD {v:02X}"));
            short = Some(format!("C {v:02X}"));
        }
        "spi" if it.get("dc").is_some() => {
            let mut lines = it
                .as_object()?
                .iter()
                .filter(|(k, _)| *k != "dc")
                .filter_map(|(_, v)| v.as_str());
            let (sent, None) = (lines.next()?, lines.next()) else {
                return None;
            };
            let dc = word(it, "dc")?;
            p.push(commands_apart(sent, dc, usize::MAX));
            short = Some(commands_apart(sent, dc, 1));
        }
        // (a clocked bus not known: what a transfer carries, and how long that is)
        "sync_unknown" => {
            let bits = num(it, "bits")?;
            let lines = it.as_object()?.iter().filter_map(|(_, v)| v.as_str());
            let sent = lines.collect::<Vec<_>>().join(" / ");
            // (its framing alone: when, and how many)
            if sent.is_empty() {
                return None;
            }
            p.push(format!("{sent} ({bits} bits)"));
            short = Some(sent);
        }
        "spi" => match (word(it, "kind")?, word(it, "value")) {
            ("command", Some(v)) => p.push(v.to_uppercase()),
            ("address", Some(v)) => p.push(format!("0x{v}")),
            ("mode", Some(v)) => p.push(format!("M {v}")),
            ("dummy", _) => {
                p.push(format!("dummy {}", num(it, "clocks")?));
                short = Some("\u{b7}".into());
            }
            (_, Some(v)) => p.push(v.into()),
            _ => return None,
        },
        _ => return None,
    }
    // (in words as well: a colour alone says nothing in print, nor to everyone)
    let unsaid = !is(it, "ack", false) && (is(it, "ok", false) || is(it, "checksum_ok", false));
    if unsaid || it.get("error").is_some_and(|e| e.is_string() && e != "ack_delimiter") {
        p.push("ERROR".into());
    }
    if is(it, "acked", false) {
        p.push("no ACK".into());
    }
    if is(it, "complete", false) {
        p.push("...".into());
    }
    let short = short.unwrap_or_else(|| first_words(p[0].trim_start_matches("0x")));
    Some((p.join(" "), short))
}

/// The first words of `t`, about eight characters of them; of a word longer than that its beginning and "…".
fn first_words(t: &str) -> String {
    let mut out = String::new();
    for w in t.split(' ') {
        if !out.is_empty() && out.chars().count() + 1 + w.chars().count() > 8 {
            break;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(w);
    }
    if out.chars().count() > 10 {
        out = out.chars().take(8).chain(['\u{2026}']).collect();
    }
    out.trim_end_matches([':', ',']).into()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_key_let_go_of_is_short() {
        let it = json!({"data": 0x1C, "text": "A released", "ok": true});
        let said = frame_text(&it, "ps2").unwrap();
        assert_eq!((said.0.as_str(), said.1.as_str()), ("0x1c A released", "A\u{2191}"));
    }

    #[test]
    fn a_short_text_is_whole_words() {
        for (t, want) in [
            ("loco 3: speed 4 of 126, forward", "loco 3"),
            ("68 6a f1 01 00 17", "68 6a f1"),
            ("scratchpad", "scratchpad"),
            ("0123456789abcdef", "01234567\u{2026}"),
            ("repeat", "repeat"),
        ] {
            assert_eq!(first_words(t), want);
        }
    }

    #[test]
    fn each_bus_s_item_reads_as_one_writes_it() {
        let of = |protocol: &str, it: Value| frame_text(&it, protocol).map(|(full, _)| full).unwrap_or_default();
        for (protocol, it, want) in [
            (
                "can",
                json!({"s": 1, "id": 0x120, "ide": 0, "dlc": 2, "data": "1980", "ack": true, "ok": true}),
                "0x120 19 80",
            ),
            (
                "can",
                json!({"id": 0x1fe, "ide": 1, "dlc": 0, "data": "", "ack": false, "ok": false, "error": "ack_delimiter"}),
                "0x000001fe no ACK",
            ),
            (
                "can",
                json!({"id": 1, "ide": 0, "dlc": 1, "data": "ff", "ack": true, "ok": false, "error": "eof"}),
                "0x001 ff ERROR",
            ),
            (
                "can",
                json!({"id": 0x2a4, "ide": 0, "ok": false, "error": "data"}),
                "0x2a4 ERROR",
            ),
            ("can", json!({"ok": false, "error": "arbitration"}), "ERROR"),
            (
                "can",
                json!({"id": 0x66, "ide": 0, "dlc": 5, "data": "035d", "ack": true, "ok": true, "fd": true}),
                "0x066 FD 03 5d",
            ),
            (
                "lin",
                json!({"id": 0x12, "data": "0102", "ok": false}),
                "0x12 01 02 ERROR",
            ),
            (
                "mdio",
                json!({"op": "W", "phy": 26, "reg": 27, "data": 22169, "ok": true}),
                "W phy 26 reg 27 0x5699",
            ),
            (
                "mdio",
                json!({"op": "R", "phy": 4, "reg": 27, "data": 65535, "answered": false}),
                "R phy 4 reg 27 no answer",
            ),
            (
                "mdio",
                json!({"op": "R", "phy": 1, "dev": 3, "addr": 18, "data": 1, "ok": true}),
                "R phy 1 dev 3 [0x0012] 0x0001",
            ),
            (
                "usb",
                json!({"token": "OUT", "addr": 82, "endp": 12, "data_pid": "DATA0", "data": "12ab", "handshake": "ACK"}),
                "OUT 82.12 12 ab ACK",
            ),
            ("usb", json!({"pid": "SOF", "frame": 1234, "ok": true}), "SOF 1234"),
            ("i2s", json!({"left": -5, "right": 7}), "L -5 R 7"),
            ("i2s", json!({"slots": [1, -2, 3]}), "1 -2 3"),
            (
                "jtag",
                json!({"type": "DR", "bits": 8, "tdi": "5b", "tdo": "b3"}),
                "DR 8 bits TDI 0x5b TDO 0xb3",
            ),
            ("onewire", json!({"presence": true, "data": "cc44"}), "RESET cc 44"),
            ("onewire", json!({"presence": false}), "RESET no device"),
            (
                "onewire",
                json!({"presence": true, "data": "cc44", "text": "skip ROM, convert temperature"}),
                "RESET skip ROM, convert temperature",
            ),
            (
                "ir_nec",
                json!({"addr": 4, "cmd": 8, "cmd_ok": true, "ext": false, "repeat": false}),
                "addr 0x04 cmd 0x08",
            ),
            ("ir_nec", json!({"repeat": true}), "repeat"),
            ("ir_nec", json!({"repeat": false, "complete": false}), "..."),
            ("onewire", json!({"data": "", "complete": false}), "RESET ..."),
            (
                "lin",
                json!({"id": 0x11, "data": "", "answered": false}),
                "0x11 no answer",
            ),
            (
                "lin",
                json!({"id": 0x3C, "data": "00ffffffffffffff"}),
                "0x3c 00 ff ff ff ff ff ff ff (go to sleep)",
            ),
            (
                "dmx512",
                json!({"start_code": 0xCC, "data": "0118123456789abccba987654321000100000020006000040d"}),
                "RDM GET device info, to 1234:56789abc",
            ),
            (
                "dmx512",
                json!({"start_code": 0xCC, "data": "011a1234"}),
                "SC cc: 01 1a 12 34",
            ),
            (
                "can",
                json!({"id": 0x7E8, "ide": 0, "dlc": 4, "data": "03410d32", "text": "speed 50 km/h", "ack": true}),
                "0x7e8 03 41 0d 32 (speed 50 km/h)",
            ),
            ("ps2", json!({"data": 0x1C, "text": "A", "ok": true}), "0x1c A"),
            ("ps2", json!({"data": 0xE0, "ok": true}), "0xe0"),
            (
                "ps2",
                json!({"data": 0xED, "text": "set LEDs", "host": true, "ok": true}),
                "host: 0xed set LEDs",
            ),
            (
                "cec",
                json!({"initiator": 0, "destination": 4, "opcode": 0x36, "data": "", "acked": true}),
                "TV \u{2192} Playback 1: Standby",
            ),
            (
                "dali",
                json!({"kind": "forward", "to": "short", "address": 3, "selector": "command", "addr_byte": 7, "data": 144}),
                "short 3: query status",
            ),
            (
                "dali",
                json!({"kind": "forward", "to": "broadcast", "selector": "arc_power", "addr_byte": 254, "data": 128}),
                "broadcast: level 128",
            ),
            ("dali", json!({"kind": "backward", "data": 232}), "answer 0xe8"),
            (
                "dcc",
                json!({"address": 3, "bytes": "033f85b9", "ok": true}),
                "loco 3: speed 4 of 126, forward",
            ),
            (
                "dcc",
                json!({"address": 3, "bytes": "03e404e3", "ok": true}),
                "3: 03 e4 04 e3",
            ),
            ("dcc", json!({"address": "idle", "bytes": "ff00ff", "ok": true}), "idle"),
            (
                "dcc",
                json!({"address": 3, "bytes": "033f85", "complete": false}),
                "3: 03 3f 85 ...",
            ),
            ("dali", json!({"bits": 5, "complete": false}), "5 bits ..."),
            ("usb_pd", json!({"sop": "SOP", "complete": false}), "..."),
            (
                "rgb_led",
                json!({"s": 1, "e": 9, "led": 0, "data": "ff0000"}),
                "ff 00 00",
            ),
            (
                "rgb_led",
                json!({"s": 1, "e": 9, "bits": 48, "data": "ff000000ff00"}),
                "2 LEDs ff 00 00 00 ff 00",
            ),
            (
                "rgb_led",
                json!({"s": 1, "e": 9, "bits": 32, "data": "ff000080"}),
                "1 LED ff 00 00 80",
            ),
            ("rgb_led", json!({"s": 1, "e": 9, "bits": 16, "data": "ffee"}), "ff ee"),
            (
                "cec",
                json!({"initiator": 4, "destination": 0, "acked": false, "complete": true}),
                "Playback 1 \u{2192} TV no ACK",
            ),
            (
                "spi",
                json!({"command": "eb", "name": "QUAD_IO_READ", "lines": "1-4-4", "address": "123450", "mode": "ff",
                       "data": "4b12"}),
                "QUAD_IO_READ 0x123450 4b 12",
            ),
            ("spi", json!({"kind": "address", "value": "123450"}), "0x123450"),
            ("spi", json!({"kind": "dummy", "clocks": 4}), "dummy 4"),
            (
                "spi",
                json!({"cmd": "CMD17", "arg": 0, "r1": 0, "text": "CMD17 read block 0"}),
                "CMD17 read block 0",
            ),
            // (a display's: its commands told from what goes with them)
            (
                "spi",
                json!({"s": 1, "e": 9, "pin": "SDA", "value": 42, "command": true}),
                "CMD 2A",
            ),
            (
                "spi",
                json!({"s": 1, "e": 9, "SDA": "112a00072c3c7e", "dc": "0000ffff00ffff", "period_ns": 100.0}),
                "11 2A: 00 07 / 2C: 3c 7e",
            ),
            (
                "dht",
                json!({"t": 21.5, "rh": 48.2, "checksum_ok": true}),
                "21.5 \u{b0}C 48.2 %",
            ),
            ("hx711", json!({"value": -1520, "input": "A128", "ok": true}), "-1520"),
            (
                "sht1x",
                json!({"command": "humidity", "raw": 848, "humidity": 28.4, "text": "28.4 %", "ok": true}),
                "28.4 %",
            ),
            (
                "joybus",
                json!({"command": "BUTTONS", "data": "01", "answer": "80000000", "text": "A, stick 0, 0", "ok": true}),
                "A, stick 0, 0",
            ),
            (
                "caliper",
                json!({"value": -0.5, "unit": "mm", "text": "-0.50 mm"}),
                "-0.50 mm",
            ),
            ("hx711", json!({"value": 377, "input": "B32", "ok": true}), "B: 377"),
            (
                "sync_unknown",
                json!({"s": 0, "e": 9, "bits": 12, "D": "1a5"}),
                "1a5 (12 bits)",
            ),
            ("dshot", json!({"value": "0aa0", "throttle": 85, "ok": true}), "85"),
            ("ook", json!({"bits": 24, "value": "a5c3f1"}), "a5c3f1"),
            ("hd44780", json!({"command": "TEXT", "text": "\"Hi\""}), "\"Hi\""),
            ("lcd8080", json!({"s": 1, "e": 2, "command": "2a"}), "CMD 2A"),
            ("lcd8080", json!({"s": 1, "e": 2, "data": "000a000d"}), "00 0a 00 0d"),
            ("lcd8080", json!({"value": "2a", "command": true}), "CMD 2A"),
            ("lcd8080", json!({"value": "0d"}), "0d"),
            ("parallel", json!({"value": "1a5"}), "1a5"),
            (
                "microwire",
                json!({"op": "READ", "addr": 5, "data": "4242cafe", "words": 2, "ok": true}),
                "READ 0x05: 4242 cafe",
            ),
            (
                "microwire",
                json!({"op": "WRAL", "data": "00ff", "words": 1, "ok": true}),
                "WRAL: 00ff",
            ),
            ("microwire", json!({"op": "BUSY", "ok": true}), "BUSY"),
            ("parallel", json!({"words": 2, "data": "01a50003"}), "01a5 0003"),
            (
                "sdmmc",
                json!({"dir": "CMD", "index": 17, "arg": 2048, "ok": true}),
                "CMD17 READ_SINGLE_BLOCK 0x00000800",
            ),
        ] {
            assert_eq!(of(protocol, it.clone()), want, "{protocol} {it}");
        }
        // (not one of these: as any item)
        assert!(frame_text(&json!({"s": 1, "e": 2, "bits": 8}), "can").is_none());
        assert!(frame_text(&json!({"value": 72, "ok": true}), "uart").is_none());
        assert!(frame_text(&json!({"s": 1, "e": 2, "D3": "9f00"}), "spi").is_none());
    }
}
