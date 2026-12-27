//! More of `modules`' readers: a display of its own (Nextion), a car's K-line, the UPDI of an AVR, an RC receiver's
//! telemetry (S.Port), cameras (Pelco-D, VISCA), meters (M-Bus, DL/T 645), battery boards (JBD, Daly), a radar that
//! tracks (LD2450).

use crate::modules::{CELSIUS, Said, be16, hex, le16, le32, name, said, sum, val, with};
use serde_json::Value;

/// What ends each of a Nextion display's commands and answers.
const END: [u8; 3] = [0xFF; 3];
const P_COMMANDS: [&[u8]; 7] = [b"page ", b"print ", b"prints ", b"printh ", b"play ", b"pic ", b"picq "];

/// Nextion's (TJC's) displays: commands as text, events and answers as a code, each ended by three 0xFF.
pub(crate) fn nextion(b: &[u8]) -> Option<Said> {
    const MOST: usize = 250;
    let n = (0..b.len().min(MOST)).find(|&k| b[k..].starts_with(&END))?;
    // (a number's own bytes may be 0xFF: its length is known)
    let n = match (b[0], b.get(5..8)) {
        (0x71, Some(end)) if end == END => 5,
        _ => n,
    };
    let (d, all) = (&b[..n], n + 3);
    let event = |k: u8| if k == 1 { "pressed" } else { "released" };
    let text = match d {
        [0, 0, 0] => "started".into(),
        [0x65, page, id, e @ (0 | 1)] => format!("page {page}, component {id} {}", event(*e)),
        [0x66, page] => format!("page {page}"),
        [0x67 | 0x68, x1, x2, y1, y2, e @ (0 | 1)] => {
            let at = |a: &u8, b: &u8| u16::from_be_bytes([*a, *b]);
            format!("touch at {}, {} {}", at(x1, x2), at(y1, y2), event(*e))
        }
        // (0x70 is a "p" too: the commands that begin with one are no text)
        [0x70, t @ ..] if !P_COMMANDS.iter().any(|c| d.starts_with(c)) => {
            format!("text \"{}\"", String::from_utf8_lossy(t))
        }
        [0x71, _, _, _, _] => {
            let v = le32(d, 1) as i32;
            return Some(Said(all, format!("number {v}"), vec![val("number", v, "")]));
        }
        [0x86] => "asleep".into(),
        [0x87] => "awake".into(),
        [0x88] => "ready".into(),
        [0x01] => "ok".into(),
        [e @ (0x00 | 0x02..=0x06 | 0x09 | 0x11 | 0x12 | 0x1A..=0x24)] => {
            let why = [
                (0x00, "no such command"),
                (0x02, "no such component"),
                (0x03, "no such page"),
                (0x04, "no such picture"),
                (0x05, "no such font"),
                (0x11, "no such baud rate"),
                (0x12, "no such waveform"),
                (0x1A, "no such variable"),
                (0x1B, "not for that variable"),
                (0x1C, "not assigned"),
                (0x1D, "EEPROM failed"),
                (0x1E, "wrong number of parameters"),
                (0x24, "buffer overflow"),
            ];
            format!("error: {}", name(*e as u32, &why, "code"))
        }
        // (a command: a word first, a letter or an underscore)
        [a, t @ ..] if a.is_ascii_alphabetic() && t.iter().all(|x| (0x20..0xFF).contains(x) || *x == 9) => {
            String::from_utf8_lossy(d).into_owned()
        }
        _ => return None,
    };
    said(all, text)
}

