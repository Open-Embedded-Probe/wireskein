//! A character display (an HD44780: 16 x 2, 20 x 4) wired by itself, on four data lines: RS, E and D4 to D7 (Python's
//! `_engine/lcdbus.py`). Each fall of E latches what the five others are, and they hold while it is high. Which of
//! them is which no line tells: every order is tried, and the one whose bytes are a display's commands and text is
//! taken.

use crate::Candidate;
use crate::lcd::{self, Latch, RS, Sent};
use crate::pulse::{candidate, evidence, obj};
use crate::view::{Channel, View};
use serde_json::json;

const PULSES: usize = 16; // of E, at least
const HELD: f64 = 0.98; // the share of them the other lines hold through
const LINES: (usize, usize) = (5, 7); // so many lines that hold, at most (more: no telling which are the display's)
const LOOKED: usize = 200; // the latches the orders are compared on
const MAKES_SENSE: f64 = 0.85; // the bytes' marks (`mark`), at least
const CLOSE: f64 = 0.03; // another order's marks this near: which it is, is not sure
const UNSURE: f64 = 0.8; // the score's part left then
const MANY: usize = 24; // so many orders as near: the lines say too little to be a display's
const STEPS: usize = 2; // a line is put to its next level once from one fall of E to the next, twice at most
const NEW: f64 = 0.25; // the share of the bytes that are not the one before again, and that are characters, at least
const SETTING_UP: usize = 16; // (so many bytes may be commands alone)
const BOTH: f64 = 0.04; // the share of the falls each data line is high at, and low at, at least
/// A line is put to its level just before E rises, by about as long each time: so many times it.
const SOON: f64 = 4.0;
const COMMANDS: usize = 8; // ... or, of a setting up seen from its start, so many commands say enough
const BYTE_BITS: f64 = 3.0; // what a byte tells
/// The commands a display is usually sent (the cursor's and the drawing's apart).
const USUAL: [u8; 21] = [
    1, 2, 4, 5, 6, 7, 8, 10, 12, 13, 14, 15, 0x10, 0x14, 0x18, 0x1C, 0x20, 0x24, 0x28, 0x2C, 0x30,
];
const ROLES: [&str; 5] = ["rs", "d4", "d5", "d6", "d7"];

/// Which lines are RS, D4 to D7: places in the lines that hold.
type Order = [usize; 5];

/// How much the bytes are what a display is sent, each 0 to 1, together.
fn mark(said: &[Sent]) -> f64 {
    let (mut got, mut drawing) = (0.0, false);
    for x in said {
        let v = x.value;
        got += match (x.char, v) {
            (true, _) if drawing => (v < 0x20) as u8 as f64,
            (true, 0x20) => 1.0,
            (true, _) if v.is_ascii_alphanumeric() => 1.0,
            (true, 0x21..0x7E | 0xDF | 0..8) => 0.8,
            (true, _) => -0.5, // (no letter of most displays)
            (false, 0x80..) => matches!(v & 0x7F, 0..0x28 | 0x40..0x68) as u8 as f64,
            (false, 0x40..) => 0.5,
            (false, _) => USUAL.contains(&v) as u8 as f64,
        };
        if !x.char {
            drawing = (0x40..0x80).contains(&v);
        }
    }
    got
}

fn marks(ports: &[u8]) -> f64 {
    [ports, &ports[1..]]
        .map(|p| {
            let (mut said, odd) = lcd::bytes(p);
            // (a command given again says nothing more)
            said.dedup_by(|b, a| !b.char && !a.char && a.value == b.value);
            mark(&said) / (said.len() + odd).max(1) as f64
        })
        .into_iter()
        .fold(0.0, f64::max)
}

