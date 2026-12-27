//! Parts on I2C with no register numbers, or with what they answer hanging on what they were told: converters
//! (MCP3421, PCF8591, ADS7830, MCP4728), a barometer's calibration (MS5611), a thermometer that speaks Modbus
//! (AM2320), radios (TEA5767, Si4703), a camera for heat (MLX90640), audio converters (WM8960), eight plain lines
//! (PCF8574). The Python engine has none of them.

use serde_json::{Map, Value, json};
use std::collections::BTreeSet;

use crate::devices::{Match, Tx};
use crate::i2cframes::{Told, own};
use crate::modules::{val, with};

/// The part, where nothing it said or was told goes against it.
fn fits(told: Told, device: &str, addr: i64) -> Option<Match> {
    let evidence = json!({"known_commands": told.messages.len(), "unknown_commands": 0});
    let evidence = evidence.as_object().expect("an object").clone();
    Some(told.of(device, "consistent", addr, evidence))
}

fn read(t: &Tx) -> bool {
    t.read == Some(true)
}

fn word(b: &[u8]) -> u16 {
    u16::from_be_bytes([b[0], b[1]])
}

/// Aosong's thermometer (AM2320, AM2321): Modbus's reading, its CRC with it, with no address.
pub(crate) fn thermometer_modbus(device: &str, addr: i64, txs: &[Tx]) -> Option<Match> {
    let mut told = Told::default();
    let mut from = 0;
    for t in own(addr, txs) {
        match (read(t), &t.bytes[..]) {
            (false, [3, at, n]) => {
                from = *at;
                told.say(t, "command", format!("read {n} registers from 0x{at:02x}"), vec![]);
            }
            (false, [0]) => told.say(t, "command", "wake up".into(), vec![]),
            (true, b @ [3, n, ..]) if b.len() == usize::from(*n) + 4 => {
                let (body, crc) = b.split_at(b.len() - 2);
                if modbus(body).to_le_bytes() != crc {
                    told.failed += 1;
                    told.say(t, "frame", with("its check does not hold", b), vec![]);
                    continue;
                }
                told.passed += 1;
                let (text, values) = match (from, &body[2..]) {
                    (0, d @ [_, _, _, _]) => {
                        let (h, raw) = (f64::from(word(d)) / 10.0, word(&d[2..]));
                        let c = f64::from(raw & 0x7FFF) / if raw >> 15 != 0 { -10.0 } else { 10.0 };
                        let values = vec![val("humidity", h, "%"), val("temperature", c, "°C")];
                        (format!("humidity {h:.1} %, temperature {c:.1} °C"), values)
                    }
                    (_, d) => (with("registers", d), vec![]),
                };
                told.say(t, "frame", text, values);
            }
            _ => return None,
        }
    }
    told.checked(device, addr)
}

/// Modbus's CRC-16.
fn modbus(b: &[u8]) -> u16 {
    b.iter().fold(0xFFFF, |c, x| {
        (0..8).fold(
            c ^ u16::from(*x),
            |c, _| if c & 1 != 0 { c >> 1 ^ 0xA001 } else { c >> 1 },
        )
    })
}

/// Microchip's converters of up to 18 bits (MCP3421 to MCP3428): each answer ends with the settings it was made by.
pub(crate) fn adc_settings(device: &str, addr: i64, txs: &[Tx]) -> Option<Match> {
    let mut told = Told::default();
    let (mut set, mut same) = (None::<u8>, 0);
    for t in own(addr, txs) {
        if !read(t) {
            let [c] = t.bytes[..] else { return None };
            set = Some(c);
            let how = if c >> 4 & 1 != 0 { "on and on" } else { "once" };
            let (channel, bits, gain) = settings(c);
            told.say(
                t,
                "settings",
                format!("channel {channel}, {bits} bits, gain {gain}, {how}"),
                vec![],
            );
            continue;
        }
        let was = set.unwrap_or(0x90);
        let n = if was >> 2 & 3 == 3 { 3 } else { 2 };
        if t.bytes.len() <= n || t.bytes[n..].iter().any(|c| (c ^ was) & 0x7F != 0) {
            return None;
        }
        let (channel, bits, gain) = settings(was);
        // (the bits above the result are its sign)
        let raw = t.bytes[..n].iter().fold(0i32, |a, b| a << 8 | i32::from(*b));
        let raw = raw << (32 - 8 * n) >> (32 - 8 * n);
        if raw >> (bits - 1) != raw >> 31 {
            return None;
        }
        same += 1;
        let v = f64::from(raw) * 2.048 / f64::from(1 << (bits - 1)) / f64::from(gain);
        let new = if t.bytes.last().is_some_and(|c| c >> 7 == 0) {
            ""
        } else {
            " (no new one)"
        };
        told.say(
            t,
            "result",
            format!("channel {channel}: {v:.6} V{new}"),
            vec![val(&format!("channel {channel}"), v, "V")],
        );
    }
    if same < 3 || set.is_none() {
        return None;
    }
    fits(told, device, addr)
}

