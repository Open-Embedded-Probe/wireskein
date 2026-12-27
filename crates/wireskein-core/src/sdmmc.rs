//! SD (and MMC) in SD mode (Python's `_engine/sdmmc.py`): the CMD line read on CLK's rise. A command or a short
//! response is 48 bits: start 0, the transmission bit (1 host to card), the index (6), the argument (32), CRC7
//! (x^7 + x^3 + 1 over the 40 bits before it), end 1, MSB first. R3 (the OCR) has all 1s for index and CRC; R2 (CID /
//! CSD) is 136 bits, its CRC7 over the 120 bits of the register before it. A CRC7 of 7 bits holds by chance once in
//! 128: a reading counts only where commands are answered by the response that follows.

use crate::Candidate;
use crate::clocked::{Group, groups, keep_best};
use crate::view::View;
use serde_json::{Map, Value, json};

pub const POLY: u8 = 0x09;
pub const ANSWERED: f64 = 0.3; // commands answered, this share at least
pub const RESPONSES_ANSWERING: f64 = 0.5; // responses following a command, this share for a whole score
pub const EVIDENCE_BITS: f64 = 8.0;
pub const ALONE_COMMANDS: usize = 3; // commands with no card to answer them, this many at least
pub const R2_AFTER: [u64; 3] = [2, 9, 10];
pub const R3_AFTER: [u64; 1] = [41];

pub fn crc7(bits: &[u8]) -> u8 {
    let mut crc = 0u8;
    for &b in bits {
        let fb = ((crc >> 6) & 1) ^ b;
        crc = (crc << 1) & 0x7F;
        if fb == 1 {
            crc ^= POLY;
        }
    }
    crc
}

fn value(bits: &[u8]) -> u64 {
    bits.iter().fold(0u64, |a, &b| (a << 1) | b as u64)
}

#[derive(Debug, Clone)]
struct Frame {
    i: usize,
    n: usize,
    dir: &'static str,
    index: Option<u64>,
    item: Map<String, Value>,
}

/// The CMD line's frames, in order, not overlapping: the 48-bit ones; an R2 where the frame before it is a command it
/// answers (taking the place of chance 48-bit frames inside it); an R3 only after ACMD41.
fn frames(t: &[i64], bits: &[u8]) -> Vec<Frame> {
    let n = bits.len();
    if n < 48 {
        return vec![];
    }
    let mut out: Vec<Frame> = vec![];
    let mut taken_to = 0usize;
    for i in 0..n - 47 {
        if i < taken_to || bits[i] != 0 || bits[i + 47] != 1 {
            continue;
        }
        let got = value(&bits[i + 40..i + 47]) as u8;
        let ok48 = crc7(&bits[i..i + 40]) == got;
        let r3 = bits[i + 1] == 0 && bits[i + 2..i + 8].iter().all(|&b| b == 1) && got == 0x7F;
        if !(ok48 || r3) {
            continue;
        }
        taken_to = i + 48;
        let mut m = Map::new();
        m.insert("s".into(), json!(t[i]));
        m.insert("e".into(), json!(t[i + 47]));
        let (dir, index) = if r3 && !ok48 {
            m.insert("dir".into(), json!("R3"));
            m.insert("ocr".into(), json!(value(&bits[i + 8..i + 40])));
            ("R3", None)
        } else {
            let dir = if bits[i + 1] == 1 { "CMD" } else { "RSP" };
            let idx = value(&bits[i + 2..i + 8]);
            m.insert("dir".into(), json!(dir));
            m.insert("index".into(), json!(idx));
            m.insert("arg".into(), json!(value(&bits[i + 8..i + 40])));
            (dir, Some(idx))
        };
        m.insert("ok".into(), json!(true));
        out.push(Frame {
            i,
            n: 48,
            dir,
            index,
            item: m,
        });
    }
    if n >= 136 {
        for i in 0..n - 135 {
            if bits[i] != 0 || bits[i + 1] != 0 || bits[i + 135] != 1 || bits[i + 2..i + 8].iter().any(|&b| b != 1) {
                continue;
            }
            let reg = &bits[i + 8..i + 128];
            if reg.iter().all(|&b| b == reg[0]) {
                continue; // a register of all 1s (or 0s): an idle line's
            }
            if crc7(reg) != value(&bits[i + 128..i + 135]) as u8 {
                continue;
            }
            let prev = out.iter().filter(|f| f.i + f.n <= i).max_by_key(|f| f.i);
            if !prev.is_some_and(|p| p.dir == "CMD" && p.index.is_some_and(|x| R2_AFTER.contains(&x))) {
                continue;
            }
            out.retain(|f| f.i + f.n <= i || f.i >= i + 136);
            let mut m = Map::new();
            m.insert("s".into(), json!(t[i]));
            m.insert("e".into(), json!(t[i + 135]));
            m.insert("dir".into(), json!("R2"));
            m.insert("reg0".into(), json!(value(&bits[i + 8..i + 40])));
            m.insert("reg1".into(), json!(value(&bits[i + 40..i + 72])));
            m.insert("reg2".into(), json!(value(&bits[i + 72..i + 104])));
            m.insert("reg3".into(), json!(value(&bits[i + 104..i + 128])));
            m.insert("ok".into(), json!(true));
            out.push(Frame {
                i,
                n: 136,
                dir: "R2",
                index: None,
                item: m,
            });
        }
    }
    out.sort_by_key(|f| f.i);
    let mut keep: Vec<Frame> = vec![];
    for f in out {
        if f.dir == "R3"
            && !keep
                .last()
                .is_some_and(|p| p.dir == "CMD" && p.index.is_some_and(|x| R3_AFTER.contains(&x)))
        {
            continue;
        }
        keep.push(f);
    }
    keep
}