/// A car's diagnostics on its K-line: ISO 9141-2 (0x68 0x6A, 0x48 0x6B) and KWP2000 (its header tells the length),
/// their check the sum.
pub(crate) fn k_line(b: &[u8]) -> Option<Said> {
    let asked = |to: u8, from: u8| match (to, from) {
        (_, 0xF1) => Some((true, to)),
        (0xF1, _) => Some((false, from)),
        _ => None,
    };
    let frame = |head: usize, len: usize, (asked, unit): (bool, u8)| {
        let n = head + len + 1;
        let d = b.get(head..n - 1).filter(|d| !d.is_empty())?;
        if sum(&b[..n - 1]) != *b.get(n - 1)? {
            return None;
        }
        let (said, values) = match d {
            [0x81] if asked => ("start".into(), vec![]),
            [0xC1, ..] => ("started".into(), vec![]),
            [0x82] if asked => ("stop".into(), vec![]),
            [0xC2] => ("stopped".into(), vec![]),
            [0x3E, ..] if asked => ("still here?".into(), vec![]),
            [0x7E, ..] => ("still here".into(), vec![]),
            [s @ (0x43 | 0x47), codes @ ..] => {
                let of = if *s == 0x43 { "trouble codes" } else { "pending codes" };
                (format!("{of}: {}", crate::obd::codes(codes)), vec![])
            }
            _ => crate::obd::message(d, asked).unwrap_or_else(|| (hex(d), vec![])),
        };
        let who = if asked {
            format!("to {unit:02x}")
        } else {
            format!("from {unit:02x}")
        };
        Some(Said(n, format!("{who}: {said}"), values))
    };
    match b {
        // (a request to all, an answer: seven bytes of data at most, how many told by the check)
        [0x68, 0x6A, 0xF1, ..] => (1..=7).find_map(|len| frame(3, len, (true, 0x33))),
        [0x48, 0x6B, from, ..] => (1..=7).find_map(|len| frame(3, len, (false, *from))),
        [f @ (0x81..=0xBF | 0xC1..=0xFF), to, from, ..] => frame(3, (f & 0x3F) as usize, asked(*to, *from)?),
        [0x80 | 0xC0, to, from, len, ..] => frame(4, *len as usize, asked(*to, *from)?),
        _ => None,
    }
}

/// Microchip's programming and debugging of an AVR on one line (UPDI): each instruction after 0x55, with what
/// answers it on the same line.
pub(crate) fn updi(b: &[u8]) -> Option<Said> {
    const ACK: u8 = 0x40;
    let (mut at, mut times) = (0, 1usize);
    // (a repeat goes with the instruction it is for)
    if let [0x55, op @ (0xA0 | 0xA1), rest @ ..] = b {
        let size = 1 + (op & 1) as usize;
        times = rest.get(..size)?.iter().rev().fold(0, |a, x| a << 8 | *x as usize) + 1;
        at = 2 + size;
    }
    let &[0x55, op, ref rest @ ..] = b.get(at..)? else {
        return None;
    };
    let number = |b: &[u8]| b.iter().rev().fold(0u32, |a, x| a << 8 | *x as u32);
    let (size, wide) = (1 + (op & 3) as usize, 1 + (op >> 2 & 3) as usize);
    let registers = [
        (0, "STATUSA"),
        (1, "STATUSB"),
        (2, "CTRLA"),
        (3, "CTRLB"),
        (7, "KEY_STATUS"),
        (8, "RESET_REQ"),
        (9, "ASI_CTRLA"),
        (10, "SYS_CTRLA"),
        (11, "SYS_STATUS"),
        (12, "CRC_STATUS"),
    ];
    let cs = |k: u8| name(k as u32, &registers, "register");
    // (its bytes after the instruction, and what it says)
    let (n, text) = match op >> 5 {
        // straight at an address: read, write (each part answered)
        0 if size < 3 && wide < 4 => {
            let d = rest.get(..wide + size)?;
            (
                d.len(),
                format!("read 0x{:04x}: {}", number(&d[..wide]), hex(&d[wide..])),
            )
        }
        2 if size < 3 && wide < 4 => {
            let d = rest
                .get(..wide + size + 2)
                .filter(|d| d[wide] == ACK && d[wide + size + 1] == ACK)?;
            let data = &d[wide + 1..wide + 1 + size];
            (d.len(), format!("write 0x{:04x}: {}", number(&d[..wide]), hex(data)))
        }
        // at the pointer
        1 if op & 0x18 == 0 && size < 3 && wide < 3 => {
            let d = rest.get(..size * times)?;
            (d.len(), with("read on", d))
        }
        3 if op & 0x1C == 8 && size < 4 => {
            let d = rest.get(..size + 1).filter(|d| d[size] == ACK)?;
            (d.len(), format!("at 0x{:04x}", number(&d[..size])))
        }
        3 if op & 0x18 == 0 && size < 3 && wide < 3 => {
            let d = rest.get(..(size + 1) * times)?;
            let words = d.chunks(size + 1);
            if words.clone().any(|w| w[size] != ACK) {
                return None;
            }
            (
                d.len(),
                with("write on", &words.flat_map(|w| &w[..size]).copied().collect::<Vec<_>>()),
            )
        }
        // its own registers
        4 if op & 0x10 == 0 => (1, format!("{} = 0x{:02x}", cs(op & 15), rest.first()?)),
        6 if op & 0x10 == 0 => (1, format!("set {} to 0x{:02x}", cs(op & 15), rest.first()?)),
        7 if op == 0xE0 => {
            let key: Vec<u8> = rest.get(..8)?.iter().rev().copied().collect();
            (8, format!("key \"{}\"", String::from_utf8_lossy(&key)))
        }
        7 if op & 0xFC == 0xE4 && size < 4 => {
            let d = rest.get(..4 << size)?;
            (d.len(), format!("the chip: \"{}\"", String::from_utf8_lossy(d).trim()))
        }
        _ => return None,
    };
    said(at + 2 + n, text)
}

