//! A memory on I2C (an EEPROM of the 24Cxx kind, an FRAM; Python's `_engine/eeprom.py`): a place in it, one byte or two,
//! then the bytes written there, or read after it. It is told by what is read back as written, or by its silence while it
//! writes; what a monitor's says (EDID) is read.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};

use crate::devices::{Match, Tx, be, spaced};

const SHOWN: usize = 8; // bytes written out, at most
const SAME: usize = 8; // so many bytes read as they were written, at least
const PAGE: usize = 128; // what one writing holds, at most (a larger part's page is 256: its place has three bytes)
const HEAD: [u8; 8] = [0, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0]; // an EDID's first bytes

fn hex(b: &[u8]) -> String {
    let more = if b.len() > SHOWN {
        format!(" ... ({} bytes)", b.len())
    } else {
        String::new()
    };
    spaced(&b[..b.len().min(SHOWN)]) + &more
}

/// What a monitor's first 128 bytes say: who made it, its name, the picture it likes best.
fn edid(b: &[u8]) -> Option<String> {
    let b = b.get(..128)?;
    if b[..8] != HEAD || b.iter().fold(0u8, |a, &x| a.wrapping_add(x)) != 0 {
        return None;
    }
    let n = u16::from_be_bytes([b[8], b[9]]);
    let maker: String = [10, 5, 0].iter().map(|k| (64 + (n >> k & 31) as u8) as char).collect();
    let (mut name, mut size) = (String::new(), String::new());
    for d in b[54..126].chunks(18) {
        if d[..4] == [0, 0, 0, 0xFC] {
            let said = d[5..]
                .iter()
                .take_while(|&&x| x != b'\n')
                .filter(|x| (32..127).contains(*x));
            name = said.map(|&x| x as char).collect::<String>().trim().to_string();
        } else if (d[0] != 0 || d[1] != 0) && size.is_empty() {
            let of = |low: u8, high: u8| low as u16 | (high as u16 >> 4) << 8;
            size = format!(", {} x {}", of(d[2], d[4]), of(d[5], d[7]));
        }
    }
    Some(if name.is_empty() {
        format!("monitor of {maker}{size}")
    } else {
        format!("monitor {name} ({maker}){size}")
    })
}

/// How well it reads as a memory: a monitor's, how often a place was told, how many bytes were read back.
type Score = (bool, usize, usize);

/// The transactions read as a memory's whose places are `n` bytes; None: one of them is none.
fn with(txs: &[&Tx], n: usize) -> Option<(Score, Match)> {
    let mut memory: BTreeMap<i64, u8> = BTreeMap::new();
    // (at: where it is; wrote: the last thing was a writing)
    let (mut at, mut wrote, mut monitor) = (None::<i64>, false, false);
    let (mut sets, mut same, mut polls, mut busy) = (0, 0, 0, 0);
    let mut messages: Vec<Value> = vec![];
    let place = |a: i64| format!("0x{a:0w$x}", w = 2 * n);
    for t in txs {
        let b = t.bytes.as_slice();
        if !t.ack {
            // (it does not answer while it writes)
            if wrote {
                polls += 1;
                match messages.last_mut() {
                    Some(m) if m["command"] == "BUSY" => {
                        busy += 1;
                        m["e"] = t.e.clone();
                    }
                    _ => {
                        busy = 1;
                        messages.push(json!({"s": t.s, "e": t.e, "command": "BUSY"}));
                    }
                }
                if let Some(m) = messages.last_mut() {
                    m["count"] = json!(busy);
                    m["text"] = json!(format!("busy writing, asked {busy} times"));
                }
            }
            continue;
        }
        if b.is_empty() {
            continue;
        }
        if t.read == Some(false) {
            let (to, b) = b.split_at_checked(n)?;
            let to = be(to);
            wrote = !b.is_empty();
            at = Some(to + b.len() as i64);
            if b.is_empty() {
                sets += 1;
                continue;
            }
            if b.len() > PAGE {
                return None;
            }
            memory.extend(b.iter().enumerate().map(|(k, &x)| (to + k as i64, x)));
            let (to, value) = (place(to), crate::pulse::hex(b));
            let text = format!("write at {to}: {}", hex(b));
            messages.push(json!({"s": t.s, "e": t.e, "write": to, "value": value, "text": text}));
            continue;
        }
        wrote = false;
        let value = crate::pulse::hex(b);
        let Some(from) = at else {
            let text = format!("read on: {}", hex(b));
            messages.push(json!({"s": t.s, "e": t.e, "read": "on", "value": value, "text": text}));
            continue;
        };
        let known = b
            .iter()
            .enumerate()
            .filter_map(|(k, x)| Some((memory.get(&(from + k as i64))?, x)));
        let known: Vec<(&u8, &u8)> = known.collect();
        if known.iter().any(|(a, x)| a != x) {
            return None;
        }
        if known.iter().map(|k| k.0).collect::<BTreeSet<_>>().len() > 1 {
            same += known.len();
        }
        let says = if from % 256 == 0 { edid(b) } else { None };
        monitor |= says.is_some();
        let text = format!("read at {}: {}", place(from), says.unwrap_or_else(|| hex(b)));
        messages.push(json!({"s": t.s, "e": t.e, "read": place(from), "value": value, "text": text}));
        at = Some(from + b.len() as i64);
    }
    if !(monitor || same >= SAME || polls > 0) {
        return None;
    }
    let (device, level) = if monitor {
        ("EDID", "identified")
    } else {
        ("EEPROM (24Cxx)", "consistent")
    };
    let evidence = crate::pulse::obj(vec![
        ("pointer_bytes", json!(n)),
        ("accesses", json!(messages.len())),
        ("read_back", json!(same)),
        ("busy", json!(polls)),
        ("address", json!(txs.first()?.addr)),
    ]);
    let m = Match {
        device: device.into(),
        level,
        evidence,
        messages,
    };
    Some(((monitor, sets, same), m))
}

/// What is said to one address, where it is a memory.
pub(crate) fn read(addr: i64, txs: &[Tx]) -> Option<Match> {
    let txs: Vec<&Tx> = txs.iter().filter(|t| t.addr == addr).collect();
    let mut best: Option<(Score, Match)> = None;
    for got in [1, 2].into_iter().filter_map(|n| with(&txs, n)) {
        if best.as_ref().is_none_or(|b| got.0 > b.0) {
            best = Some(got);
        }
    }
    best.map(|b| b.1)
}