/// Its settings: the channel, the bits, the gain.
fn settings(c: u8) -> (u8, u8, i32) {
    (1 + (c >> 5 & 3), 12 + 2 * (c >> 2 & 3), 1 << (c & 3))
}

/// NXP's four inputs and an output of eight bits (PCF8591): what a read gives first was measured before it.
pub(crate) fn adc_dac(device: &str, addr: i64, txs: &[Tx]) -> Option<Match> {
    let mut told = Told::default();
    let (mut set, mut output, mut reads) = (0u8, false, 0);
    // (the first after the settings is of those before)
    let mut old = true;
    for t in own(addr, txs) {
        if !read(t) {
            let c = t.bytes[0];
            if c & 0x88 != 0 || t.bytes.len() > 2 {
                return None;
            }
            (set, old) = (c, true);
            output |= c & 0x40 != 0;
            let mut said = format!("channel {}", c & 3);
            if c & 4 != 0 {
                said += " and on";
            }
            if let ([_, v], true) = (&t.bytes[..], c & 0x40 != 0) {
                said += &format!(", output {:.1} %", f64::from(*v) / 2.56);
            }
            told.say(t, "settings", said, vec![]);
            continue;
        }
        reads += 1;
        let (mut said, mut values) = (vec![], vec![]);
        for (k, b) in t.bytes.iter().enumerate() {
            let v = f64::from(*b) / 2.56;
            if old && k == 0 {
                if t.bytes.len() == 1 {
                    said.push(format!("the result before: {v:.1} %"));
                }
                continue;
            }
            let on = if set & 4 != 0 { (k as u8).wrapping_sub(1) & 3 } else { 0 };
            let name = format!("channel {}", ((set & 3) + on) & 3);
            said.push(format!("{name}: {v:.1} %"));
            values.push(val(&name, v, "%"));
        }
        old = false;
        told.say(t, "result", said.join(", "), values);
    }
    if !output || reads < 3 {
        return None;
    }
    fits(told, device, addr)
}

/// TI's eight inputs (ADS7830 of eight bits, ADS7828 of twelve): a command, its answer.
pub(crate) fn adc_commands(device: &str, addr: i64, txs: &[Tx]) -> Option<Match> {
    let n = if device == "ADS7828" { 2 } else { 1 };
    let mut told = Told::default();
    let (mut asked, mut answers, mut channels) = (None, 0, BTreeSet::new());
    for t in own(addr, txs) {
        if !read(t) {
            let [c] = t.bytes[..] else { return None };
            if c & 0x83 != 0x80 {
                return None;
            }
            let channel = (c >> 4 & 3) << 1 | c >> 6 & 1;
            asked = Some(channel);
            channels.insert(channel);
            told.say(t, "command", format!("measure channel {channel}"), vec![]);
            continue;
        }
        let channel = asked?;
        if t.bytes.len() != n || n == 2 && t.bytes[0] > 0x0F {
            return None;
        }
        answers += 1;
        let v = match t.bytes[..] {
            [b] => f64::from(b) / 2.56,
            _ => f64::from(word(&t.bytes)) / 40.96,
        };
        let name = format!("channel {channel}");
        told.say(t, "result", format!("{name}: {v:.1} %"), vec![val(&name, v, "%")]);
    }
    if answers < 3 || answers < 6 && channels.len() < 2 {
        return None;
    }
    fits(told, device, addr)
}