/// FrSky's S.Port: a receiver asks each sensor (0x7E and its id), and one answers with a value.
pub(crate) fn s_port(b: &[u8]) -> Option<Said> {
    let &[0x7E, id, ref rest @ ..] = b else { return None };
    // (the id's highest bits are a check of the lowest five)
    let bit = |k: u8| id >> k & 1;
    let check = [
        bit(0) ^ bit(1) ^ bit(2),
        bit(2) ^ bit(3) ^ bit(4),
        bit(0) ^ bit(2) ^ bit(4),
    ];
    if (id >> 5) != check.iter().enumerate().fold(0, |a, (k, x)| a | x << k) {
        return None;
    }
    let (mut d, mut n) = (vec![], 2);
    let mut left = rest.iter();
    while d.len() < 8 {
        // (0x7E and 0x7D are sent as 0x7D and the byte turned over at bit 5)
        match left.next() {
            Some(0x7D) => {
                d.push(left.next()? ^ 0x20);
                n += 2;
            }
            Some(0x7E) | None => break,
            Some(&x) => {
                d.push(x);
                n += 1;
            }
        }
    }
    if d.is_empty() {
        return said(2, format!("sensor {}?", id & 31));
    }
    let carried = d[..d.len() - 1].iter().fold(0u16, |s, x| {
        let s = s + *x as u16;
        (s + (s >> 8)) & 0xFF
    });
    if d.len() < 8 || d[0] != 0x10 || 0xFF - carried != d[7] as u16 {
        return None;
    }
    let (what, v) = (le16(&d, 1), le32(&d, 3));
    let (name, value, unit) = match what {
        0x0100..=0x010F => ("altitude", v as i32 as f64 / 100.0, "m"),
        0x0110..=0x011F => ("climb", v as i32 as f64 / 100.0, "m/s"),
        0x0200..=0x020F => ("current", v as f64 / 10.0, "A"),
        0x0210..=0x021F => ("voltage", v as f64 / 100.0, "V"),
        0x0400..=0x041F => ("temperature", v as i32 as f64, CELSIUS),
        0x0500..=0x050F => ("rpm", v as f64, "rpm"),
        0x0600..=0x060F => ("fuel", v as f64, "%"),
        0x0830..=0x083F => ("speed", v as f64 / 1000.0, "kn"),
        0x0840..=0x084F => ("course", v as f64 / 100.0, "\u{b0}"),
        0xF101 => ("rssi", (v & 0xFF) as f64, "dB"),
        0xF104 => ("receiver", (v & 0xFF) as f64 * 13.2 / 255.0, "V"),
        _ => return said(n, format!("sensor {}: 0x{what:04x} = {v}", id & 31)),
    };
    let value = (value * 100.0).round() / 100.0;
    let text = format!("sensor {}: {name} {value} {unit}", id & 31);
    Some(Said(n, text, vec![val(name, value, unit)]))
}

