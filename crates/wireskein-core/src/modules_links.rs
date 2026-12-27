//! More of `modules`' readers, those of links and radios: corrections for a precise position (RTCM 3), electricity
//! meters (SML), radios as a computer has them (EnOcean's ESP3, TI's Zigbee, Z-Wave, Bluetooth's HCI), an STM32's own
//! loader, an RC receiver's (SUMD, SRXL2), PPP, a Cortex-M's trace (SWO), KNX, a smart card, SDI-12.

use crate::modules::{Said, be16, hex, le16, name, said, val, with};

/// A CRC of sixteen bits by 0x1021, the highest bit first.
fn crc_ccitt(b: &[u8]) -> u16 {
    b.iter().fold(0, |c, x| {
        (0..8).fold(c ^ u16::from(*x) << 8, |c, _| {
            if c >> 15 != 0 { c << 1 ^ 0x1021 } else { c << 1 }
        })
    })
}

/// The same, the lowest bit first, as HDLC has it.
fn crc_hdlc(b: &[u8]) -> u16 {
    !b.iter().fold(0xFFFF, |c, x| {
        (0..8).fold(
            c ^ u16::from(*x),
            |c, _| if c & 1 != 0 { c >> 1 ^ 0x8408 } else { c >> 1 },
        )
    })
}

/// Corrections for a satellite receiver: a length of ten bits, a message by its number, a CRC of 24 bits.
pub(crate) fn rtcm3(b: &[u8]) -> Option<Said> {
    const SYSTEMS: [(u16, &str); 7] = [
        (1070, "GPS"),
        (1080, "GLONASS"),
        (1090, "Galileo"),
        (1100, "SBAS"),
        (1110, "QZSS"),
        (1120, "BeiDou"),
        (1130, "NavIC"),
    ];
    let [0xD3, high @ 0..=3, low, ..] = *b else { return None };
    let n = usize::from(high) << 8 | usize::from(low);
    let c = b.get(..n + 3)?.iter().fold(0u32, |c, x| {
        (0..8).fold(c ^ u32::from(*x) << 16, |c, _| {
            if c >> 23 & 1 != 0 { c << 1 ^ 0x186_4CFB } else { c << 1 }
        })
    });
    if b.get(n + 3..n + 6)? != &(c & 0xFF_FFFF).to_be_bytes()[1..] {
        return None;
    }
    if n < 2 {
        return said(n + 6, "nothing");
    }
    let kind = be16(b, 3) >> 4;
    let what = match kind {
        1005 | 1006 => "where the station stands".into(),
        1007 | 1008 | 1033 => "the station's antenna".into(),
        1001..=1004 => "GPS as it is received".into(),
        1009..=1012 => "GLONASS as it is received".into(),
        1019 => "a GPS satellite's orbit".into(),
        1020 => "a GLONASS satellite's orbit".into(),
        1042 => "a BeiDou satellite's orbit".into(),
        1045 | 1046 => "a Galileo satellite's orbit".into(),
        1230 => "GLONASS' delays".into(),
        _ => match SYSTEMS.iter().find(|s| (1..=7).contains(&kind.wrapping_sub(s.0))) {
            Some((_, s)) => format!("{s} as it is received (MSM{})", kind % 10),
            None => format!("{} bytes", n),
        },
    };
    said(n + 6, format!("{kind}: {what}"))
}

/// A type and length of SML's: its kind, the bytes it takes with what it holds (a list's are its entries), the head's.
fn sml_head(b: &[u8]) -> Option<(u8, usize, usize)> {
    let (mut n, mut k) = (0usize, 0);
    loop {
        let x = *b.get(k)?;
        n = n << 4 | usize::from(x & 0x0F);
        k += 1;
        if x & 0x80 == 0 {
            return Some((b[0] >> 4 & 7, n, k));
        }
        if k > 3 {
            return None;
        }
    }
}

/// An entry of SML's: its kind, what it holds, how long it is.
fn sml_entry(b: &[u8]) -> Option<(u8, &[u8], usize)> {
    let (kind, n, head) = sml_head(b)?;
    if kind == 7 {
        return None;
    }
    let n = n.max(head);
    Some((kind, b.get(head..n)?, n))
}

fn sml_number(kind: u8, d: &[u8]) -> Option<f64> {
    let raw = (!d.is_empty() && d.len() <= 8).then(|| d.iter().fold(0u64, |a, x| a << 8 | u64::from(*x)))?;
    let free = 64 - 8 * d.len() as u32;
    match kind {
        5 => Some(((raw << free) as i64 >> free) as f64),
        6 => Some(raw as f64),
        _ => None,
    }
}