/// Microchip's four outputs of twelve bits (MCP4728).
pub(crate) fn dac_four(device: &str, addr: i64, txs: &[Tx]) -> Option<Match> {
    let mut told = Told::default();
    let mut channels = BTreeSet::new();
    for t in own(addr, txs) {
        if read(t) {
            if !t.bytes.len().is_multiple_of(3) {
                return None;
            }
            told.say(t, "settings", with("settings", &t.bytes), vec![]);
            continue;
        }
        let b = &t.bytes[..];
        // (each with its channel; from a channel to the last, kept; one, kept; all of them, in short)
        let (kept, sets): (bool, Vec<(u8, u16)>) = match b[0] >> 3 {
            0x08 if b.len().is_multiple_of(3) && b.iter().step_by(3).all(|x| x >> 3 == 0x08) => (
                false,
                b.as_chunks::<3>()
                    .0
                    .iter()
                    .map(|c| (c[0] >> 1 & 3, word(&c[1..])))
                    .collect(),
            ),
            0x0A if b.len() % 2 == 1 && b.len() <= 9 => {
                let first = b[0] >> 1 & 3;
                let sets = b[1..].as_chunks::<2>().0.iter().zip(first..);
                (true, sets.map(|(c, k)| (k, word(c))).collect())
            }
            0x0B if b.len() == 3 => (true, vec![(b[0] >> 1 & 3, word(&b[1..]))]),
            0..=7 if b.len() == 8 && b.iter().step_by(2).all(|x| x >> 6 == 0) => {
                let sets = b.as_chunks::<2>().0.iter().zip(0..);
                (
                    false,
                    sets.map(|(c, k)| (k, (word(c) & 0x3000) << 1 | word(c) & 0xFFF))
                        .collect(),
                )
            }
            _ => return None,
        };
        if sets.iter().any(|s| s.0 > 3) {
            return None;
        }
        // (with the short form alone it may be another part's)
        if b[0] >> 6 != 0 {
            channels.extend(sets.iter().map(|s| s.0));
        }
        let (mut said, mut values) = (vec![], vec![]);
        for (k, v) in sets {
            let name = format!("output {}", (b'A' + k) as char);
            let raw = f64::from(v & 0xFFF) / 4096.0;
            let (v, unit, text) = match (v >> 13 & 3, v >> 15, v >> 12 & 1) {
                (0, 0, _) => (100.0 * raw, "%", format!("{:.1} %", 100.0 * raw)),
                (0, _, x2) => {
                    let v = raw * 2.048 * f64::from(1 + x2);
                    (v, "V", format!("{v:.4} V"))
                }
                _ => {
                    said.push(format!("{name}: off"));
                    continue;
                }
            };
            said.push(format!("{name}: {text}"));
            values.push(val(&name, v, unit));
        }
        let kept = if kept { " (kept)" } else { "" };
        told.say(t, "command", said.join(", ") + kept, values);
    }
    if channels.len() < 2 {
        return None;
    }
    fits(told, device, addr)
}