/// What is latched, where it begins with a display's setting up onto four lines, all its commands usual ones: what it
/// is then shown may be any characters (a font's whole table). The share of them one more than the one before, the
/// order the likelier for it.
fn set_up(ports: &[u8]) -> Option<f64> {
    let (said, _) = lcd::bytes(ports);
    let usual = |v: &u8| USUAL.contains(v) || matches!(v, 0x40..0xA8 | 0xC0..0xE8);
    let commands: Vec<u8> = said.iter().filter(|x| !x.char).map(|x| x.value).collect();
    let begins = said.iter().take(4).map(|x| x.value).eq([0x30, 0x30, 0x30, 0x20]);
    if commands.len() < COMMANDS || !begins || !commands.iter().all(usual) {
        return None;
    }
    let shown: Vec<u8> = said.iter().filter(|x| x.char).map(|x| x.value).collect();
    let up = shown.windows(2).filter(|w| w[1] as u16 == w[0] as u16 + 1).count();
    Some(up as f64 / shown.len().max(1) as f64)
}

/// What E latches as an expander's port has it (`lcd`): each latch's levels, of the lines that hold.
fn port(level: &[u8], o: &Order) -> u8 {
    (0..4).fold(level[o[0]] * RS, |p, k| p | level[o[1 + k]] << (4 + k))
}

/// Every order of five of `n` lines.
fn orders(n: usize) -> Vec<Order> {
    let mut out: Vec<Vec<usize>> = vec![vec![]];
    for _ in 0..5 {
        out = (out.iter())
            .flat_map(|o| {
                (0..n)
                    .filter(|i| !o.contains(i))
                    .map(|i| [&o[..], &[i]].concat())
                    .collect::<Vec<_>>()
            })
            .collect();
    }
    out.into_iter().filter_map(|o| o.try_into().ok()).collect()
}

/// Whether the lines change shortly before E rises, alike each time, however long E rests in between. Seen set up from
/// its start (`begun`), shortly after E falls as well: put back to rest there (an SPI's data changes there too).
fn just_before(lines: &[&[i64]], pulses: &[[i64; 2]], begun: bool) -> bool {
    let (mut ahead, mut near): (Vec<i64>, Vec<i64>) = (vec![], vec![]);
    for x in lines {
        let mut k = 0;
        for &x in *x {
            k += pulses[k..].partition_point(|p| p[0] < x); // (the rise after each change)
            if (1..pulses.len()).contains(&k) {
                ahead.push(pulses[k][0] - x);
                let after = if begun { (x - pulses[k - 1][1]).abs() } else { i64::MAX };
                near.push((pulses[k][0] - x).min(after));
            }
        }
    }
    if ahead.is_empty() {
        return false;
    }
    let mut wide: Vec<i64> = pulses.iter().map(|p| p[1] - p[0]).collect();
    let usual = median(&mut ahead) + median(&mut wide);
    let soon = near.iter().filter(|&&a| a as f64 <= SOON * usual).count();
    soon as f64 >= HELD * ahead.len() as f64
}

/// The middle one, or half way between the middle two.
fn median(x: &mut [i64]) -> f64 {
    x.sort_unstable();
    let m = x.len() / 2;
    if x.len() % 2 == 1 {
        x[m] as f64
    } else {
        (x[m - 1] + x[m]) as f64 / 2.0
    }
}