/// (commands answered by the frame after them, commands).
fn answered(fr: &[Frame]) -> (usize, usize) {
    let (mut ans, mut cmds) = (0, 0);
    for (i, a) in fr.iter().enumerate() {
        if a.dir != "CMD" {
            continue;
        }
        cmds += 1;
        let Some(b) = fr.get(i + 1) else { continue };
        let (as_, ae) = (a.item["s"].as_i64().unwrap(), a.item["e"].as_i64().unwrap());
        let soon = b.item["s"].as_i64().unwrap() - ae < 2 * (ae - as_).max(1);
        let same = b.dir == "R2" || b.dir == "R3" || (b.dir == "RSP" && b.index == a.index);
        ans += (soon && same) as usize;
    }
    (ans, cmds)
}

/// A host's commands with no card in the slot: CMD0 (its argument 0) and others, never a response, and CMD at its
/// pull-up's 1 all the time between them (a chance CRC's frame leaves the line's other bits to nobody).
fn nobody(fr: &[Frame], bits: &[u8]) -> bool {
    if fr.len() < ALONE_COMMANDS || fr.iter().any(|f| f.dir != "CMD") {
        return false;
    }
    let asks: std::collections::BTreeSet<_> = fr.iter().map(|f| (f.index, f.item["arg"].as_u64())).collect();
    if asks.len() < 2 || !asks.contains(&(Some(0), Some(0))) {
        return false;
    }
    let mut at = 0;
    for f in fr {
        if bits[at..f.i].contains(&0) {
            return false;
        }
        at = f.i + f.n;
    }
    !bits[at..].contains(&0)
}

/// Another line changes between the commands and in none of them: a chip select, the card on SPI.
fn selected(view: &View, fr: &[Frame], pins: [&str; 2]) -> bool {
    view.channels.iter().filter(|c| !pins.contains(&c.name)).any(|c| {
        let at = |f: &Frame, k: &str| c.edges.partition_point(|&x| x < f.item[k].as_i64().unwrap());
        let spans: Vec<(usize, usize)> = fr.iter().map(|f| (at(f, "s"), at(f, "e"))).collect();
        let between = spans.windows(2).filter(|w| w[1].0 > w[0].1).count();
        spans.iter().all(|x| x.0 == x.1) && between * 2 >= fr.len() - 1
    })
}

fn read(
    view: &View,
    g: &crate::clocked::Group,
    best: &mut std::collections::BTreeMap<Vec<(String, String)>, Candidate>,
) {
    let unit = crate::kernels::median(&g.rises.windows(2).map(|w| (w[1] - w[0]) as f64).collect::<Vec<_>>());
    for l in &g.lines {
        let bits = g.bits(l, true);
        let mut f = frames(&g.rises, &bits);
        if f.len() < 2 {
            continue;
        }
        let (ans, ncmd) = answered(&f);
        let alone = ans == 0 && nobody(&f, &bits) && !selected(view, &f, [g.clock, l.name]);
        if !alone && (ans < 1 || (ans as f64) < ANSWERED * ncmd as f64) {
            continue;
        }
        let info = 7.0 * f.len() as f64 + 6.0 * ans as f64;
        let share = if alone { 1.0 } else { ans as f64 / ncmd.max(1) as f64 };
        let mut score = (1.0 - 0.5f64.powf(info / EVIDENCE_BITS)) * (0.6 + 0.4 * share);
        if alone {
            for x in &mut f {
                x.item.insert("answered".into(), json!(false));
            }
        }
        let n_rsp = f.iter().filter(|x| x.dir != "CMD").count();
        if n_rsp >= 2 {
            score *= (ans as f64 / n_rsp as f64 / RESPONSES_ANSWERING).min(1.0);
        }
        // and a CMD line whose runs are of one length for each level is the clock divided (a counter's bit), its CRCs
        // a noise's chance on the same bits again and again (kernels::divided; Python's, rust plan notes §80)
        let dv = crate::kernels::divided(&l.edges, unit, Some(l.raw));
        score *= dv;
        let mut params = Map::new();
        params.insert("sample_edge".into(), json!("rise"));
        params.insert("clean".into(), json!(crate::clocked::CLEANS[g.how]));
        let mut evidence = Map::new();
        evidence.insert("frames".into(), json!(f.len()));
        evidence.insert("commands".into(), json!(ncmd));
        evidence.insert("answered".into(), json!(ans));
        if dv < 1.0 {
            evidence.insert("divided".into(), json!(dv));
        }
        let items: Vec<&Map<String, Value>> = f.iter().map(|x| &x.item).collect();
        let layers = crate::claim::raw(serde_json::to_string(&json!({ "frames": items })).unwrap());
        keep_best(
            best,
            Candidate {
                protocol: "sdmmc".into(),
                roles: [
                    ("clk".to_string(), g.clock.to_string()),
                    ("cmd".to_string(), l.name.to_string()),
                ]
                .into(),
                score,
                alt: None,
                params,
                evidence,
                layers,
            },
        );
    }
}

