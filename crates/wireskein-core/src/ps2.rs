//! PS/2 (Python's `_engine/ps2.py`): CLK and DATA idling high, CLK in bursts at 10-16.7 kHz, a byte a burst: a start 0,
//! 8 data bits LSB first, odd parity, a stop 1. The device drives the clock both ways: its own byte is read at CLK's
//! falls, the host's at its rises, where the device answers with a 0 after the stop. The host asks for that by holding
//! CLK low, and holds the device off so too. What the bytes say: a keyboard's keys, a mouse's movements, the host's
//! commands.

use crate::Candidate;
use crate::kernels::{deglitch, median};
use crate::view::{Channel, View};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

pub const MIN_HZ: f64 = 5000.0;
pub const MAX_HZ: f64 = 30000.0;
pub const EVIDENCE_BITS: f64 = 8.0;
/// CLK low this many of its half periods is the host holding it (100 us and more, the clock's 50 at most).
const HELD: f64 = 1.7;

/// The keys by their codes (scan code set 2), and those after E0.
#[rustfmt::skip]
const KEYS: [(u8, &str); 92] = [
    (0x1C, "A"), (0x32, "B"), (0x21, "C"), (0x23, "D"), (0x24, "E"), (0x2B, "F"), (0x34, "G"), (0x33, "H"),
    (0x43, "I"), (0x3B, "J"), (0x42, "K"), (0x4B, "L"), (0x3A, "M"), (0x31, "N"), (0x44, "O"), (0x4D, "P"),
    (0x15, "Q"), (0x2D, "R"), (0x1B, "S"), (0x2C, "T"), (0x3C, "U"), (0x2A, "V"), (0x1D, "W"), (0x22, "X"),
    (0x35, "Y"), (0x1A, "Z"), (0x45, "0"), (0x16, "1"), (0x1E, "2"), (0x26, "3"), (0x25, "4"), (0x2E, "5"),
    (0x36, "6"), (0x3D, "7"), (0x3E, "8"), (0x46, "9"), (0x0E, "`"), (0x4E, "-"), (0x55, "="), (0x5D, "\\"),
    (0x54, "["), (0x5B, "]"), (0x4C, ";"), (0x52, "'"), (0x41, ","), (0x49, "."), (0x4A, "/"), (0x61, "ISO \\"),
    (0x66, "Backspace"), (0x29, "Space"), (0x0D, "Tab"), (0x58, "Caps Lock"), (0x12, "Left Shift"),
    (0x14, "Left Ctrl"), (0x11, "Left Alt"), (0x59, "Right Shift"), (0x5A, "Enter"), (0x76, "Esc"), (0x05, "F1"),
    (0x06, "F2"), (0x04, "F3"), (0x0C, "F4"), (0x03, "F5"), (0x0B, "F6"), (0x83, "F7"), (0x0A, "F8"), (0x01, "F9"),
    (0x09, "F10"), (0x78, "F11"), (0x07, "F12"), (0x7E, "Scroll Lock"), (0x77, "Num Lock"), (0x7C, "KP *"),
    (0x7B, "KP -"), (0x79, "KP +"), (0x71, "KP ."), (0x70, "KP 0"), (0x69, "KP 1"), (0x72, "KP 2"), (0x7A, "KP 3"),
    (0x6B, "KP 4"), (0x73, "KP 5"), (0x74, "KP 6"), (0x6C, "KP 7"), (0x75, "KP 8"), (0x7D, "KP 9"), (0x84, "SysRq"),
    (0x13, "Kana"), (0x64, "Henkan"), (0x67, "Muhenkan"), (0x6A, "Yen"), (0x51, "Ro"),
];
#[rustfmt::skip]
const KEYS_E0: [(u8, &str); 31] = [
    (0x11, "Right Alt"), (0x14, "Right Ctrl"), (0x1F, "Left Win"), (0x27, "Right Win"), (0x2F, "Menu"),
    (0x4A, "KP /"), (0x5A, "KP Enter"), (0x69, "End"), (0x6B, "Left"), (0x6C, "Home"), (0x70, "Insert"),
    (0x71, "Delete"), (0x72, "Down"), (0x74, "Right"), (0x75, "Up"), (0x7A, "Page Down"), (0x7D, "Page Up"),
    (0x12, "(shift)"), (0x59, "(shift)"), (0x7C, "Print Screen"), (0x7E, "Break"), (0x34, "Play"),
    (0x15, "Previous track"), (0x4D, "Next track"), (0x3B, "Stop"), (0x23, "Mute"), (0x32, "Volume up"),
    (0x21, "Volume down"), (0x37, "Power"), (0x3F, "Sleep"), (0x5E, "Wake"),
];
const PAUSE: [u8; 8] = [0xE1, 0x14, 0x77, 0xE1, 0xF0, 0x14, 0xF0, 0x77];
#[rustfmt::skip]
const COMMANDS: [(u8, &str); 16] = [
    (0xFF, "reset"), (0xFE, "resend"), (0xF6, "set defaults"), (0xF5, "disable"), (0xF4, "enable"),
    (0xF3, "set rate"), (0xF2, "identify"), (0xF0, "scan code set"), (0xEE, "echo"), (0xED, "set LEDs"),
    (0xEB, "read data"), (0xEA, "stream mode"), (0xE9, "status request"), (0xE8, "set resolution"),
    (0xE7, "scaling 2:1"), (0xE6, "scaling 1:1"),
];
#[rustfmt::skip]
const REPLIES: [(u8, &str); 4] = [
    (0xFA, "ACK"), (0xFE, "resend"), (0xFC, "error"), (0xEE, "echo"),
];