/// An electricity meter's readings (SML): between its marks, each with the number of what it is (OBIS).
pub(crate) fn sml(b: &[u8]) -> Option<Said> {
    const START: [u8; 8] = [0x1B, 0x1B, 0x1B, 0x1B, 1, 1, 1, 1];
    const END: [u8; 5] = [0x1B, 0x1B, 0x1B, 0x1B, 0x1A];
    const WHAT: [([u8; 3], &str); 12] = [
        ([1, 8, 0], "energy in"),
        ([1, 8, 1], "energy in, tariff 1"),
        ([1, 8, 2], "energy in, tariff 2"),
        ([2, 8, 0], "energy out"),
        ([16, 7, 0], "power"),
        ([36, 7, 0], "power L1"),
        ([56, 7, 0], "power L2"),
        ([76, 7, 0], "power L3"),
        ([32, 7, 0], "voltage L1"),
        ([52, 7, 0], "voltage L2"),
        ([72, 7, 0], "voltage L3"),
        ([14, 7, 0], "frequency"),
    ];
    const UNITS: [(u8, &str); 6] = [(27, "W"), (30, "Wh"), (33, "A"), (35, "V"), (44, "Hz"), (8, "°")];
    const MOST: usize = 4096;
    let b = &b[..b.len().min(MOST)];
    if !b.starts_with(&START) {
        return None;
    }
    let end = (8..b.len()).step_by(4).find(|&k| b[k..].starts_with(&END))?;
    let n = end + 8;
    if crc_hdlc(b.get(..n - 2)?) != le16(b.get(..n)?, n - 2) {
        return None;
    }
    let (mut text, mut values) = (vec![], vec![]);
    for k in 8..end {
        // (an entry of a list of seven: its number, how it is, when, the unit, the tens, the value)
        let [0x77, 7, 1, _, c, d, e, _, rest @ ..] = &b[k..end] else {
            continue;
        };
        let read = || {
            let mut at = 0;
            let mut next = || {
                let x = sml_entry(rest.get(at..)?)?;
                at += x.2;
                Some(x)
            };
            let (_, _, unit) = (next()?, next()?, next()?);
            let (tens, value) = (next()?, next()?);
            let unit = UNITS.iter().find(|u| Some(&u.0) == unit.1.first())?.1;
            let tens = sml_number(tens.0, tens.1).unwrap_or(0.0);
            Some((sml_number(value.0, value.1)? * 10f64.powi(tens as i32), unit))
        };
        let Some((v, unit)) = read() else { continue };
        let (v, unit) = if unit == "Wh" { (v / 1000.0, "kWh") } else { (v, unit) };
        let of = [*c, *d, *e];
        let what = WHAT
            .iter()
            .find(|w| w.0 == of)
            .map_or(format!("{c}.{d}.{e}"), |w| w.1.into());
        text.push(format!("{what} {} {unit}", (v * 1e4).round() / 1e4));
        values.push(val(&what, v, unit));
    }
    if text.is_empty() {
        text.push(format!("{} bytes", end - 8));
    }
    Some(Said(n, text.join(", "), values))
}

/// EnOcean's radios (ESP3): a head with its CRC, the data and what goes with it with theirs.
pub(crate) fn enocean(b: &[u8]) -> Option<Said> {
    let crc = |b: &[u8]| {
        b.iter().fold(0u8, |c, x| {
            (0..8).fold(c ^ x, |c, _| if c >> 7 != 0 { c << 1 ^ 7 } else { c << 1 })
        })
    };
    let [0x55, h, l, more, kind, check, rest @ ..] = b else {
        return None;
    };
    let (n, more) = (usize::from(u16::from_be_bytes([*h, *l])), usize::from(*more));
    if crc(&[*h, *l, more as u8, *kind]) != *check || rest.len() <= n + more || crc(&rest[..n + more]) != rest[n + more]
    {
        return None;
    }
    let d = &rest[..n];
    let text = match (kind, d) {
        (1, [org, data @ .., a, b, c, e, _]) => {
            let org = name(
                u32::from(*org),
                &[
                    (0xF6, "switch"),
                    (0xD5, "contact"),
                    (0xA5, "sensor"),
                    (0xD2, "device"),
                    (0xD4, "teach in"),
                ],
                "telegram",
            );
            format!("{org} {a:02x}{b:02x}{c:02x}{e:02x}: {}", hex(data))
        }
        (2, [0, data @ ..]) => with("ok", data),
        (2, [why, ..]) => format!("error {why}"),
        (4, [event, data @ ..]) => with(format!("event {event}"), data),
        (5, [command, data @ ..]) => with(format!("command {command}"), data),
        (k, d) => with(format!("packet {k}"), d),
    };
    said(7 + n + more, text)
}

/// TI's Zigbee radios (Z-Stack's ZNP): a length, two bytes of command, the XOR of all.
pub(crate) fn zigbee(b: &[u8]) -> Option<Said> {
    const SYSTEMS: [(u32, &str); 9] = [
        (1, "SYS"),
        (2, "MAC"),
        (3, "NWK"),
        (4, "AF"),
        (5, "ZDO"),
        (6, "SAPI"),
        (7, "UTIL"),
        (8, "DEBUG"),
        (15, "APP_CNF"),
    ];
    const NAMES: [(u32, &str); 14] = [
        (0x2101, "PING"),
        (0x2102, "VERSION"),
        (0x4100, "RESET"),
        (0x4180, "RESET"),
        (0x2401, "DATA_REQUEST"),
        (0x4481, "INCOMING_MSG"),
        (0x4480, "DATA_CONFIRM"),
        (0x2400, "REGISTER"),
        (0x45C1, "END_DEVICE_ANNOUNCE"),
        (0x45C0, "STATE_CHANGE"),
        (0x2700, "GET_DEVICE_INFO"),
        (0x2540, "STARTUP_FROM_APP"),
        (0x2536, "PERMIT_JOIN"),
        (0x45CA, "DEVICE_JOINED"),
    ];
    let [0xFE, n, c0, c1, ..] = *b else { return None };
    let all = usize::from(n) + 5;
    if n > 250 || b.get(1..all)?.iter().fold(0, |a, x| a ^ x) != 0 || !matches!(c0 >> 5, 1..=3) {
        return None;
    }
    let system = SYSTEMS.iter().find(|s| s.0 == u32::from(c0 & 31))?.1;
    // (an answer has the number of what was asked)
    let number = u32::from(if c0 >> 5 == 3 { c0 & 31 | 0x20 } else { c0 }) << 8 | u32::from(c1);
    let what = name(number, &NAMES, "command");
    let answer = if c0 >> 5 == 3 { " answered" } else { "" };
    said(all, with(format!("{system} {what}{answer}"), &b[4..all - 1]))
}