/// The SD / MMC readings of a part: each clock's data lines as CMD, read on its rises.
pub fn candidates(view: &View) -> Vec<Candidate> {
    candidates_of(&groups(view), view)
}

pub fn candidates_of(gs: &[Group], view: &View) -> Vec<Candidate> {
    let mut best = Default::default();
    for g in gs {
        read(view, g, &mut best);
    }
    best.into_values().collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::Channel;

    fn frame(dir: u8, index: u64, arg: u64) -> Vec<u8> {
        let mut b = vec![0, dir];
        b.extend((0..6).rev().map(|k| ((index >> k) & 1) as u8));
        b.extend((0..32).rev().map(|k| ((arg >> k) & 1) as u8));
        let c = crc7(&b);
        b.extend((0..7).rev().map(|k| (c >> k) & 1));
        b.push(1);
        b
    }

    #[test]
    fn reads_an_empty_slot() {
        let mut bits = vec![1u8; 10];
        for (i, a) in [(0, 0), (8, 0x1aa), (55, 0), (55, 0), (1, 0)] {
            bits.extend(frame(1, i, a));
            bits.extend([1u8; 8]);
        }
        let (clk, l, n) = crate::jtag::tests::lines_of(&[&bits]);
        let read = |extra: Option<&[i64]>| {
            let mut c = vec![Channel::new("CLK", 0, &clk), Channel::new("CMD", 1, &l[0])];
            c.extend(extra.map(|e| Channel::new("CS", 1, e)));
            candidates(&View::new(1e6, n, c).unwrap())
        };
        let c = read(None).into_iter().next().expect("an SD reading");
        let lay: Value = serde_json::from_str(c.layers.get()).unwrap();
        let f = lay["frames"].as_array().unwrap().clone();
        assert!(f.len() == 5 && f.iter().all(|f| f["answered"] == false), "{lay}");
        assert!(c.score > 0.9, "{:?}", c.evidence);
        // a select around each command: the card on SPI, no CMD line
        let cs: Vec<i64> = f
            .iter()
            .flat_map(|f| [f["s"].as_i64().unwrap() - 5, f["e"].as_i64().unwrap() + 5])
            .collect();
        assert!(read(Some(&cs)).is_empty());
    }

    #[test]
    fn reads_commands_and_responses() {
        let mut bits = vec![1u8; 10];
        for (d, i, a) in [
            (1, 8, 0x1aa),
            (0, 8, 0x1aa),
            (1, 55, 0),
            (0, 55, 0x120),
            (1, 13, 0x10000),
            (0, 13, 0x900),
        ] {
            bits.extend(frame(d, i, a));
            bits.extend([1u8; 6]);
        }
        let (clk, l, n) = crate::jtag::tests::lines_of(&[&bits]);
        let cmd: Vec<i64> = l[0].clone();
        let v = View::new(1e6, n, vec![Channel::new("CLK", 0, &clk), Channel::new("CMD", 1, &cmd)]).unwrap();
        // (the rows start at 0: the line starts high, its first change a fall)
        let c = candidates(&v).into_iter().next().expect("an SD reading");
        let lay: Value = serde_json::from_str(c.layers.get()).unwrap();
        assert_eq!(lay["frames"].as_array().unwrap().len(), 6, "{lay}");
        assert_eq!(lay["frames"][3]["arg"], json!(0x120));
        assert!(c.score > 0.8, "{:?}", c.evidence);
    }
}
