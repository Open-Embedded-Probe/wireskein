//! A character display (an HD44780: 16 x 2, 20 x 4) wired by itself, on four data lines (RS, E and D4 to D7) or on
//! eight (Python's `_engine/lcdbus.py`). Each fall of E latches what the others are, and they hold while it is high.
//! Which of them is which no line tells: every order is tried (of eight, as they come in the recording or the other way
//! round), and the one whose bytes are a display's commands and text is taken.

use crate::Candidate;
use crate::lcd::{self, Latch, RS, Sent};
use crate::pulse::{candidate, evidence, obj};
use crate::view::{Channel, View};
use serde_json::json;

const PULSES: usize = 16; // of E, at least
const HELD: f64 = 0.98; // the share of them the other lines hold through
const LINES: (usize, usize) = (5, 7); // so many lines that hold, at most (more: no telling which are the display's)
/// ... of a display on eight (D7 may never move: no row but the first, no letter past ASCII's)
const EIGHT: (usize, usize) = (8, 10);
const PULSES_EIGHT: usize = 12; // of E there, at least: a byte each
/// The share of the bytes sent there that R/W asks after at once, at least (the display's busy flag).
const ASKED: f64 = 0.8;
/// Bytes that move on by so little, `STEPS_SHARE` of them: a counter's, a wave's.
const BY_STEPS: i32 = 3;
const STEPS_SHARE: (f64, f64) = (0.95, 0.7); // on four data lines and on eight
const LOOKED: usize = 200; // the latches the orders are compared on
const MAKES_SENSE: f64 = 0.85; // the bytes' marks (`mark`), at least
const CLOSE: f64 = 0.03; // another order's marks this near: which it is, is not sure
const UNSURE: f64 = 0.8; // the score's part left then
const MANY: usize = 24; // so many orders as near: the lines say too little to be a display's
const STEPS: usize = 2; // a line is put to its next level once from one fall of E to the next, twice at most
const NEW: f64 = 0.25; // the share of the bytes that are not the one before again, and that are characters, at least
const SETTING_UP: usize = 16; // (so many bytes may be commands alone)
const BOTH: f64 = 0.04; // the share of the falls each data line is high at, and low at, at least
/// So many of eight data lines are, at least (letters and digits differ in their low bits): lines that rest there while
/// a clock beside them runs are other buses'.
const MOVING: usize = 4;
/// A line is put to its level just before E rises, by about as long each time: so many times it.
const SOON: f64 = 4.0;
const COMMANDS: usize = 8; // ... or, of a setting up seen from its start, so many commands say enough
const BYTE_BITS: f64 = 3.0; // what a byte tells
/// The commands a display is usually sent (the cursor's and the drawing's apart).
const USUAL: [u8; 21] = [
    1, 2, 4, 5, 6, 7, 8, 10, 12, 13, 14, 15, 0x10, 0x14, 0x18, 0x1C, 0x20, 0x24, 0x28, 0x2C, 0x30,
];
const SETUPS_EIGHT: [u8; 4] = [0x30, 0x34, 0x38, 0x3C];
const ROLES: [&str; 5] = ["rs", "d4", "d5", "d6", "d7"];

/// Which lines are RS, D4 to D7: places in the lines that hold.
type Order = [usize; 5];

/// A command usual on four data lines, and on eight.
fn on_four(v: u8) -> bool {
    USUAL.contains(&v)
}
fn on_eight(v: u8) -> bool {
    v < 0x20 && USUAL.contains(&v) || SETUPS_EIGHT.contains(&v)
}