/// Pan and tilt cameras (Pelco-D).
pub(crate) fn pelco_d(b: &[u8]) -> Option<Said> {
    let &[0xFF, at, one, two, x, y, check, ..] = b else {
        return None;
    };
    if at == 0 || sum(&b[1..6]) != check {
        return None;
    }
    let text = if two & 1 == 1 {
        let to = u16::from_be_bytes([x, y]);
        match two {
            0x03 => format!("save place {to}"),
            0x05 => format!("forget place {to}"),
            0x07 => format!("go to place {to}"),
            0x09 => format!("switch {to} on"),
            0x0B => format!("switch {to} off"),
            0x51 => "pan?".into(),
            0x53 => "tilt?".into(),
            0x55 => "zoom?".into(),
            0x59 => format!("pan {:.2} deg", to as f64 / 100.0),
            0x5B => format!("tilt {:.2} deg", to as f64 / 100.0),
            0x5D => format!("zoom {to}"),
            _ => format!("command 0x{two:02x}, {to}"),
        }
    } else {
        let does = [
            (two & 2 > 0, format!("right {x}")),
            (two & 4 > 0, format!("left {x}")),
            (two & 8 > 0, format!("up {y}")),
            (two & 16 > 0, format!("down {y}")),
            (two & 32 > 0, "zoom in".into()),
            (two & 64 > 0, "zoom out".into()),
            (two & 128 > 0, "focus far".into()),
            (one & 1 > 0, "focus near".into()),
            (one & 2 > 0, "iris open".into()),
            (one & 4 > 0, "iris close".into()),
        ];
        let all: Vec<String> = does.into_iter().filter_map(|(on, t)| on.then_some(t)).collect();
        match (all.is_empty(), one, two) {
            (true, 0, 0) => "stop".into(),
            (true, ..) => format!("command {one:02x} {two:02x}"),
            _ => all.join(", "),
        }
    };
    said(7, format!("camera {at}: {text}"))
}