fn named(table: &[(u8, &'static str)], v: u8) -> Option<&'static str> {
    table.iter().find(|x| x.0 == v).map(|x| x.1)
}

/// What goes with a command, as it is said; None: the command takes nothing.
fn argument(command: u8, v: u8) -> Option<String> {
    Some(match command {
        0xED => {
            let on = [(1, "Num"), (2, "Caps"), (0, "Scroll")];
            let on: Vec<&str> = on.iter().filter(|x| v >> x.0 & 1 == 1).map(|x| x.1).collect();
            format!("LEDs: {}", if on.is_empty() { "off".into() } else { on.join(", ") })
        }
        0xF0 if v == 0 => "which set?".into(),
        0xF0 => format!("set {v}"),
        0xE8 if v < 4 => format!("{} counts/mm", 1 << v),
        0xF3 => format!("rate {v}"),
        _ => return None,
    })
}

/// A keyboard's bytes as its keys: the place of each key's last byte, its words. None: no keyboard's (a code that is no
/// key's, or no key let go).
fn keys(b: &[u8]) -> Option<BTreeMap<usize, String>> {
    let (mut out, mut i, mut released) = (BTreeMap::new(), 0, false);
    while i < b.len() {
        if b[i] == 0xAA {
            out.insert(i, "self-test passed".into());
            i += 1;
            continue;
        }
        if b[i..].starts_with(&PAUSE) {
            out.insert(i + 7, "Pause".into());
            i += 8;
            continue;
        }
        let extended = b[i] == 0xE0;
        let mut k = i + usize::from(extended);
        let up = b.get(k) == Some(&0xF0);
        k += usize::from(up);
        // (cut by the recording's end)
        let Some(&code) = b.get(k) else { break };
        let name = named(if extended { &KEYS_E0 } else { &KEYS }, code)?;
        out.insert(k, format!("{name}{}", if up { " released" } else { "" }));
        released |= up;
        i = k + 1;
    }
    released.then_some(out)
}

/// A mouse's bytes as its packets of three (four with a wheel): the last byte's place, its words. None: no mouse's
/// (every packet's first byte has its bit 3 set, and no movement over the most).
fn moves(b: &[u8], wheel: Option<bool>) -> Option<BTreeMap<usize, String>> {
    let sizes: &[usize] = match wheel {
        None => &[3, 4],
        Some(true) => &[4],
        Some(false) => &[3],
    };
    for &size in sizes {
        for at in 0..size {
            let of = b.get(at..).unwrap_or(&[]);
            let least = if wheel.is_none() { 3 } else { 1 } + usize::from(at > 0);
            let turns = [0, 1, 2, 3, 0xFD, 0xFE, 0xFF];
            if of.len() / size < least
                || of.iter().step_by(size).any(|x| x & 0xC8 != 0x08)
                || (size == 4 && of.iter().skip(3).step_by(4).any(|x| !turns.contains(x)))
            {
                continue;
            }
            let said = |p: &[u8]| {
                let f = p[0];
                let buttons = [(0, "left"), (1, "right"), (2, "middle")];
                let mut said: Vec<String> = (buttons.iter())
                    .filter(|x| f >> x.0 & 1 == 1)
                    .map(|x| x.1.to_string())
                    .collect();
                let x = p[1] as i32 - (f >> 4 & 1) as i32 * 256;
                let y = p[2] as i32 - (f >> 5 & 1) as i32 * 256;
                let z = p.get(3).map_or(0, |z| *z as i8 as i32);
                let moved = [("x", x), ("y", y), ("wheel", z)];
                said.extend(moved.iter().filter(|m| m.1 != 0).map(|m| format!("{} {:+}", m.0, m.1)));
                if said.is_empty() {
                    "no button".into()
                } else {
                    said.join(", ")
                }
            };
            let packets = of.chunks_exact(size).enumerate();
            return Some(packets.map(|(i, p)| (at + i * size + size - 1, said(p))).collect());
        }
    }
    None
}

/// A byte read: its first and last fall of CLK, its value, whether its checks held, whether the host sent it, and what
/// it says.
struct Byte {
    s: i64,
    e: i64,
    data: u8,
    ok: bool,
    host: bool,
    text: Option<String>,
}

/// What the device is to answer next.
#[derive(Clone, Copy, PartialEq)]
enum Wait {
    Nothing,
    Reply,
    SelfTest,
    Id,
    /// a mouse's number, after its self-test
    Mouse,
    Keyboard,
    Status(u8),
}

/// What the bytes say, as each one's `text` (the last byte of what takes several).
fn said(rows: &mut [Byte]) {
    let mut stream: Vec<usize> = vec![];
    let (mut command, mut last, mut wait) = (None, None, Wait::Nothing);
    let (mut keyboard, mut wheel) = (false, None);
    for (i, r) in rows.iter_mut().enumerate() {
        let v = r.data;
        if !r.ok {
            (command, wait) = (None, Wait::Nothing);
            continue;
        }
        if r.host {
            let words = command.and_then(|c| argument(c, v));
            command = if words.is_some() { None } else { Some(v) };
            r.text = words.or_else(|| named(&COMMANDS, v).map(String::from));
            keyboard |= command == Some(0xED);
            (last, wait) = (command, Wait::Reply);
            continue;
        }
        let was = wait;
        wait = Wait::Nothing;
        match was {
            Wait::Reply => match named(&REPLIES, v) {
                None => stream.push(i),
                Some(t) => {
                    r.text = Some(t.into());
                    if v == 0xFA {
                        wait = match last {
                            Some(0xFF) => Wait::SelfTest,
                            Some(0xF2) => Wait::Id,
                            Some(0xE9) => Wait::Status(3),
                            _ => Wait::Nothing,
                        };
                    } else {
                        command = None;
                    }
                }
            },
            Wait::SelfTest => {
                r.text = Some(match v {
                    0xAA => "self-test passed".into(),
                    0xFC => "self-test failed".into(),
                    _ => format!("{v:02x}"),
                });
                if v == 0xAA {
                    wait = Wait::Mouse;
                }
            }
            Wait::Id if v == 0xAB => (keyboard, wait) = (true, Wait::Keyboard),
            Wait::Id | Wait::Mouse => match v {
                0 | 3 | 4 => {
                    r.text = Some(if v == 0 { "mouse" } else { "mouse with a wheel" }.into());
                    wheel = Some(v != 0);
                }
                _ => stream.push(i),
            },
            Wait::Keyboard => r.text = Some("keyboard".into()),
            Wait::Status(n) if n > 1 => wait = Wait::Status(n - 1),
            Wait::Status(_) => {}
            Wait::Nothing => stream.push(i),
        }
    }
    // a mouse plugged in
    if !keyboard && stream.len() > 1 && (rows[stream[0]].data, rows[stream[1]].data) == (0xAA, 0) {
        rows[stream[0]].text = Some("self-test passed".into());
        rows[stream[1]].text = Some("mouse".into());
        stream.drain(..2);
        wheel = Some(wheel == Some(true));
    }
    let b: Vec<u8> = stream.iter().map(|&i| rows[i].data).collect();
    let words = if wheel.is_none() { keys(&b) } else { None };
    let words = words.or_else(|| if keyboard { None } else { moves(&b, wheel) });
    for (i, t) in words.unwrap_or_default() {
        rows[stream[i]].text = Some(t);
    }
}

/// A burst of 11 low pulses (fall, rise) as its byte, and how many of its checks held (of four, five with the host's).
fn frame(dat: &Channel, pulses: &[(i64, i64)]) -> (Byte, usize) {
    let value = |bits: &[u8]| bits.iter().enumerate().fold(0u8, |v, (i, b)| v | b << i);
    let odd = |bits: &[u8]| bits.iter().sum::<u8>() & 1 == 1;
    let at: Vec<u8> = pulses.iter().map(|p| dat.level_at(p.0)).collect();
    let good = [at[0] == 0, at[10] == 1, odd(&at[1..10])];
    let ok = good.iter().all(|g| *g);
    let mut b = Byte {
        s: pulses[0].0,
        e: pulses[10].0,
        data: value(&at[1..9]),
        ok,
        host: false,
        text: None,
    };
    if !ok {
        let up: Vec<u8> = pulses[..10].iter().map(|p| dat.level_at(p.1)).collect();
        if at[0] == 0 && up[9] == 1 && odd(&up[..9]) && at[10] == 0 {
            (b.data, b.ok, b.host) = (value(&up[..8]), true, true);
            return (b, 5);
        }
    }
    (b, 1 + good.iter().filter(|g| **g).count())
}

/// `least`: bursts of clocks to read the pair by.
fn read(view: &View, clk: &Channel, dat: &Channel, least: usize) -> Option<Candidate> {
    if clk.edges.len() < 22 {
        return None;
    }
    let d: Vec<f64> = clk.edges.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
    let half = median(&d);
    let hz = view.rate / (2.0 * half);
    if !(MIN_HZ..=MAX_HZ).contains(&hz) {
        return None;
    }
    let k = ((0.3 * half) as i64).max(2);
    let ce = deglitch(clk.edges, k);
    let de = deglitch(dat.edges, k);
    let dc = Channel::new(dat.name, dat.initial, &de);
    // its whole low pulses, not those of the host holding it, a burst each
    let low = &ce[usize::from(clk.initial == 0).min(ce.len())..];
    let mut bursts: Vec<Vec<(i64, i64)>> = vec![];
    for p in low.as_chunks::<2>().0 {
        let near = |b: &Vec<(i64, i64)>| (p[0] - b[b.len() - 1].1) as f64 <= 4.0 * half;
        if (p[1] - p[0]) as f64 > HELD * half {
            // (a host that takes hold in the stop bit's low, or right at its end: the byte's eleventh clock)
            if let Some(b) = bursts.last_mut().filter(|b| b.len() == 10 && near(b)) {
                b.push((p[0], p[0] + half as i64));
            }
            continue;
        }
        match bursts.last_mut() {
            Some(b) if near(b) => b.push((p[0], p[1])),
            _ => bursts.push(vec![(p[0], p[1])]),
        }
    }
    // (a byte the recording began or ended in is cut short)
    let byte = 22.0 * half;
    if bursts.len() > 1 && bursts[0].len() < 11 && (bursts[0][0].0 as f64) < byte {
        bursts.remove(0);
    }
    let ends = |b: &Vec<(i64, i64)>| b.len() < 11 && ((view.n_samples - b[0].0) as f64) < byte;
    if bursts.len() > 1 && bursts.last().is_some_and(ends) {
        bursts.pop();
    }
    let n = bursts.len();
    let (mut bytes, mut held, mut broken) = (vec![], 0usize, 0usize);
    for b in &bursts {
        // (the burst's length is a check too)
        if b.len() != 11 {
            broken += 1;
            continue;
        }
        let (f, good) = frame(&dc, b);
        held += good;
        broken += if f.ok { 0 } else { 4 - good };
        bytes.push(f);
    }
    if bytes.is_empty() || n < least {
        return None;
    }
    let fit = bytes.iter().filter(|f| f.ok).count() as f64 / n as f64;
    let degenerate = {
        let mut c = std::collections::HashMap::new();
        for f in &bytes {
            *c.entry(f.data).or_insert(0usize) += 1;
        }
        let top = c.values().max().copied().unwrap_or(0) as f64 / bytes.len() as f64;
        if bytes.len() < 4 || top <= 0.5 {
            1.0
        } else {
            (1.0 - (top - 0.5) / 0.5).max(0.05)
        }
    };
    // the evidence in bits: a burst of 11 clocks, a start, a stop and the parity, each one in two by chance
    let info = held as f64 - broken as f64;
    let score = fit * (1.0 - 0.5f64.powf(info.max(0.0) / EVIDENCE_BITS)) * (0.5 + 0.5 * degenerate);
    said(&mut bytes);
    let frames: Vec<Value> = (bytes.into_iter())
        .map(|b| {
            let mut f = Map::new();
            f.insert("s".into(), json!(b.s));
            f.insert("e".into(), json!(b.e));
            f.insert("data".into(), json!(b.data));
            f.insert("ok".into(), json!(b.ok));
            if b.host {
                f.insert("host".into(), json!(true));
            }
            if let Some(t) = b.text {
                f.insert("text".into(), json!(t));
            }
            Value::Object(f)
        })
        .collect();
    let mut params = Map::new();
    params.insert("clock_hz".into(), json!(hz));
    let mut evidence = Map::new();
    evidence.insert("frames".into(), json!(frames.len()));
    evidence.insert("bursts".into(), json!(n));
    evidence.insert("degenerate".into(), json!(degenerate));
    Some(Candidate {
        protocol: "ps2".into(),
        roles: [
            ("clk".to_string(), clk.name.to_string()),
            ("data".to_string(), dat.name.to_string()),
        ]
        .into(),
        score,
        alt: None,
        params,
        evidence,
        layers: crate::claim::raw(serde_json::to_string(&json!({ "frames": frames })).unwrap()),
    })
}

/// A clock and its data the hints give as PS/2's, one byte enough: as they are, or with their pulses of a tick out.
pub fn fixed(view: &View, clk: &Channel, dat: &Channel) -> Option<Candidate> {
    let (c, d) = (deglitch(clk.edges, 2), deglitch(dat.edges, 2));
    read(view, clk, dat, 1).or_else(|| {
        read(
            view,
            &Channel::new(clk.name, clk.initial, &c),
            &Channel::new(dat.name, dat.initial, &d),
            1,
        )
    })
}

/// The PS/2 readings of a part: a clock at rest high and a line changing less.
pub fn candidates(view: &View) -> Vec<Candidate> {
    let mut out = vec![];
    let act: Vec<&Channel> = view.channels.iter().filter(|c| c.edges.len() >= 4).collect();
    // each line as it is and with its pulses of a tick out (crosstalk, spikes: a clock's median half period and its
    // rate taken from them otherwise), each pair read on both, the better kept
    let high: Vec<bool> = act
        .iter()
        .map(|c| crate::pulse::rests_at(c, view.n_samples, 1))
        .collect();
    let quiet: Vec<Vec<i64>> = act.iter().map(|c| deglitch(c.edges, 2)).collect();
    for (i, c) in act.iter().enumerate() {
        for (j, d) in act.iter().enumerate() {
            if c.name == d.name || !high[i] {
                continue;
            }
            // (the clock the line changing more, as it is or as it settles)
            let mut best = if c.edges.len() >= d.edges.len() {
                read(view, c, d, 2)
            } else {
                None
            };
            if (quiet[i].len() != c.edges.len() || quiet[j].len() != d.edges.len()) && quiet[i].len() >= quiet[j].len()
            {
                let (qc, qd) = (
                    Channel::new(c.name, c.initial, &quiet[i]),
                    Channel::new(d.name, d.initial, &quiet[j]),
                );
                if let Some(q) = read(view, &qc, &qd, 2)
                    && best.as_ref().is_none_or(|b| q.score > b.score)
                {
                    best = Some(q);
                }
            }
            out.extend(best);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_scan_codes() {
        // 12.5 kHz at 1 MS/s: 40 ticks a half period; data set while CLK is high, read on its fall
        let codes = [0x1Cu8, 0xF0, 0x1C, 0x32, 0xF0, 0x32];
        let (mut clk, mut dat, mut t, mut ld) = (vec![], vec![], 100i64, 1u8);
        for &b in &codes {
            let mut bits = vec![0u8];
            bits.extend((0..8).map(|i| (b >> i) & 1));
            bits.push(1 - (b.count_ones() as u8 & 1));
            bits.push(1);
            for x in bits {
                if x != ld {
                    dat.push(t);
                    ld = x;
                }
                clk.push(t + 20);
                clk.push(t + 60);
                t += 80;
            }
            if ld != 1 {
                dat.push(t);
                ld = 1;
            }
            t += 2000;
        }
        let v = View::new(
            1e6,
            t + 100,
            vec![Channel::new("CLK", 1, &clk), Channel::new("DATA", 1, &dat)],
        )
        .unwrap();
        let c = candidates(&v)
            .into_iter()
            .find(|c| c.roles["clk"] == "CLK")
            .expect("a PS/2 reading");
        let lay: Value = serde_json::from_str(c.layers.get()).unwrap();
        let got: Vec<i64> = lay["frames"]
            .as_array()
            .unwrap()
            .iter()
            .map(|f| f["data"].as_i64().unwrap())
            .collect();
        assert_eq!(got, codes.iter().map(|&b| b as i64).collect::<Vec<_>>());
        assert!(c.score > 0.8, "{:?}", c.evidence);
    }
}