fn read(e: &Channel, view: &View, given: &[[&str; 5]]) -> Option<Candidate> {
    let edges = &e.edges[(e.initial as usize).min(e.edges.len())..];
    let pulses = edges.as_chunks::<2>().0;
    if pulses.len() < PULSES {
        return None;
    }
    let (mut lines, mut levels): (Vec<&str>, Vec<Vec<u8>>) = (vec![], vec![vec![]; pulses.len()]);
    let mut changes: Vec<&[i64]> = vec![];
    for ch in view.channels.iter().filter(|c| c.name != e.name && !c.edges.is_empty()) {
        // (another bus's line moves many times between two falls, or as E is high)
        let (mut at, mut held, mut calm) = (0, 0usize, 0usize);
        let level: Vec<u8> = (pulses.iter())
            .map(|p| {
                let (last, before) = (at, at + ch.edges[at..].partition_point(|&x| x <= p[0]));
                at = before + ch.edges[before..].partition_point(|&x| x <= p[1]);
                held += (at == before) as usize;
                calm += (at - last <= STEPS) as usize;
                ch.initial ^ (at & 1) as u8
            })
            .collect();
        // (what came before the first pulse is not between two)
        let first = ch.edges.partition_point(|&x| x <= pulses[0][1]);
        calm -= (first <= STEPS) as usize;
        let n = pulses.len() as f64;
        if held as f64 >= HELD * n && calm as f64 >= HELD * (n - 1.0) {
            if lines.len() == LINES.1 {
                return None;
            }
            lines.push(ch.name);
            changes.push(ch.edges);
            levels.iter_mut().zip(level).for_each(|(l, x)| l.push(x));
        }
    }
    if lines.len() < LINES.0 {
        return None;
    }
    let place = |g: &[&str; 5]| -> Option<Order> {
        let at: Option<Vec<usize>> = g.iter().map(|n| lines.iter().position(|l| l == n)).collect();
        at?.try_into().ok()
    };
    let mut tried: Vec<Order> = given.iter().filter_map(place).collect();
    if tried.is_empty() {
        let both = |i: &usize| {
            let high = levels.iter().filter(|l| l[*i] != 0).count() as f64;
            let n = levels.len() as f64;
            (BOTH * n..=(1.0 - BOTH) * n).contains(&high)
        };
        let both: Vec<bool> = (0..lines.len()).map(|i| both(&i)).collect();
        tried = orders(lines.len());
        tried.retain(|o| o[1..].iter().all(|&i| both[i]));
    }
    let looked = &levels[..levels.len().min(LOOKED)];
    let mut marked: Vec<(f64, Order)> = (tried.into_iter())
        .map(|o| (marks(&looked.iter().map(|l| port(l, &o)).collect::<Vec<_>>()), o))
        .collect();
    let highest = |m: &[(f64, Order)]| m.iter().fold(0.0, |b: f64, m| b.max(m.0));
    let mut best = highest(&marked);
    if best < MAKES_SENSE {
        let of = |o: Order| set_up(&levels.iter().map(|l| port(l, &o)).collect::<Vec<_>>()).map(|x| (x, o));
        marked = marked.into_iter().filter_map(|m| of(m.1)).collect();
        if marked.is_empty() {
            return None;
        }
        best = highest(&marked);
    }
    let near = marked.iter().filter(|m| m.0 > best - CLOSE).count();
    if near > MANY {
        return None;
    }
    // (as sure as each other: the data lines in the recording's order, as they are usually wired)
    let sure = marked.iter().filter(|m| m.0 == best).map(|m| m.1);
    let order = sure.min_by_key(|o| (!o[1..].is_sorted(), *o))?;
    let begun = set_up(&levels.iter().map(|l| port(l, &order)).collect::<Vec<_>>()).is_some();
    if !just_before(&order.map(|i| changes[i]), pulses, begun) {
        return None;
    }
    let latches: Vec<Latch> = (pulses.iter().zip(&levels))
        .map(|(p, l)| Latch {
            s: json!(p[0]),
            e: json!(p[1]),
            port: port(l, &order),
        })
        .collect();
    let said = lcd::told(&latches)?;
    let shown = |m: &serde_json::Map<String, serde_json::Value>| m.get("bytes")?.as_str().map(|b| b.len() / 2);
    let shown: usize = said.messages.iter().filter_map(shown).sum();
    let (least, new) = (NEW * said.bytes as f64, said.new as f64);
    // (seen set up from its start, a display may be sent the same again and again: a text that moves)
    if !begun && (new < least || said.bytes > SETTING_UP && (shown as f64) < least) {
        return None;
    }
    let score = best.max(MAKES_SENSE) * evidence(new * BYTE_BITS) * if near > 1 { UNSURE } else { 1.0 };
    let mut roles = vec![("e", e.name)];
    roles.extend(ROLES.iter().zip(order).map(|(r, i)| (*r, lines[i])));
    Some(candidate(
        "hd44780",
        &roles,
        score,
        obj(vec![("data_bits", json!(4))]),
        obj(vec![
            ("bytes", json!(said.bytes)),
            ("odd", json!(said.odd)),
            ("orders", json!(near)),
        ]),
        "messages",
        &said.messages,
        0,
    ))
}