/// A Z-Wave radio: a length, asked or answered, a command, and the XOR of all.
pub(crate) fn z_wave(b: &[u8]) -> Option<Said> {
    const COMMANDS: [(u32, &str); 14] = [
        (0x02, "what is there"),
        (0x04, "from a node"),
        (0x05, "what can it do"),
        (0x07, "what can the chip do"),
        (0x13, "send"),
        (0x15, "version"),
        (0x20, "ID"),
        (0x41, "about a node"),
        (0x42, "set to defaults"),
        (0x49, "a node said what it is"),
        (0x4A, "add a node"),
        (0x4B, "remove a node"),
        (0x56, "SUC node"),
        (0x60, "ask a node what it is"),
    ];
    // (what is said by one byte: a frame after it, or nothing yet)
    match *b {
        [_, x, ..] if b[0] != 1 && x != 1 => return None,
        [0x06, ..] => return said(1, "ACK"),
        [0x15, ..] => return said(1, "NAK"),
        [0x18, ..] => return said(1, "cancelled"),
        _ => {}
    }
    let [1, n @ 3..=200, kind @ (0 | 1), command, ..] = *b else {
        return None;
    };
    let all = usize::from(n) + 2;
    if b.get(1..all)?.iter().fold(0xFF, |a, x| a ^ x) != 0 {
        return None;
    }
    let what = name(u32::from(command), &COMMANDS, "command");
    let d = &b[4..all - 1];
    let text = match (kind, command, d) {
        (0, 0x13, [node, n, data @ ..]) if data.len() >= usize::from(*n) => {
            format!("send to node {node}: {}", hex(&data[..usize::from(*n)]))
        }
        (0, 0x04, [_, node, n, data @ ..]) if data.len() >= usize::from(*n) => {
            format!("from node {node}: {}", hex(&data[..usize::from(*n)]))
        }
        (1, _, d) => with(format!("{what}: answer"), d),
        (_, _, d) => with(what, d),
    };
    said(all, text)
}

/// A Bluetooth chip as its computer has it (HCI on a UART): no check, so only what is known counts.
pub(crate) fn bluetooth(b: &[u8]) -> Option<Said> {
    const COMMANDS: [(u32, &str); 20] = [
        (0x0406, "disconnect"),
        (0x0C01, "which events"),
        (0x0C03, "reset"),
        (0x0C13, "set the name"),
        (0x0C14, "read the name"),
        (0x1001, "read the version"),
        (0x1002, "read what it knows"),
        (0x1003, "read what it can do"),
        (0x1005, "read the buffers' size"),
        (0x1009, "read its address"),
        (0x2001, "LE: which events"),
        (0x2002, "LE: read the buffers' size"),
        (0x2003, "LE: read what it can do"),
        (0x2005, "LE: set a random address"),
        (0x2006, "LE: how to advertise"),
        (0x2008, "LE: what to advertise"),
        (0x2009, "LE: what to answer a scan"),
        (0x200A, "LE: advertise"),
        (0x200B, "LE: how to scan"),
        (0x200C, "LE: scan"),
    ];
    // (a command not in the table says something of itself: bytes that only count up are no HCI)
    let command = |c: u16, says: bool| match COMMANDS.iter().find(|x| x.0 == u32::from(c)) {
        Some(x) => Some(x.1.to_string()),
        None if !says || c & 0x3FF == 0 || c == 0xFFFF => None,
        None => match (c >> 10, c & 0x3FF) {
            (1 | 3 | 8, ..=0x7F) | (4 | 5, ..=0x0B) => Some(format!("command 0x{c:04x}")),
            (0x3F, _) => Some(format!("the maker's command 0x{c:04x}")),
            _ => None,
        },
    };
    match *b {
        [1, _, _, n, ..] => {
            let d = b.get(4..4 + usize::from(n))?;
            said(4 + usize::from(n), with(command(le16(b, 1), n > 0)?, d))
        }
        [4, event, n, ..] => {
            let d = b.get(3..3 + usize::from(n))?;
            let done = |s: u8| {
                if s == 0 {
                    "ok".to_string()
                } else {
                    format!("error 0x{s:02x}")
                }
            };
            let text = match (event, d) {
                (0x0E, [_, a, b, s, rest @ ..]) => with(
                    format!("{}: {}", command(u16::from_le_bytes([*a, *b]), true)?, done(*s)),
                    rest,
                ),
                (0x0F, [s, _, a, b]) => {
                    format!("{}: taken, {}", command(u16::from_le_bytes([*a, *b]), true)?, done(*s))
                }
                (0x05, [_, _, _, why]) => format!("disconnected (0x{why:02x})"),
                (0x13, [k, ..]) => format!("{k} links' packets sent"),
                (0x3E, [1 | 0x0A, _, _, _, ..]) => "LE: connected".into(),
                (0x3E, [2 | 0x0D, ..]) => "LE: heard one that advertises".into(),
                (0x3E, [k @ 3..=0x40, ..]) => format!("LE: event {k}"),
                (0xFF, d) => with("the maker's event", d),
                _ => return None,
            };
            said(3 + usize::from(n), text)
        }
        [2, _, _, _, _, ..] => {
            let n = usize::from(le16(b, 3));
            let d = b.get(5..5 + n).filter(|_| (4..=1024).contains(&n))?;
            // (a piece of a packet, or its start: how long it is all told, and its channel)
            let (long, flags) = (usize::from(le16(d, 0)) + 4, le16(b, 1) >> 12);
            let starts = le16(d, 2) > 0 && (long == n || (long > n && n >= 27));
            if !(flags == 1 || (flags == 0 || flags == 2) && starts) {
                return None;
            }
            said(5 + n, format!("data of link {}: {}", le16(b, 1) & 0xFFF, hex(d)))
        }
        _ => None,
    }
}