/// TE's barometers (MS5611, MS5607): what they were calibrated by has a check, and with it a result is a pressure.
pub(crate) fn barometer(device: &str, addr: i64, txs: &[Tx]) -> Option<Match> {
    let mut told = Told::default();
    let mut memory = [None::<u16>; 8];
    let (mut asked, mut converting) = (0u8, 0u8);
    let (mut temperature, mut whole) = (None::<f64>, None::<bool>);
    // (the MS5607 is told as the MS5611 is, and its pressure is twice what the same numbers are there: the first one
    // tells, the nearer to the sea's)
    let mut twice = None::<bool>;
    for t in own(addr, txs) {
        if !read(t) {
            let [c] = t.bytes[..] else { return None };
            let text = match c {
                0x1E => "reset".into(),
                0x40 | 0x42 | 0x44 | 0x46 | 0x48 => "measure the pressure".into(),
                0x50 | 0x52 | 0x54 | 0x56 | 0x58 => "measure the temperature".into(),
                0x00 => "read the result".into(),
                0xA0..=0xAE if c & 1 == 0 => format!("read calibration {}", c >> 1 & 7),
                _ => return None,
            };
            if c >> 4 == 4 || c >> 4 == 5 {
                converting = c >> 4;
            }
            asked = c;
            told.say(t, "command", text, vec![]);
            continue;
        }
        match (asked, &t.bytes[..]) {
            (0xA0..=0xAE, b @ [_, _]) => {
                let k = usize::from(asked >> 1 & 7);
                memory[k] = Some(word(b));
                told.say(t, "calibration", format!("calibration {k}: {}", word(b)), vec![]);
                if whole.is_none()
                    && let [Some(a), Some(b), Some(c), Some(d), Some(e), Some(f), Some(g), Some(h)] = memory
                {
                    whole = Some(crc4([a, b, c, d, e, f, g, h & 0xFF00]) == h as u8 & 0xF);
                }
            }
            (0, b @ [_, _, _]) => {
                let raw = f64::from(b.iter().fold(0u32, |a, x| a << 8 | u32::from(*x)));
                let c = memory.map(|x| x.map(f64::from));
                let ([_, Some(c1), Some(c2), Some(c3), Some(c4), Some(c5), Some(c6), _], Some(true)) = (c, whole)
                else {
                    told.say(t, "result", format!("raw {raw}"), vec![]);
                    continue;
                };
                if converting == 5 {
                    let dt = raw - c5 * 256.0;
                    temperature = Some(dt);
                    let v = celsius(dt, c6);
                    told.say(
                        t,
                        "result",
                        format!("temperature {v:.2} °C"),
                        vec![val("temperature", v, "°C")],
                    );
                } else if let Some(dt) = temperature {
                    let cold = (dt * c6 / 8388608.0).min(0.0);
                    let hpa = |twice: bool| {
                        let (x, o, s) = if twice { (2.0, 3.8125, 2.0) } else { (1.0, 2.5, 1.25) };
                        let off = (c2 * 65536.0 + c4 * dt / 128.0) * x - o * cold * cold;
                        let sens = (c1 * 32768.0 + c3 * dt / 256.0) * x - s * cold * cold;
                        (raw * sens / 2097152.0 - off) / 3276800.0
                    };
                    let v = hpa(*twice.get_or_insert_with(|| hpa(false) < 560.0));
                    told.say(
                        t,
                        "result",
                        format!("pressure {v:.2} hPa"),
                        vec![val("pressure", v, "hPa")],
                    );
                } else {
                    told.say(t, "result", format!("raw pressure {raw}"), vec![]);
                }
            }
            _ => return None,
        }
    }
    match whole {
        Some(true) => told.passed = 1,
        Some(false) => told.failed = 1,
        None => return None,
    }
    told.checked(if twice == Some(true) { "MS5607" } else { device }, addr)
}

/// What it measures, colder than 20 °C with its second correction.
fn celsius(dt: f64, c6: f64) -> f64 {
    let first = 2000.0 + dt * c6 / 8388608.0;
    (first - if first < 2000.0 { dt * dt / 2147483648.0 } else { 0.0 }) / 100.0
}

/// The check of the calibration's eight words, the last one's low byte left out.
fn crc4(w: [u16; 8]) -> u8 {
    let c = w.iter().flat_map(|w| w.to_be_bytes()).fold(0u16, |c, b| {
        (0..8).fold(
            c ^ u16::from(b),
            |c, _| if c >> 15 != 0 { c << 1 ^ 0x3000 } else { c << 1 },
        )
    });
    (c >> 12) as u8 & 0xF
}

/// NXP's FM radio (TEA5767): five bytes each way, the station in the first two.
pub(crate) fn radio(device: &str, addr: i64, txs: &[Tx]) -> Option<Match> {
    let mut told = Told::default();
    let (mut set, mut above, mut writes, mut same) = (None::<u16>, true, 0, 0);
    for t in own(addr, txs) {
        let b: &[u8; 5] = t.bytes[..].try_into().ok()?;
        let pll = word(b) & 0x3FFF;
        if !read(t) {
            above = b[2] & 0x10 != 0;
        }
        let mhz = (f64::from(pll) * 8192.0 + if above { -225e3 } else { 225e3 }) / 1e6;
        if !(75.9..=108.1).contains(&mhz) {
            return None;
        }
        let station = val("station", (mhz * 100.0).round() / 100.0, "MHz");
        if read(t) {
            if b[4] != 0 || b[3] & 1 != 0 {
                return None;
            }
            same += usize::from(set.is_some_and(|s| s.abs_diff(pll) <= 1));
            let sound = if b[2] >> 7 != 0 { "stereo" } else { "mono" };
            let text = format!("{mhz:.2} MHz, {sound}, level {} of 15", b[3] >> 4);
            told.say(t, "status", text, vec![station]);
        } else {
            if b[4] & 0x3F != 0 {
                return None;
            }
            writes += 1;
            set = Some(pll);
            let how = if b[0] >> 6 & 1 != 0 { "search from" } else { "tune to" };
            let off = if b[0] >> 7 != 0 { ", muted" } else { "" };
            told.say(t, "command", format!("{how} {mhz:.2} MHz{off}"), vec![station]);
        }
    }
    if writes == 0 || writes + 2 * same < 3 {
        return None;
    }
    fits(told, device, addr)
}

