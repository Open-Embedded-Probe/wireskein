//! What a bus's item reads as in its lane: as one writes it for that bus ("0x120 19 80 no ACK", "W phy 26 reg 27
//! 0x5699"), not its fields' names. The rows of the window and of an export keep every field by its name.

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
            if is(it, "ack", false) {
                p.push("no ACK".into());
            }
        }
        "lin" => {
            p.push(hex(it, "id", 2)?);
            p.extend(bytes(it, "data"));
        }
        "dmx512" => {
            p.push(format!("SC {:02x}:", num(it, "start_code")?));
            p.extend(bytes(it, "data"));
            short = Some("DMX".into());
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
            p.extend(hex(it, "data", 4));
        }
        "ps2" => p.push(hex(it, "data", 2)?),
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
            it.get("presence")?;
            p.push("RESET".into());
            if is(it, "presence", false) {
                p.push("no device".into());
            }
            p.extend(bytes(it, "data"));
        }
        "cec" => {
            let (a, b) = (num(it, "initiator")?, num(it, "destination")?);
            p.push(format!("{a} \u{2192} {b}"));
            short = Some(format!("{a}\u{2192}{b}"));
            match it.get("opcode") {
                Some(Value::Number(n)) => p.extend(n.as_i64().map(|n| format!("{n:02x}"))),
                Some(Value::String(s)) => p.push(s.clone()),
                _ => {}
            }
            p.extend(bytes(it, "data"));
        }
        "swim" => {
            p.push(word(it, "cmd")?.into());
            p.extend(hex(it, "addr", 4));
            p.extend(bytes(it, "data"));
        }
        "dali" => {
            if word(it, "kind")? == "backward" {
                p.push("answer".into());
            } else {
                let to = word(it, "to").unwrap_or("?");
                p.push(match num(it, "address") {
                    Some(a) => format!("{to} {a}"),
                    None => to.into(),
                });
            }
            p.extend(hex(it, "data", 2));
        }
        "dcc" => {
            let b = bytes(it, "bytes")?;
            p.extend(num(it, "address").map(|a| format!("{a}:")));
            p.push(b);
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
                Some(i) if dir == "CMD" => p.push(format!("CMD{i}")),
                Some(i) => p.push(format!("RSP CMD{i}")),
                None => p.push(dir.into()),
            }
            for k in ["arg", "ocr", "reg0", "reg1", "reg2", "reg3"] {
                p.extend(hex(it, k, if k == "reg3" { 6 } else { 8 }));
            }
        }
        // (a reading of the second input says so; the first's gains do not change what it is of)
        "hx711" => {
            p.extend(word(it, "input").filter(|i| i.starts_with('B')).map(|_| "B:".into()));
            p.push(num(it, "value")?.to_string());
        }
        // a motor's command: how fast (0 to 2047; under 48 a command of its own, but 0: stop)
        "dshot" => p.push(num(it, "throttle")?.to_string()),
        "ook" => p.push(word(it, "value")?.into()),
        "hd44780" => p.push(word(it, "text")?.into()),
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
    let short = short.unwrap_or_else(|| p[0].trim_start_matches("0x").chars().take(8).collect());
    Some((p.join(" "), short))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
                "4 \u{2192} 0 no ACK",
            ),
            (
                "spi",
                json!({"command": "eb", "name": "QUAD_IO_READ", "lines": "1-4-4", "address": "123450", "mode": "ff",
                       "data": "4b12"}),
                "QUAD_IO_READ 0x123450 4b 12",
            ),
            ("spi", json!({"kind": "address", "value": "123450"}), "0x123450"),
            ("spi", json!({"kind": "dummy", "clocks": 4}), "dummy 4"),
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
            ("hx711", json!({"value": 377, "input": "B32", "ok": true}), "B: 377"),
            ("dshot", json!({"value": "0aa0", "throttle": 85, "ok": true}), "85"),
            ("ook", json!({"bits": 24, "value": "a5c3f1"}), "a5c3f1"),
            ("hd44780", json!({"command": "TEXT", "text": "\"Hi\""}), "\"Hi\""),
            (
                "sdmmc",
                json!({"dir": "CMD", "index": 17, "arg": 2048, "ok": true}),
                "CMD17 0x00000800",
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