/// Sony's cameras (VISCA): from 0x8x to a camera or 0x9x from one, to 0xFF.
pub(crate) fn visca(b: &[u8]) -> Option<Said> {
    let head = *b.first()?;
    let n = 1 + b.iter().take(16).position(|&x| x == 0xFF)?;
    if !(0x81..=0x88).contains(&head) && !(head >= 0x90 && head & 0x8F == 0x80) || n < 3 {
        return None;
    }
    let d = &b[1..n - 1];
    let nibbles = |d: &[u8]| d.iter().fold(0u32, |a, x| a << 4 | (x & 15) as u32);
    let on = |k: u8| if k == 2 { "on" } else { "off" };
    let text = if head & 0xF0 == 0x80 {
        let camera = if head == 0x88 {
            "all".into()
        } else {
            format!("camera {}", head & 7)
        };
        let what = match d {
            [0x30, _] => "addresses?".into(),
            [1, 0, 1] => "clear".into(),
            [1, 4, 0, k] => format!("power {}", on(*k)),
            [1, 4, 7, 0] => "zoom: stop".into(),
            [1, 4, 7, 2 | 0x20..=0x27] => "zoom in".into(),
            [1, 4, 7, 3 | 0x30..=0x37] => "zoom out".into(),
            [1, 4, 0x47, z @ ..] if z.len() == 4 => format!("zoom to 0x{:04x}", nibbles(z)),
            [1, 4, 0x3F, k @ 0..=2, p] => format!("{} place {p}", ["forget", "save", "go to"][*k as usize]),
            [1, 6, 1, v, w, x @ 1..=3, y @ 1..=3] => {
                let (x, y) = (
                    ["left", "right", ""][*x as usize - 1],
                    ["up", "down", ""][*y as usize - 1],
                );
                match (x, y) {
                    ("", "") => "stop".into(),
                    (x, "") => format!("{x} {v}"),
                    ("", y) => format!("{y} {w}"),
                    _ => format!("{x} {v}, {y} {w}"),
                }
            }
            [1, 6, 4] => "home".into(),
            [9, rest @ ..] if !rest.is_empty() => format!("{}?", hex(rest)),
            [1, rest @ ..] if rest.len() > 1 => format!("set {}", hex(rest)),
            _ => return None,
        };
        format!("{camera}: {what}")
    } else {
        let what = match d {
            [0x30, k] => format!("{} cameras", k.saturating_sub(1)),
            [0x38] => "a camera was joined".into(),
            [k, _, ..] if k >> 4 == 6 => {
                let why = [
                    (1, "wrong length"),
                    (2, "no such command"),
                    (3, "busy"),
                    (4, "cancelled"),
                    (5, "no such socket"),
                    (0x41, "not now"),
                ];
                format!("error: {}", name(d[1] as u32, &why, "code"))
            }
            [k] if k >> 4 == 4 => "taken".into(),
            [k] if k >> 4 == 5 => "done".into(),
            [k, rest @ ..] if k >> 4 == 5 => format!("answer {}", hex(rest)),
            _ => return None,
        };
        format!("from camera {}: {what}", (head >> 4) - 8)
    };
    said(n, text)
}

/// Heat, water and electricity meters on a wired M-Bus (EN 13757).
pub(crate) fn m_bus(b: &[u8]) -> Option<Said> {
    let does = |c: u8| match c & 0x0F {
        _ if c == 0x40 => "reset".into(),
        3 if c & 0x50 == 0x50 => "send".into(),
        0x0A if c & 0x50 == 0x50 => "alarms?".into(),
        0x0B if c & 0x50 == 0x50 => "data?".into(),
        8 if c & 0x40 == 0 => "data".into(),
        _ => format!("command 0x{c:02x}"),
    };
    if let &[0x10, c, a, check, 0x16, ..] = b {
        return (sum(&b[1..3]) == check).then(|| Said(5, format!("meter {a}: {}", does(c)), vec![]));
    }
    let &[0x68, len, again, 0x68, ..] = b else { return None };
    let (len, n) = (len as usize, len as usize + 6);
    let b = b.get(..n).filter(|_| len >= 3 && len == again as usize)?;
    let d = &b[4..n - 2];
    if b[n - 2] != sum(d) || b[n - 1] != 0x16 {
        return None;
    }
    let mut text = format!("meter {}: {}", d[1], does(d[0]));
    // (an answer with its long head: the meter's number, its maker in three letters of five bits, what it measures)
    if let (0x72, Some(h)) = (d[2], d.get(3..15)) {
        let maker = le16(h, 4);
        let letters: String = [10, 5, 0]
            .map(|k| (64 + (maker >> k & 31) as u8) as char)
            .iter()
            .collect();
        let of = [
            (1, "oil"),
            (2, "electricity"),
            (3, "gas"),
            (4, "heat"),
            (6, "warm water"),
            (7, "water"),
            (8, "heat costs"),
            (10, "cooling"),
            (13, "heat and cooling"),
            (0x16, "cold water"),
        ];
        text += &format!(
            " of {letters} {:02x}{:02x}{:02x}{:02x}, {}: {}",
            h[3],
            h[2],
            h[1],
            h[0],
            name(h[7] as u32, &of, "medium"),
            hex(&d[15..])
        );
    } else {
        text = with(text, &d[3..]);
    }
    said(n, text)
}