/// Silicon Labs' FM radio (Si4702, Si4703): sixteen registers in a ring, read from the tenth, written from the second.
pub(crate) fn radio_ring(device: &str, addr: i64, txs: &[Tx]) -> Option<Match> {
    let mut told = Told::default();
    let mut regs = [None::<u16>; 16];
    let mut known = false;
    let station = |regs: &[Option<u16>; 16], n: u16| {
        let how = regs[5]?;
        let first = if how >> 6 & 3 == 0 { 87.5 } else { 76.0 };
        let step = [0.2, 0.1, 0.05][usize::from(how >> 4 & 3).min(2)];
        Some(first + step * f64::from(n & 0x3FF))
    };
    for t in own(addr, txs) {
        if !t.bytes.len().is_multiple_of(2) {
            return None;
        }
        let first = if read(t) { 10 } else { 2 };
        let words: Vec<(usize, u16)> = (t.bytes.as_chunks::<2>().0.iter().enumerate())
            .map(|(k, b)| ((first + k) % 16, word(b)))
            .collect();
        let before = regs;
        for &(k, v) in &words {
            regs[k] = Some(v);
        }
        let (mut said, mut values) = (vec![], vec![]);
        if read(t) {
            if words.len() > 6 {
                if regs[0] != Some(0x1242) {
                    return None;
                }
                known = true;
            }
            if let (Some(st), Some(at)) = (regs[10], regs[11].filter(|_| words.len() > 1)) {
                if let Some(f) = station(&regs, at) {
                    said.push(format!("{f:.2} MHz"));
                    values.push(val("station", (f * 100.0).round() / 100.0, "MHz"));
                }
                said.push(if st >> 8 & 1 != 0 { "stereo" } else { "mono" }.into());
                said.push(format!("signal {} dBµV", st & 0xFF));
                values.push(val("signal", st as u8, "dBµV"));
            }
        } else {
            if words.len() > 8 {
                return None;
            }
            if let Some(c) = regs[3].filter(|c| c >> 15 != 0) {
                said.push(station(&regs, c).map_or("tune".into(), |f| format!("tune to {f:.2} MHz")));
            }
            if regs[2].is_some_and(|c| c >> 8 & 1 != 0) {
                said.push("search".into());
            }
            if words.len() > 3 && regs[5] != before[5] {
                said.push(format!("volume {}", regs[5].unwrap_or(0) & 0xF));
            }
            if said.is_empty() {
                said.push("write its settings".into());
            }
        }
        let text = if said.is_empty() {
            with("registers", &t.bytes)
        } else {
            said.join(", ")
        };
        told.say(t, if read(t) { "status" } else { "command" }, text, values);
    }
    if !known {
        return None;
    }
    told.passed = 1;
    let mut m = told.of(device, "identified", addr, Map::new());
    m.evidence.insert("identity".into(), Value::from("0x1242"));
    Some(m)
}

/// Melexis' camera for heat (MLX90640): addresses of two bytes, words of two.
pub(crate) fn heat_camera(device: &str, addr: i64, txs: &[Tx]) -> Option<Match> {
    let mut told = Told::default();
    let (mut at, mut places) = (None::<u16>, BTreeSet::new());
    let (mut status, mut picture) = (0, 0);
    for t in own(addr, txs) {
        let words = t.bytes.len() / 2;
        if !t.bytes.len().is_multiple_of(2) {
            return None;
        }
        if read(t) {
            let from = at?;
            let v = word(&t.bytes);
            let text = match from {
                0x0400..=0x06FF => format!("picture from 0x{from:04x}: {words} words"),
                0x0700..=0x073F => format!("what goes with the picture, from 0x{from:04x}: {words} words"),
                0x2400..=0x273F => format!("calibration from 0x{from:04x}: {words} words"),
                0x8000 if v & 8 != 0 => format!("half picture {} is new", v & 1),
                0x8000 => "no new picture".into(),
                0x800D => camera_settings(v),
                _ => with(format!("register 0x{from:04x}"), &t.bytes),
            };
            told.say(t, "data", text, vec![]);
            continue;
        }
        let a = word(&t.bytes);
        let written = t.bytes.get(2..4).map(word);
        match a {
            0x0400..=0x073F => picture += 1,
            0x8000 => status += 1,
            0x2400..=0x273F | 0x8001..=0x8010 | 0x0000..=0x0007 => {}
            _ => return None,
        }
        if words > 2 || written.is_some() && a < 0x2400 {
            return None;
        }
        at = Some(a);
        places.insert(a);
        let text = match (a, written) {
            (0x800D, Some(v)) => camera_settings(v),
            (0x8000, Some(_)) => "ask for a new picture".into(),
            (_, Some(v)) => format!("write 0x{a:04x}: {v:04x}"),
            (_, None) => format!("read from 0x{a:04x}"),
        };
        told.say(t, "command", text, vec![]);
    }
    if status == 0 || picture == 0 || places.len() < 3 && status + picture < 6 {
        return None;
    }
    fits(told, device, addr)
}