/// What an STM32's own loader is told on its UART: a command and its complement, an address, data, each with a check.
pub(crate) fn stm32(b: &[u8]) -> Option<Said> {
    const COMMANDS: [(u32, &str); 12] = [
        (0x00, "what can you do"),
        (0x01, "version"),
        (0x02, "which chip"),
        (0x11, "read memory"),
        (0x21, "go"),
        (0x31, "write memory"),
        (0x43, "erase"),
        (0x44, "erase"),
        (0x63, "protect"),
        (0x73, "unprotect"),
        (0x82, "protect from reading"),
        (0x92, "let it be read"),
    ];
    let xor = |b: &[u8]| b.iter().fold(0, |a, x| a ^ x);
    match *b {
        [0x7F, ..] => return said(1, "hello"),
        [c, d, ..] if c ^ d == 0xFF && !b[2..].starts_with(&[c, d]) && COMMANDS.iter().any(|x| x.0 == u32::from(c)) => {
            return said(2, name(u32::from(c), &COMMANDS, "command"));
        }
        [0xFF, 0xFF, 0, ..] => return said(3, "all of it"),
        [0x08 | 0x1F | 0x20 | 0x24 | 0x30, _, _, _, check, ..] if xor(&b[..4]) == check => {
            return said(5, format!("at 0x{}", hex(&b[..4]).replace(' ', "")));
        }
        _ => {}
    }
    // (how many, less one, and as many)
    let n = usize::from(*b.first()?) + 1;
    let all = b.get(..n + 2).filter(|_| n >= 4 && n.is_multiple_of(4))?;
    (xor(all) == 0).then(|| Said(n + 2, format!("{n} bytes: {}", hex(&all[1..n + 1])), vec![]))
}

/// A receiver's channels in us (Graupner's SUMD).
pub(crate) fn sumd(b: &[u8]) -> Option<Said> {
    let [0xA8, state @ (1 | 0x81), n @ 2..=32, ..] = *b else {
        return None;
    };
    let all = 3 + 2 * usize::from(n) + 2;
    if crc_ccitt(b.get(..all - 2)?) != be16(b.get(..all)?, all - 2) {
        return None;
    }
    let us: Vec<String> = (0..usize::from(n))
        .map(|k| (be16(b, 3 + 2 * k) / 8).to_string())
        .collect();
    let lost = if state != 1 { ", no signal" } else { "" };
    said(all, format!("{} us{lost}", us.join(" ")))
}

/// Spektrum's receivers and what is on their line (SRXL2).
pub(crate) fn srxl2(b: &[u8]) -> Option<Said> {
    let [0xA6, kind, n @ 5..=80, ..] = *b else { return None };
    let n = usize::from(n);
    if crc_ccitt(b.get(..n - 2)?) != be16(b.get(..n)?, n - 2) {
        return None;
    }
    let d = &b[3..n - 2];
    let text = match (kind, d) {
        (0x21, [from, to, ..]) => format!("handshake {from:02x} to {to:02x}"),
        (0xCD, [0 | 1, reply, rest @ ..]) if rest.len() >= 7 => {
            let mask = u32::from_le_bytes([rest[3], rest[4], rest[5], rest[6]]);
            let set = (0..32).filter(|k| mask >> k & 1 != 0);
            let us = set.zip(rest[7..].as_chunks::<2>().0).map(|(k, v)| {
                // (32768 the middle, 1500 us)
                format!(
                    "{}: {:.0}",
                    k + 1,
                    1500.0 + (f64::from(u16::from_le_bytes(*v)) - 32768.0) / 54.64
                )
            });
            let us: Vec<String> = us.collect();
            let asked = if *reply != 0 {
                format!(", asks {reply:02x}")
            } else {
                String::new()
            };
            format!("channels {} us{asked}", us.join(", "))
        }
        (0xCD, [2, ..]) => "video transmitter".into(),
        (0x41, d) => with("bind", d),
        (0x50, d) => with("setting", d),
        (0x80, [to, d @ ..]) => with(format!("telemetry to {to:02x}"), d),
        (0x55, d) => with("signal", d),
        _ => return None,
    };
    said(n, text)
}