/// How much the bytes are what a display is sent, each 0 to 1, together.
fn mark(said: &[Sent], usual: impl Fn(u8) -> bool) -> f64 {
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
            (false, _) => usual(v) as u8 as f64,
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
            mark(&said, on_four) / (said.len() + odd).max(1) as f64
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
            // (not those while E is high, the few of a line that holds: before a controller has set its pins up)
            if (1..pulses.len()).contains(&k) && x >= pulses[k - 1][1] {
                ahead.push(pulses[k][0] - x);
                let after = if begun { x - pulses[k - 1][1] } else { i64::MAX };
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

/// Of each of `n` lines, whether it is high at some of the falls and low at some.
fn at_both(levels: &[Vec<u8>], n: usize) -> Vec<bool> {
    let all = levels.len() as f64;
    let high = |i: usize| levels.iter().filter(|l| l[i] != 0).count() as f64;
    (0..n)
        .map(|i| (BOTH * all..=(1.0 - BOTH) * all).contains(&high(i)))
        .collect()
}

/// The lines a bus of the hints names, by their roles.
type Roles = std::collections::BTreeMap<String, String>;

fn read(e: &Channel, view: &View, given: &[&Roles]) -> Option<Candidate> {
    let edges = &e.edges[(e.initial as usize).min(e.edges.len())..];
    let pulses = edges.as_chunks::<2>().0;
    if pulses.len() < PULSES_EIGHT {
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
            if lines.len() == EIGHT.1 {
                return None;
            }
            lines.push(ch.name);
            changes.push(ch.edges);
            levels.iter_mut().zip(level).for_each(|(l, x)| l.push(x));
        }
    }
    if lines.len() >= EIGHT.0 {
        return read_eight(e, pulses, &lines, &levels, &changes, given);
    }
    if lines.len() < LINES.0 || pulses.len() < PULSES {
        return None;
    }
    let place = |g: &Roles| -> Option<Order> {
        let at = |r: &&str| lines.iter().position(|l| g.get(*r).is_some_and(|n| n == l));
        ROLES.iter().map(at).collect::<Option<Vec<usize>>>()?.try_into().ok()
    };
    let mut tried: Vec<Order> = given.iter().copied().filter_map(place).collect();
    if tried.is_empty() {
        let both = at_both(&levels, lines.len());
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
    if !begun && by_steps(&levels, STEPS_SHARE.0) {
        return None;
    }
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
    let shown = said.shown();
    let (least, new) = (NEW * said.bytes as f64, said.new as f64);
    // (seen set up from its start, a display may be sent the same again and again: a text that moves)
    if !begun && (new < least || said.bytes > SETTING_UP && (shown as f64) < least) {
        return None;
    }
    let score = best.max(MAKES_SENSE) * evidence(new * BYTE_BITS) * if near > 1 { UNSURE } else { 1.0 };
    let mut roles = vec![("e", e.name)];
    roles.extend(ROLES.iter().zip(order).map(|(r, i)| (*r, lines[i])));
    Some(display(&roles, score, 4, &said, near))
}

/// The roles of a display on eight data lines: places in the lines that hold, of the data lines from D0 on (seven where
/// D7 never moves).
struct Places {
    rs: usize,
    rw: Option<usize>,
    data: Vec<(usize, usize)>,
}

impl Places {
    /// Those a hint names of `lines`.
    fn given(g: &Roles, lines: &[&str]) -> Option<Self> {
        let at = |r: &str| lines.iter().position(|l| g.get(r).is_some_and(|n| n == l));
        let data: Vec<_> = (0..8).filter_map(|k| Some((k, at(&format!("d{k}"))?))).collect();
        (g.contains_key("d0")).then_some(Self {
            rs: at("rs")?,
            rw: at("rw"),
            data,
        })
    }

    /// Every one of `n` lines: RS any of them, D0 on the others as they come in the recording or the other way round,
    /// R/W the one left where one is.
    fn all(n: usize) -> Vec<Self> {
        let mut out = vec![];
        for rs in 0..n {
            for rw in std::iter::once(None).chain((0..n).filter(|&i| i != rs).map(Some)) {
                let data: Vec<usize> = (0..n).filter(|&i| i != rs && Some(i) != rw).collect();
                if matches!(data.len(), 7 | 8) {
                    let back: Vec<usize> = data.iter().rev().copied().collect();
                    out.extend([data, back].map(|d| Self {
                        rs,
                        rw,
                        data: d.into_iter().enumerate().collect(),
                    }));
                }
            }
        }
        out
    }

    /// Whether R/W is one: high after nearly every byte sent, RS low then (D7 is so for a row's start alone).
    fn asks(&self, levels: &[Vec<u8>]) -> bool {
        let Some(rw) = self.rw else { return true };
        let after: Vec<bool> = levels
            .windows(2)
            .filter(|w| w[0][rw] == 0)
            .map(|w| w[1][rw] == 1)
            .collect();
        let low: Vec<bool> = levels.iter().filter(|l| l[rw] == 1).map(|l| l[self.rs] == 0).collect();
        let share = |v: &[bool]| v.iter().filter(|&&x| x).count() as f64 / v.len() as f64;
        !after.is_empty() && share(&after) >= ASKED && share(&low) >= HELD
    }

    /// The bytes sent: one at each fall of E, none where R/W asks for one.
    fn sent(&self, levels: &[Vec<u8>]) -> Vec<Sent> {
        (levels.iter().enumerate())
            .filter(|(_, l)| self.rw.is_none_or(|i| l[i] == 0))
            .map(|(k, l)| Sent {
                from: k,
                to: k,
                char: l[self.rs] == 1,
                value: self.data.iter().fold(0, |v, &(bit, i)| v | l[i] << bit),
            })
            .collect()
    }
}

/// Whether the lines together, the first the lowest bit or the last, go on by small steps (those that stay left out): a
/// counter's or a converter's, whose values pass through the letters in turn. Without the highest as well: another's
/// beside them.
fn by_steps(levels: &[Vec<u8>], share: f64) -> bool {
    let up = |l: &[u8]| l.iter().rfold(0i32, |v, &x| v << 1 | x as i32);
    let down = |l: &[u8]| l.iter().fold(0i32, |v, &x| v << 1 | x as i32);
    let small = |word: &dyn Fn(&[u8]) -> i32| {
        let steps = levels
            .windows(2)
            .map(|w| (word(&w[0]) - word(&w[1])).abs())
            .filter(|&d| d > 0);
        let (small, all) = steps.fold((0, 0), |(s, n), d| (s + (d <= BY_STEPS) as usize, n + 1));
        all > 0 && small as f64 >= share * all as f64
    };
    small(&up) || small(&down) || small(&|l| up(&l[..l.len() - 1])) || small(&|l| down(&l[1..]))
}

/// `read` of a display on eight data lines.
fn read_eight(
    e: &Channel,
    pulses: &[[i64; 2]],
    lines: &[&str],
    levels: &[Vec<u8>],
    changes: &[&[i64]],
    given: &[&Roles],
) -> Option<Candidate> {
    let mut places: Vec<Places> = given.iter().filter_map(|g| Places::given(g, lines)).collect();
    if places.is_empty() {
        places = Places::all(lines.len());
        let both = at_both(levels, lines.len());
        places.retain(|p| p.data.iter().filter(|d| both[d.1]).count() >= MOVING && p.asks(levels));
    }
    let looked = &levels[..levels.len().min(LOOKED)];
    let marked = |p: Places| {
        let mut said = p.sent(looked);
        said.dedup_by(|b, a| !b.char && !a.char && a.value == b.value);
        let x = mark(&said, on_eight) / said.len().max(1) as f64;
        (2 * said.len() >= PULSES_EIGHT && x >= MAKES_SENSE).then_some((x, p))
    };
    let mut marked: Vec<(f64, Places)> = places.into_iter().filter_map(marked).collect();
    // (where a line is R/W as well as a data line, R/W: a row's start before every letter is no program's way)
    if marked.iter().any(|m| m.1.rw.is_some()) {
        marked.retain(|m| m.1.rw.is_some());
    }
    let best = marked.iter().fold(0.0, |b: f64, m| b.max(m.0));
    let near = marked.iter().filter(|m| m.0 > best - CLOSE).count();
    // (as sure as each other: in the recording's order)
    let p = (marked.into_iter().filter(|m| m.0 == best).map(|m| m.1))
        .min_by_key(|p| (!p.data.is_sorted_by_key(|d| d.1), p.rs))?;
    let mine: Vec<&[i64]> = [p.rs]
        .into_iter()
        .chain(p.rw)
        .chain(p.data.iter().map(|d| d.1))
        .map(|i| changes[i])
        .collect();
    if !just_before(&mine, pulses, false) {
        return None;
    }
    let latches: Vec<Latch> = (pulses.iter())
        .map(|p| Latch {
            s: json!(p[0]),
            e: json!(p[1]),
            port: 0,
        })
        .collect();
    if by_steps(levels, STEPS_SHARE.1) {
        return None;
    }
    let said = lcd::tell(p.sent(levels), 0, &latches)?;
    let (least, new) = (NEW * said.bytes as f64, said.new as f64);
    if new < least || said.bytes > SETTING_UP && (said.shown() as f64) < least {
        return None;
    }
    let score = best * evidence(new * BYTE_BITS) * if near > 1 { UNSURE } else { 1.0 };
    let names: Vec<(String, &str)> = [("e".to_string(), e.name), ("rs".into(), lines[p.rs])]
        .into_iter()
        .chain(p.rw.map(|i| ("rw".into(), lines[i])))
        .chain(p.data.iter().map(|&(k, i)| (format!("d{k}"), lines[i])))
        .collect();
    let roles: Vec<(&str, &str)> = names.iter().map(|(r, l)| (r.as_str(), *l)).collect();
    Some(display(&roles, score, 8, &said, near))
}

/// The candidate of what is told.
fn display(roles: &[(&str, &str)], score: f64, bits: u8, said: &lcd::Told, near: usize) -> Candidate {
    candidate(
        "hd44780",
        roles,
        score,
        obj(vec![("data_bits", json!(bits))]),
        obj(vec![
            ("bytes", json!(said.bytes)),
            ("odd", json!(said.odd)),
            ("orders", json!(near)),
        ]),
        "messages",
        &said.messages,
        0,
    )
}

/// The displays of a part: each line with pulses enough as E, with the lines that hold while it is high.
pub fn candidates(view: &View, h: &crate::Hints) -> Vec<Candidate> {
    let of = |e: &str| -> Vec<&Roles> {
        let on = |b: &&crate::Setting| b.protocol == "hd44780" && b.roles.get("e").is_some_and(|l| l == e);
        h.buses.iter().filter(on).map(|b| &b.roles).collect()
    };
    (view.channels.iter())
        .filter(|c| c.edges.len() >= 2 * PULSES_EIGHT)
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