fn camera_settings(v: u16) -> String {
    let rate = 0.5 * f64::from(1 << (v >> 7 & 7));
    let how = if v >> 12 & 1 != 0 {
        "chess pattern"
    } else {
        "every other line"
    };
    format!("{rate} half pictures a second, {} bits, {how}", 16 + (v >> 10 & 3))
}

type Names = &'static [(u8, &'static str)];

/// Wolfson's audio converters: a register of seven bits, nine bits for it, nothing ever read.
const CODECS: [(&str, u8, Names); 3] = [
    (
        "WM8960",
        15,
        &[
            (0, "left input volume"),
            (1, "right input volume"),
            (2, "left headphone volume"),
            (3, "right headphone volume"),
            (4, "clocks 1"),
            (5, "converters 1"),
            (6, "converters 2"),
            (7, "audio format"),
            (8, "clocks 2"),
            (9, "audio format 2"),
            (10, "left output's digital volume"),
            (11, "right output's digital volume"),
            (15, "reset"),
            (16, "3D"),
            (17, "level control 1"),
            (18, "level control 2"),
            (19, "level control 3"),
            (20, "noise gate"),
            (21, "left input's digital volume"),
            (22, "right input's digital volume"),
            (23, "more settings 1"),
            (24, "more settings 2"),
            (25, "power 1"),
            (26, "power 2"),
            (27, "more settings 3"),
            (28, "against pops 1"),
            (29, "against pops 2"),
            (32, "left input's path"),
            (33, "right input's path"),
            (34, "left output's mixer"),
            (37, "right output's mixer"),
            (38, "mono mixer 1"),
            (39, "mono mixer 2"),
            (40, "left speaker volume"),
            (41, "right speaker volume"),
            (42, "mono volume"),
            (43, "left input's boost"),
            (44, "right input's boost"),
            (45, "left bypass"),
            (46, "right bypass"),
            (47, "power 3"),
            (48, "more settings 4"),
            (49, "speaker driver 1"),
            (51, "speaker driver 2"),
            (52, "PLL N"),
            (53, "PLL K 1"),
            (54, "PLL K 2"),
            (55, "PLL K 3"),
        ],
    ),
    (
        "WM8978",
        0,
        &[
            (0, "reset"),
            (1, "power 1"),
            (2, "power 2"),
            (3, "power 3"),
            (4, "audio format"),
            (5, "companding"),
            (6, "clocks"),
            (7, "more settings"),
            (8, "GPIO"),
            (9, "jack 1"),
            (10, "output converter"),
            (11, "left output's digital volume"),
            (12, "right output's digital volume"),
            (13, "jack 2"),
            (14, "input converter"),
            (15, "left input's digital volume"),
            (16, "right input's digital volume"),
            (18, "equalizer 1"),
            (19, "equalizer 2"),
            (20, "equalizer 3"),
            (21, "equalizer 4"),
            (22, "equalizer 5"),
            (24, "limiter 1"),
            (25, "limiter 2"),
            (27, "notch 1"),
            (28, "notch 2"),
            (29, "notch 3"),
            (30, "notch 4"),
            (32, "level control 1"),
            (33, "level control 2"),
            (34, "level control 3"),
            (35, "noise gate"),
            (36, "PLL N"),
            (37, "PLL K 1"),
            (38, "PLL K 2"),
            (39, "PLL K 3"),
            (41, "3D"),
            (43, "beep"),
            (44, "input's path"),
            (45, "left input volume"),
            (46, "right input volume"),
            (47, "left input's boost"),
            (48, "right input's boost"),
            (49, "outputs"),
            (50, "left output's mixer"),
            (51, "right output's mixer"),
            (52, "left headphone volume"),
            (53, "right headphone volume"),
            (54, "left speaker volume"),
            (55, "right speaker volume"),
            (56, "output 3"),
            (57, "output 4"),
        ],
    ),
    (
        "WM8731",
        15,
        &[
            (0, "left input volume"),
            (1, "right input volume"),
            (2, "left headphone volume"),
            (3, "right headphone volume"),
            (4, "analog path"),
            (5, "digital path"),
            (6, "power"),
            (7, "audio format"),
            (8, "rate"),
            (9, "active"),
            (15, "reset"),
        ],
    ),
];