/// Spektrum's satellite receivers (DSMX, DSM2): sixteen bytes, how much was missed, the system, seven channels with
/// their numbers, of 2048 or 1024 steps.
pub(crate) fn satellite(b: &[u8]) -> Option<Said> {
    let b = b.get(..16)?;
    let fine = match b[1] {
        0x12 | 0xA2 | 0xB2 => true,
        0x01 => false,
        _ => return None,
    };
    let (shift, most) = if fine { (11, 2048.0) } else { (10, 1024.0) };
    let mut set: Vec<(u16, f64)> = vec![];
    for v in b[2..].as_chunks::<2>().0 {
        let v = u16::from_be_bytes(*v);
        if v == 0xFFFF {
            continue;
        }
        let (n, x) = (v >> shift & 15, f64::from(v & ((1 << shift) - 1)));
        if n > 11 || set.iter().any(|c| c.0 == n) || !fine && v >> 14 & 1 != 0 {
            return None;
        }
        // (the middle 1500 us; 1194 steps of 2048 for 700 us)
        set.push((n, 1500.0 + (x / most - 0.5) * 2048.0 * 0.583));
    }
    if set.len() < 4 {
        return None;
    }
    set.sort_by_key(|c| c.0);
    let us: Vec<String> = set.iter().map(|(n, v)| format!("{}: {v:.0}", n + 1)).collect();
    let missed = if b[0] > 0 {
        format!(", {} missed", b[0])
    } else {
        String::new()
    };
    said(16, format!("channels {} us{missed}", us.join(", ")))
}

/// What a smart card says as it is woken (ISO 7816-3's answer to reset): how long, the protocols it knows, its maker's
/// own bytes.
fn answer_to_reset(b: &[u8]) -> Option<Said> {
    let (&[0x3B, t0], mut at) = (b.first_chunk::<2>()?, 2) else {
        return None;
    };
    let (mut more, mut knows) = (t0 >> 4, vec![]);
    // (up to four bytes a round, the last of them saying what the next round holds)
    while more != 0 {
        at += (more & 7).count_ones() as usize;
        if more & 8 == 0 {
            break;
        }
        let td = *b.get(at)?;
        at += 1;
        if at > 24 {
            return None;
        }
        if td & 15 < 15 && !knows.contains(&(td & 15)) {
            knows.push(td & 15);
        }
        more = td >> 4;
    }
    let own = b.get(at..at + usize::from(t0 & 15))?;
    at += own.len();
    // (a check of all but the first byte where it knows more than T=0)
    if knows.iter().any(|t| *t != 0) {
        if b.get(1..=at)?.iter().fold(0, |x, y| x ^ y) != 0 {
            return None;
        }
        at += 1;
    }
    if knows.is_empty() {
        knows.push(0);
    }
    let knows: Vec<String> = knows.iter().map(|t| format!("T={t}")).collect();
    let text = format!("the card wakes: {}", knows.join(", "));
    said(
        at,
        if own.is_empty() {
            text
        } else {
            format!("{text}, of its maker {}", hex(own))
        },
    )
}

/// A smart card's talk (ISO 7816, T=0): its answer to reset; a command of five bytes, the card's byte that takes it,
/// the data one way or the other, and how it went.
pub(crate) fn smart_card(b: &[u8]) -> Option<Said> {
    const COMMANDS: [(u32, &str); 24] = [
        (0x04, "deactivate"),
        (0x10, "terminal profile"),
        (0x12, "fetch"),
        (0x14, "terminal response"),
        (0x20, "check the PIN"),
        (0x24, "change the PIN"),
        (0x2C, "unblock the PIN"),
        (0x44, "activate"),
        (0x70, "a channel"),
        (0x82, "the terminal proves itself"),
        (0x84, "a random number"),
        (0x88, "the card proves itself"),
        (0xA2, "search"),
        (0xA4, "select"),
        (0xA8, "what can you do"),
        (0xAE, "a cryptogram"),
        (0xB0, "read"),
        (0xB2, "read a record"),
        (0xC0, "the rest of the answer"),
        (0xC2, "envelope"),
        (0xCA, "read an entry"),
        (0xD6, "write"),
        (0xDC, "write a record"),
        (0xF2, "state?"),
    ];
    if b.first() == Some(&0x3B) {
        return answer_to_reset(b);
    }
    let &[class, ins, p1, p2, n] = b.first_chunk::<5>()?;
    let of = COMMANDS.iter().find(|c| c.0 == u32::from(ins))?.1;
    if !matches!(class, 0..=0x0F | 0x80..=0x8F | 0xA0..=0xAF) {
        return None;
    }
    // (0x60 again and again: wait)
    let waits = |at: usize| at + b[at.min(b.len())..].iter().take_while(|x| **x == 0x60).count();
    let mut at = waits(5);
    let mut data: &[u8] = &[];
    if *b.get(at)? == ins {
        // (none asked for is all there is, 256, where the card is to say something)
        let n = if n == 0 && matches!(ins, 0xB0 | 0xB2 | 0xC0 | 0xCA | 0xF2 | 0x12) {
            256
        } else {
            usize::from(n)
        };
        data = b.get(at + 1..at + 1 + n)?;
        at = waits(at + 1 + n);
    }
    let &[one, two] = b.get(at..)?.first_chunk::<2>()?;
    let went = match (one, two) {
        (0x90, 0) => "ok".to_string(),
        (0x61, n) => format!("ok, {n} bytes more to fetch"),
        (0x9F, n) => format!("ok, {n} bytes to fetch"),
        (0x91, n) => format!("ok, {n} bytes for the phone"),
        (0x6C, n) => format!("ask for {n} bytes"),
        (0x63, n) if n >> 4 == 0xC => format!("wrong, {} tries left", n & 15),
        (0x69, 0x82) => "refused: not allowed yet".into(),
        (0x69, 0x83) => "refused: blocked".into(),
        (0x69, 0x85) => "refused: not now".into(),
        (0x6A, 0x82) => "no such file".into(),
        (0x6A, 0x83) => "no such record".into(),
        (0x6A, 0x86) | (0x6B, _) => "refused: wrong parameters".into(),
        (0x6D, _) => "it knows no such command".into(),
        (0x6E, _) => "it knows no such class".into(),
        (0x62..=0x6F, _) => format!("refused: {one:02x} {two:02x}"),
        _ => return None,
    };
    let what = match ins {
        0xA4 | 0x20 | 0xC0 | 0x84 | 0xF2 | 0x88 | 0x10 | 0x12 | 0x14 => of.to_string(),
        _ => format!("{of} {p1:02x} {p2:02x}"),
    };
    said(at + 2, format!("{}: {went}", with(what, data)))
}