/// China's electricity meters (DL/T 645): each byte of the data sent with 0x33 added.
pub(crate) fn dlt645(b: &[u8]) -> Option<Said> {
    let wakes = b.iter().take(4).take_while(|&&x| x == 0xFE).count();
    let f = &b[wakes..];
    if f.len() < 12 || f[0] != 0x68 || f[7] != 0x68 {
        return None;
    }
    let (c, len) = (f[8], f[9] as usize);
    if f.get(11 + len) != Some(&0x16) || f[10 + len] != sum(&f[..10 + len]) {
        return None;
    }
    let d: Vec<u8> = f[10..10 + len].iter().map(|x| x.wrapping_sub(0x33)).collect();
    let meter: String = f[1..7].iter().rev().map(|x| format!("{x:02x}")).collect();
    let what = match c & 0x1F {
        0x11 | 0x01 => "read",
        0x12 | 0x02 => "read on",
        0x14 | 0x04 => "write",
        0x13 => "address",
        0x08 => "set the time",
        _ => "command",
    };
    let which = match d.len() {
        n if n >= 4 && c & 0x10 > 0 => format!(" {:02x}{:02x}{:02x}{:02x}", d[3], d[2], d[1], d[0]),
        _ => String::new(),
    };
    let data = if which.is_empty() { &d[..] } else { &d[4..] };
    let way = match c & 0xC0 {
        0x80 => ": ok",
        0xC0 => ": refused",
        _ => "?",
    };
    let text = format!("meter {meter}: {what}{which}{way}");
    said(
        wakes + 12 + len,
        if data.is_empty() {
            text
        } else {
            format!("{text} {}", hex(data))
        },
    )
}

/// A battery's cells from the `first`, in mV.
fn cells(first: usize, mv: &[u16]) -> Vec<Value> {
    let nth = |(k, v): (usize, &u16)| val(&format!("cell {}", first + k), *v, "mV");
    mv.iter().enumerate().map(nth).collect()
}

/// JBD's (Xiaoxiang's) battery boards.
pub(crate) fn jbd(b: &[u8]) -> Option<Said> {
    let &[0xDD, second, third, len, ..] = b else {
        return None;
    };
    let (len, n) = (len as usize, len as usize + 7);
    let check = b.get(2..n - 3)?.iter().fold(0u16, |s, x| s.wrapping_sub(*x as u16));
    if b.get(n - 1) != Some(&0x77) || be16(b, n - 3) != check {
        return None;
    }
    let d = &b[4..4 + len];
    let of = |k: u8| match k {
        3 => "state".into(),
        4 => "cells".into(),
        5 => "name".into(),
        0xE1 => "switches".into(),
        _ => format!("0x{k:02x}"),
    };
    if matches!(second, 0xA5 | 0x5A) {
        let what = of(third);
        return said(
            n,
            if second == 0xA5 {
                format!("{what}?")
            } else {
                with(format!("set {what}"), d)
            },
        );
    }
    if third != 0 {
        return said(n, format!("{}: refused", of(second)));
    }
    match second {
        3 if len >= 23 => {
            let (v, a) = (be16(d, 0) as f64 / 100.0, be16(d, 2) as i16 as f64 / 100.0);
            let mut text = format!("{v:.2} V, {a:.2} A, {} %, {} cells", d[19], d[21]);
            let warm = d[23..].as_chunks::<2>().0.iter().take(d[22] as usize);
            let warm: Vec<f64> = warm.map(|t| (u16::from_be_bytes(*t) as f64 - 2731.0) / 10.0).collect();
            if !warm.is_empty() {
                let t: Vec<String> = warm.iter().map(|t| format!("{t:.1}")).collect();
                text += &format!(", {} C", t.join(" "));
            }
            let mut values = vec![
                val("voltage", v, "V"),
                val("current", a, "A"),
                val("charge", d[19], "%"),
            ];
            let nth = |(k, t): (usize, &f64)| val(&format!("temperature {}", k + 1), *t, CELSIUS);
            values.extend(warm.iter().enumerate().map(nth));
            Some(Said(n, text, values))
        }
        4 if len >= 2 && len % 2 == 0 => {
            let mv: Vec<u16> = d.chunks(2).map(|x| be16(x, 0)).collect();
            let v: Vec<String> = mv.iter().map(|x| format!("{:.3}", *x as f64 / 1000.0)).collect();
            Some(Said(n, format!("cells {} V", v.join(" ")), cells(1, &mv)))
        }
        5 => said(n, format!("name \"{}\"", String::from_utf8_lossy(d))),
        k => said(
            n,
            if d.is_empty() {
                format!("{}: ok", of(k))
            } else {
                with(of(k), d)
            },
        ),
    }
}