/// The lines a bus of the hints gives RS, D4 to D7 (None: not all of them).
fn named(b: &crate::Setting) -> Option<[&str; 5]> {
    let l: Option<Vec<&str>> = ROLES.iter().map(|r| b.roles.get(*r).map(|l| l.as_str())).collect();
    l?.try_into().ok()
}

/// The displays of a part: each line with pulses enough as E, with the lines that hold while it is high.
pub fn candidates(view: &View, h: &crate::Hints) -> Vec<Candidate> {
    let of = |e: &str| -> Vec<[&str; 5]> {
        let on = |b: &&crate::Setting| b.protocol == "hd44780" && b.roles.get("e").is_some_and(|l| l == e);
        h.buses.iter().filter(on).filter_map(named).collect()
    };
    (view.channels.iter())
        .filter(|c| c.edges.len() >= 2 * PULSES)
        .filter_map(|e| read(e, view, &of(e.name)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A display's lines, each half of a byte put out, then E high and low: RS, E, D4 to D7.
    fn lines(said: &[(u8, u8)]) -> [Vec<i64>; 6] {
        let (mut out, mut level, mut t) = ([const { vec![] }; 6], [0u8; 6], 1000);
        let mut put = |k: usize, v: u8, t: &mut i64| {
            if level[k] != v {
                level[k] = v;
                out[k].push(*t);
            }
            *t += 4;
        };
        for &(rs, b) in said {
            for half in [b >> 4, b & 15] {
                put(0, rs, &mut t);
                (0..4).for_each(|k| put(2 + k, half >> k & 1, &mut t));
                put(1, 1, &mut t);
                put(1, 0, &mut t);
                t += 100;
            }
        }
        out
    }

    fn found(e: &[Vec<i64>; 6], names: [&str; 6]) -> Vec<Candidate> {
        let channels = names.iter().zip(e).map(|(n, e)| Channel::new(n, 0, e)).collect();
        let view = View::new(1e6, 1_000_000, channels).unwrap();
        candidates(&view, &crate::Hints::default())
    }

    #[test]
    fn a_display_s_lines_are_told_apart_by_what_they_say() {
        let mut said = vec![(0, 0x33), (0, 0x32), (0, 0x28), (0, 0x0C), (0, 0x01), (0, 0x06)];
        said.extend(b"Hello, World!".map(|b| (1, b)));
        said.push((0, 0xC0));
        said.extend(b"25.5 C".map(|b| (1, b)));
        let c = found(&lines(&said), ["A", "B", "C", "D", "E", "F"]).remove(0);
        let roles: Vec<(&str, &str)> = c.roles.iter().map(|(r, l)| (r.as_str(), l.as_str())).collect();
        assert_eq!(
            roles,
            [
                ("d4", "C"),
                ("d5", "D"),
                ("d6", "E"),
                ("d7", "F"),
                ("e", "B"),
                ("rs", "A")
            ]
        );
        assert!(c.score > 0.9, "{}", c.score);
        let lay: serde_json::Value = serde_json::from_str(c.layers.get()).unwrap();
        let text: Vec<&str> = lay["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|m| m["text"].as_str())
            .collect();
        assert_eq!(
            text[text.len() - 3..],
            ["\"Hello, World!\"", "row 2, column 1", "\"25.5 C\""]
        );
    }

    #[test]
    fn five_lines_of_a_counter_are_none() {
        let said: Vec<(u8, u8)> = (0..60u8).map(|k| (k & 1, k.wrapping_mul(37))).collect();
        assert!(found(&lines(&said), ["A", "B", "C", "D", "E", "F"]).is_empty());
    }
}