/// SDI-12, the bus of soil and weather sensors: a command (`0M!`) and the line that answers it, by the sensor's number.
pub(crate) fn sdi12(b: &[u8]) -> Option<Said> {
    const LONG: usize = 82;
    let n = b.iter().take(8).position(|x| *x == b'!')?;
    let (&who, ask) = b[..n].split_first()?;
    let is = |x: u8| x.is_ascii_alphanumeric();
    if !(is(who) || who == b'?') || !ask.iter().all(|x| is(*x)) || who == b'?' && !ask.is_empty() {
        return None;
    }
    let ask = std::str::from_utf8(ask).ok()?;
    let what = match ask {
        "" => "there?".to_string(),
        "I" => "who are you".into(),
        "V" => "check yourself".into(),
        _ => match (ask.as_bytes()[0], &ask[1..]) {
            (b'M' | b'C', _) if ask.len() <= 3 => "measure".into(),
            (b'D', k) if k.len() == 1 => format!("values {k}"),
            (b'R', k) if k.len() <= 2 => "values now".into(),
            (b'A', to) if to.len() == 1 => format!("be number {to}"),
            _ => return None,
        },
    };
    let rest = &b[n + 1..];
    let line = rest
        .iter()
        .take(LONG)
        .position(|x| *x == b'\n')
        .filter(|e| *e > 1 && rest[e - 1] == b'\r');
    let number = match who {
        b'?' => "any sensor".to_string(),
        w => format!("sensor {}", char::from(w)),
    };
    // (another command comes first, or nothing does: no answer)
    let answer = line
        .map(|e| &rest[..e - 1])
        .filter(|a| who == b'?' || a[0] == who || ask.starts_with('A'));
    let Some(answer) = answer.filter(|a| a.iter().all(|x| (0x20..0x7F).contains(x) && *x != b'!')) else {
        return said(n + 1, format!("{number}: {what}"));
    };
    let long = n + 1 + answer.len() + 2;
    let says = std::str::from_utf8(&answer[1..]).ok()?;
    let digits = says.bytes().all(|x| x.is_ascii_digit());
    let text = match ask.as_bytes().first() {
        Some(b'M' | b'C' | b'V') if digits && (4..=5).contains(&says.len()) => {
            let (wait, many) = (says[..3].parse::<u32>().ok()?, says[3..].parse::<u32>().ok()?);
            format!("{many} values in {wait} s")
        }
        Some(b'D' | b'R') => says.replace('+', " ").replace('-', " -").trim().to_string(),
        None => format!("number {} is here", char::from(answer[0])),
        _ => says.trim().to_string(),
    };
    said(long, format!("{number}: {what}: {text}"))
}

/// A telegram on the KNX bus: who tells whom what, all of it XORed at its end, and the byte that answers it.
pub(crate) fn knx(b: &[u8]) -> Option<Said> {
    if b[0] & 0xD3 != 0x90 {
        return None;
    }
    let long = usize::from(b.get(5)? & 15) + 8;
    let t = b.get(..long)?;
    if t.iter().fold(0, |x, y| x ^ y) != 0xFF {
        return None;
    }
    let (long, answer) = match b.get(long) {
        Some(0xCC) => (long + 1, ", taken"),
        Some(0x0C) => (long + 1, ", not taken"),
        Some(0xC0) => (long + 1, ", busy"),
        _ => (long, ""),
    };
    let last = t.len() - 1;
    let told = |text: String| said(long, format!("{text}{answer}"));
    let whom = be16(t, 3);
    let from = format!("{}.{}.{}", t[1] >> 4, t[1] & 15, t[2]);
    let to = match t[5] >> 7 {
        1 => format!("{}/{}/{}", whom >> 11, whom >> 8 & 7, whom & 0xFF),
        _ => format!("{}.{}.{}", t[3] >> 4, t[3] & 15, t[4]),
    };
    let (high, Some(low)) = (t[6], t.get(7).filter(|_| last > 7)) else {
        let what = match t[6] {
            0x80 => "connects",
            0x81 => "disconnects",
            c if c & 0xC3 == 0xC2 => "acknowledges",
            _ => "a control",
        };
        return told(format!("{from} to {to}: {what}"));
    };
    let what = match (u16::from(high & 3) << 8 | u16::from(*low)) >> 6 {
        0 => "asks",
        1 => "answers",
        2 => "writes",
        3 => "sets the address",
        10 => "reads memory",
        11 => return told(format!("{from} to {to}: answers with memory: {}", hex(&t[8..last]))),
        12 => "writes memory",
        _ => "a service",
    };
    let d = &t[8..last];
    let small = low & 0x3F;
    match (what, d.is_empty()) {
        ("asks", _) => told(format!("{from} asks {to}")),
        ("answers" | "writes", true) => told(format!("{from} {what} {to}: {small}")),
        // (two bytes are most often a number of the bus's own: hundredths, an exponent of two before them)
        ("answers" | "writes", _) if d.len() == 2 => {
            let v = be16(d, 0);
            let m = i32::from(v & 0x7FF) - if v >> 15 != 0 { 2048 } else { 0 };
            let x = f64::from(m << (v >> 11 & 15)) / 100.0;
            told(format!("{from} {what} {to}: {} ({x} as a number)", hex(d)))
        }
        _ => told(with(format!("{from} {what} {to}"), d)),
    }
}