/// Daly's battery boards.
pub(crate) fn daly(b: &[u8]) -> Option<Said> {
    let &[0xA5, from, what, 8, ..] = b else { return None };
    let d = b.get(4..12)?;
    if b.get(12) != Some(&sum(&b[..12])) {
        return None;
    }
    let of = [
        (0x90, "state"),
        (0x91, "highest and lowest cell"),
        (0x92, "temperatures"),
        (0x93, "switches"),
        (0x94, "what it is"),
        (0x95, "cells"),
        (0x96, "each temperature"),
        (0x97, "balancing"),
        (0x98, "faults"),
    ];
    let of = name(what as u32, &of, "command");
    if from >= 0x40 && d.iter().all(|x| *x == 0) {
        return said(13, format!("{of}?"));
    }
    match what {
        0x90 => {
            let v = be16(d, 0) as f64 / 10.0;
            let a = (be16(d, 4) as f64 - 30000.0) / 10.0;
            let full = be16(d, 6) as f64 / 10.0;
            Some(Said(
                13,
                format!("{v:.1} V, {a:.1} A, {full:.1} %"),
                vec![val("voltage", v, "V"), val("current", a, "A"), val("charge", full, "%")],
            ))
        }
        0x91 => {
            let (high, low) = (be16(d, 0), be16(d, 3));
            Some(Said(
                13,
                format!("cell {} highest, {high} mV; cell {} lowest, {low} mV", d[2], d[5]),
                vec![val("highest cell", high, "mV"), val("lowest cell", low, "mV")],
            ))
        }
        0x95 => {
            let mv = [1, 3, 5].map(|k| be16(d, k));
            let first = 3 * (d[0].max(1) as usize - 1) + 1;
            let text = format!(
                "cells {first} to {}: {} mV",
                first + 2,
                mv.map(|x| x.to_string()).join(" ")
            );
            Some(Said(13, text, cells(first, &mv)))
        }
        _ => said(13, with(of, d)),
    }
}

/// Hi-Link's radar that tracks three people (LD2450).
pub(crate) fn ld2450(b: &[u8]) -> Option<Said> {
    let d = b
        .get(4..28)
        .filter(|_| b[..4] == [0xAA, 0xFF, 3, 0] && b.get(28..30) == Some(&[0x55, 0xCC]))?;
    // (the highest bit set: positive)
    let number = |k: usize| {
        let (v, plus) = (le16(d, k) & 0x7FFF, d[k + 1] & 0x80 > 0);
        if plus { v as i32 } else { -(v as i32) }
    };
    let there: Vec<[i32; 3]> = (0..3)
        .filter(|k| d[8 * k..8 * k + 8].iter().any(|x| *x != 0))
        .map(|k| [0, 2, 4].map(|j| number(8 * k + j)))
        .collect();
    let one = |t: &[i32; 3]| format!("at {} {} mm, {} cm/s", t[0], t[1], t[2]);
    let text = match there.is_empty() {
        true => "nobody".into(),
        false => there.iter().map(one).collect::<Vec<_>>().join("; "),
    };
    let nth = |(k, t): (usize, &[i32; 3])| {
        ["x", "y"]
            .map(|a| format!("{a} {}", k + 1))
            .into_iter()
            .zip(*t)
            .map(|(name, v)| val(&name, v, "mm"))
            .collect::<Vec<_>>()
    };
    Some(Said(30, text, there.iter().enumerate().flat_map(nth).collect()))
}