pub(crate) fn audio_nine_bits(device: &str, addr: i64, txs: &[Tx]) -> Option<Match> {
    let &(_, reset, names) = CODECS.iter().find(|c| c.0 == device)?;
    let mut told = Told::default();
    let (mut resets, mut seen) = (0, BTreeSet::new());
    for t in own(addr, txs) {
        let (false, &[a, b]) = (read(t), &t.bytes[..]) else {
            return None;
        };
        let (_, name) = names.iter().find(|n| n.0 == a >> 1)?;
        let v = u16::from(a & 1) << 8 | u16::from(b);
        if a >> 1 == reset {
            resets += 1;
            told.say(t, "command", "reset".into(), vec![]);
        } else {
            seen.insert(a >> 1);
            told.say(t, "command", format!("{name}: 0x{v:03x}"), vec![]);
        }
    }
    // (the WM8731's are the WM8960's too: it is the one where no more than its own are set)
    let small = |k: &u8| *k <= 9;
    if resets == 0 || seen.len() < 5 || (device == "WM8960" && seen.iter().all(small)) {
        return None;
    }
    fits(told, device, addr)
}

/// Eight plain lines (PCF8574): every byte written is their levels, every byte read too.
pub(crate) fn plain_port(device: &str, addr: i64, txs: &[Tx]) -> Option<Match> {
    let mut told = Told::default();
    let (mut again, mut writes, mut levels) = (0, 0, BTreeSet::new());
    let mut last = None;
    for t in own(addr, txs) {
        let [b] = t.bytes[..] else { return None };
        if read(t) {
            again += usize::from(last == Some(true));
        } else {
            writes += 1;
            levels.insert(b);
        }
        last = Some(read(t));
        let what = if read(t) { "reads" } else { "set to" };
        told.say(t, "levels", format!("{what} {b:08b}"), vec![]);
    }
    // (a register's number and its byte would come in turns)
    let reads = told.messages.len() - writes;
    if again < 4 && (writes < 8 || levels.len() < 3 || reads * 3 > writes) {
        return None;
    }
    if crate::lcd::read("", addr, txs).is_some() {
        return None;
    }
    fits(told, device, addr)
}

#[cfg(test)]
mod tests {
    use super::*;

    type Reader = fn(&str, i64, &[Tx]) -> Option<Match>;

    fn txs(of: &[(bool, &[u8])]) -> Vec<Tx> {
        let one = |(k, (read, b)): (usize, &(bool, &[u8]))| Tx {
            s: json!(k * 10),
            e: json!(k * 10 + 9),
            addr: 0x48,
            read: Some(*read),
            ack: true,
            bytes: b.to_vec(),
        };
        of.iter().enumerate().map(one).collect()
    }

    /// A thermometer with registers at the same address is none of them.
    #[test]
    fn a_thermometer_is_no_converter() {
        let one: [(bool, &[u8]); 2] = [(false, &[0]), (true, &[0x19, 0x40])];
        let t = txs(&one.repeat(6));
        let all: [Reader; 8] = [
            adc_settings,
            adc_dac,
            adc_commands,
            dac_four,
            radio,
            radio_ring,
            heat_camera,
            plain_port,
        ];
        for read in all {
            assert!(read("ADS7828", 0x48, &t).is_none());
        }
        // (a register's number, and its byte)
        let one: [(bool, &[u8]); 2] = [(false, &[9]), (true, &[0x55])];
        assert!(plain_port("", 0x48, &txs(&one.repeat(6))).is_none());
    }

    #[test]
    fn the_check_of_a_calibration() {
        // the data sheet's example (AN520)
        assert_eq!(
            crc4([0x3132, 0x3334, 0x3536, 0x3738, 0x3940, 0x4142, 0x4344, 0x4500]),
            0xB
        );
    }
}