/// A packet of an ITM (a Cortex-M's trace): how many bytes, what it is.
enum Trace {
    /// Written to a port by the program: which, its bytes.
    Port(u8, usize),
    /// The time since the one before, a pad, an overflow: nothing of the program's.
    Aside(usize),
    Lost,
    Exception(u16, u8),
    Counter(u32),
    Sleeps,
}

fn trace(b: &[u8]) -> Option<Trace> {
    let more = |b: &[u8]| Some(1 + b.iter().take(4).position(|x| x & 0x80 == 0)?);
    Some(match *b {
        [0x70, ..] => Trace::Lost,
        [0, ..] => {
            let n = b.iter().position(|x| *x != 0)?;
            (n >= 5 && b[n] == 0x80).then_some(Trace::Aside(n + 1))?
        }
        [0xC0 | 0xD0 | 0xE0 | 0xF0 | 0x94 | 0xB4, ref d @ ..] => Trace::Aside(1 + more(d)?),
        [0x0E, a, b, ..] if b & 0xCE == 0 && b >> 4 != 0 => {
            Trace::Exception(u16::from(a) | u16::from(b & 1) << 8, b >> 4)
        }
        [0x17, a, b, c, d, ..] if a & 1 == 0 && matches!(d, 0 | 8 | 0x10 | 0x20 | 0x24 | 0x30) => {
            Trace::Counter(u32::from_le_bytes([a, b, c, d]))
        }
        [0x15, 0, ..] => Trace::Sleeps,
        // (port 0 is a program's text; the few after it whatever it likes)
        [1, 9 | 10 | 13 | 27 | 0x20..=0x7E | 0x80.., ..] => Trace::Port(0, 1),
        [h @ (0x09..=0x0B | 0x11..=0x13 | 0x19..=0x1B), ..] => {
            let n = [1, 2, 4][usize::from(h & 3) - 1];
            (b.len() > n).then_some(Trace::Port(h >> 3, n))?
        }
        _ => return None,
    })
}

/// What a Cortex-M says on its SWO (an ITM's packets): the program's text (port 0), a line of it at a time, what it
/// writes to the other ports, exceptions, where it runs. Told by four packets after each other.
pub(crate) fn swo(b: &[u8]) -> Option<Said> {
    const ALIKE: usize = 4;
    const LINE: usize = 200;
    let long = |t: &Trace| match *t {
        Trace::Port(_, n) => 1 + n,
        Trace::Aside(n) => n,
        Trace::Lost => 1,
        Trace::Exception(..) => 3,
        Trace::Counter(_) => 5,
        Trace::Sleeps => 2,
    };
    let mut at = 0;
    for _ in 0..ALIKE {
        if at < b.len() {
            at += long(&trace(&b[at..])?);
        }
    }
    let first = trace(b)?;
    let n = long(&first);
    let which = |n: u16| match n {
        1 => "reset".to_string(),
        2 => "NMI".into(),
        3 => "HardFault".into(),
        4 => "MemManage".into(),
        5 => "BusFault".into(),
        6 => "UsageFault".into(),
        11 => "SVCall".into(),
        12 => "DebugMonitor".into(),
        14 => "PendSV".into(),
        15 => "SysTick".into(),
        n if n >= 16 => format!("interrupt {}", n - 16),
        n => format!("exception {n}"),
    };
    match first {
        Trace::Port(0, _) => {
            // (the line to its end, the times between its characters left out)
            let (mut line, mut at, mut n) = (vec![], 0, 0);
            while let Some(t) = trace(&b[at..]) {
                match t {
                    Trace::Port(0, _) => line.push(b[at + 1]),
                    Trace::Aside(_) => {}
                    _ => break,
                }
                at += long(&t);
                n = if matches!(t, Trace::Port(..)) { at } else { n };
                if line.last() == Some(&b'\n') || line.len() >= LINE || at >= b.len() {
                    break;
                }
            }
            said(n, format!("\"{}\"", String::from_utf8_lossy(&line).escape_debug()))
        }
        Trace::Port(p, k) => {
            let v = b[1..1 + k].iter().rev().fold(0u32, |v, x| v << 8 | u32::from(*x));
            said(n, format!("port {p}: 0x{v:0w$x}", w = 2 * k))
        }
        Trace::Exception(e, 1) => said(n, format!("{} begins", which(e))),
        Trace::Exception(e, 2) => said(n, format!("{} ends", which(e))),
        Trace::Exception(0, _) => said(n, "back to the program"),
        Trace::Exception(e, _) => said(n, format!("back to {}", which(e))),
        Trace::Counter(pc) => said(n, format!("runs at 0x{pc:08x}")),
        Trace::Sleeps => said(n, "sleeps"),
        Trace::Lost => said(n, "some was lost: too much for the line's rate"),
        // (a time on its own is not told)
        Trace::Aside(n) if n > 5 => said(n, "start"),
        Trace::Aside(_) => None,
    }
}

/// PPP on a serial line: frames between 0x7E, their escapes undone.
pub(crate) fn ppp(b: &[u8]) -> Option<Said> {
    const MOST: usize = 2 * 1600;
    let [0x7E, rest @ ..] = b else { return None };
    let n = rest.iter().take(MOST).position(|x| *x == 0x7E)?;
    let (mut d, mut turned) = (vec![], false);
    for x in &rest[..n] {
        match (turned, *x) {
            (false, 0x7D) => turned = true,
            (t, x) => {
                d.push(if t { x ^ 0x20 } else { x });
                turned = false;
            }
        }
    }
    let (body, check) = d.split_at_checked(d.len().checked_sub(2)?)?;
    if body.len() < 4 || crc_hdlc(body).to_le_bytes() != check {
        return None;
    }
    let body = body.strip_prefix(&[0xFF, 3]).unwrap_or(body);
    let (kind, d) = match body {
        [a, d @ ..] if a & 1 != 0 => (u32::from(*a), d),
        [a, b, d @ ..] => (u32::from(u16::from_be_bytes([*a, *b])), d),
        _ => return None,
    };
    const KINDS: [(u32, &str); 8] = [
        (0x21, "IP"),
        (0x57, "IPv6"),
        (0xC021, "LCP"),
        (0x8021, "IPCP"),
        (0x8057, "IPV6CP"),
        (0xC023, "PAP"),
        (0xC223, "CHAP"),
        (0x80FD, "CCP"),
    ];
    let what = name(kind, &KINDS, "protocol");
    let text = match (kind, d) {
        (0xC021 | 0x8021 | 0x8057 | 0x80FD, [code @ 1..=11, id, _, _, rest @ ..]) => {
            const CODES: [&str; 11] = [
                "asks",
                "agrees",
                "not so",
                "refuses",
                "wants to end",
                "ended",
                "does not know that code",
                "does not know that protocol",
                "are you there",
                "still there",
                "throw away",
            ];
            with(format!("{what} {} #{id}", CODES[usize::from(*code) - 1]), rest)
        }
        (0x21, d @ [0x45..=0x4F, ..]) if d.len() >= 20 => {
            let kind = name(u32::from(d[9]), &[(1, "ICMP"), (6, "TCP"), (17, "UDP")], "protocol");
            let ip = |k: usize| format!("{}.{}.{}.{}", d[k], d[k + 1], d[k + 2], d[k + 3]);
            format!("{kind} {} to {}, {} bytes", ip(12), ip(16), d.len())
        }
        (_, d) => with(what, d),
    };
    // (its end may be the next one's start)
    let end = usize::from(rest.get(n + 1).is_none_or(|x| *x == 0x7E));
    said(n + 1 + end, text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn values(s: &Said) -> Vec<(String, f64)> {
        let of = |v: &Value| (v["name"].as_str().unwrap().to_string(), v["value"].as_f64().unwrap());
        s.2.iter().map(of).collect()
    }

    #[test]
    fn a_meter_s_readings() {
        let mut b = vec![0x1B, 0x1B, 0x1B, 0x1B, 1, 1, 1, 1];
        // 1234.5678 kWh (tenths of a Wh), with a state; -345 W
        b.extend([
            0x77, 7, 1, 0, 1, 8, 0, 0xFF, 0x65, 0, 0, 1, 0x82, 1, 0x62, 0x1E, 0x52, 0xFF,
        ]);
        b.extend([0x65, 0, 0xBC, 0x61, 0x4E, 1]);
        b.extend([
            0x77, 7, 1, 0, 16, 7, 0, 0xFF, 1, 1, 0x62, 0x1B, 0x52, 0, 0x53, 0xFE, 0xA7, 1,
        ]);
        while !b.len().is_multiple_of(4) {
            b.push(0);
        }
        b.extend([0x1B, 0x1B, 0x1B, 0x1B, 0x1A, 0]);
        let c = crc_hdlc(&b);
        b.extend(c.to_le_bytes());
        let s = sml(&b).unwrap();
        assert_eq!((s.0, s.1.as_str()), (b.len(), "energy in 1234.5678 kWh, power -345 W"));
        assert_eq!(values(&s)[1], ("power".into(), -345.0));
        b[20] ^= 1;
        assert!(sml(&b).is_none());
    }

    #[test]
    fn the_checks() {
        // CRC-16/XMODEM and CRC-16/X-25 of "123456789"
        assert_eq!(crc_ccitt(b"123456789"), 0x31C3);
        assert_eq!(crc_hdlc(b"123456789"), 0x906E);
        // RTCM 10403's example: message 1005
        let b = [
            0xD3, 0x00, 0x13, 0x3E, 0xD7, 0xD3, 0x02, 0x02, 0x98, 0x0E, 0xDE, 0xEF, 0x34, 0xB4, 0xBD, 0x62, 0xAC, 0x09,
            0x41, 0x98, 0x6F, 0x33, 0x36, 0x0B, 0x98,
        ];
        let s = rtcm3(&b).unwrap();
        assert_eq!((s.0, s.1.as_str()), (25, "1005: where the station stands"));
    }
}
