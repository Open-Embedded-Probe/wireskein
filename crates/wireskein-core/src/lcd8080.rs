//! A display wired on eight data lines (the 8080's bus: WR, D/C, D0 to D7, often CS; Python's `_engine/lcd8080.py`).
//! Each rise of WR takes a byte, D/C telling a command from what goes with it. Which line is D/C, and whether D0 is
//! the first of the eight in the recording or the last, no line tells: each is tried, and the one whose bytes are what
//! a display is sent (`display`) is taken.

use crate::Candidate;
use crate::devices::Match;
use crate::oled::{At, Run};
use crate::pulse::{evidence, obj};
use crate::view::{Channel, View};
use serde_json::{Map, Value, json};

const PULSES: usize = 16; // of WR, at least
const STEPS: usize = 2; // a line is put to its next level once from one rise of WR to the next, twice at most
const HELD: f64 = 0.98; // the share of them that is so of
const FEW: f64 = 1.25; // a line changes this many times for each rise of WR, at most
const LINES: (usize, usize) = (9, 10); // so many lines beside WR, at most (more: no telling which are the display's)
const LOOKED: usize = 4000; // the bytes the orders are compared on, where commands enough are among them
/// (Else all: a screen filled is three commands and its pixels, which are to be counted.)
const ENOUGH: usize = 16;
const COMMAND_BITS: f64 = 2.5; // what a known command tells
const DISPLAY_BITS: f64 = 12.0; // and what the settings given as many bytes as they take do
const COMMANDS: usize = 64; // more commands than data are a display's settings, so many at most
const AGAIN: usize = 16; // one command over and over with nothing between: so many times at most
const SERIAL: &str = "PCD8544"; // what has no such bus
const UNSURE: f64 = 0.8; // the score's part left where another order says as much
const ROLES: [&str; 9] = ["dc", "d0", "d1", "d2", "d3", "d4", "d5", "d6", "d7"];

/// Which lines are D/C, D0 to D7: places in the lines beside WR.
type Order = [usize; 9];

/// A row of what is written: whether it is what goes with a command, the first byte and past the last.
type Row = (bool, usize, usize);

/// An order and what it reads (`known`).
type Best = ((i64, i64), Order);

/// What WR takes: where each byte is, and every line's level then (a bit each).
struct Taken {
    pulses: Vec<[i64; 2]>,
    levels: Vec<u16>,
}

/// Each command by itself, the bytes that go with it together.
fn rows(taken: &Taken, dc: usize, n: usize) -> Vec<Row> {
    let mut out: Vec<Row> = vec![];
    for (k, l) in taken.levels[..n].iter().enumerate() {
        let data = l >> dc & 1 != 0;
        match out.last_mut() {
            Some(last) if data && last.0 => last.2 = k + 1,
            _ => out.push((data, k, k + 1)),
        }
    }
    out
}

fn bytes(taken: &Taken, o: &Order, n: usize) -> Vec<u8> {
    let byte = |l: &u16| (0..8).fold(0, |v, k| v | ((l >> o[1 + k] & 1) as u8) << k);
    taken.levels[..n].iter().map(byte).collect()
}

/// How many times over the same command is written, at most, with nothing between.
fn again(taken: &Taken, o: &Order, values: &[u8]) -> usize {
    let command = |i: usize| taken.levels[i] >> o[0] & 1 == 0;
    let (mut most, mut run) = (0, 0);
    for i in 0..values.len() {
        let same = i > 0 && command(i - 1) && values[i] == values[i - 1];
        run = if !command(i) {
            0
        } else if same {
            run + 1
        } else {
            1
        };
        most = most.max(run);
    }
    most
}

/// What an order's bytes tell a display, where they surely do (else: a few words again and again are some commands in
/// some order).
fn told(taken: &Taken, o: &Order, n: usize) -> Option<Match> {
    let values = bytes(taken, o, n);
    let run = |&(data, a, z): &Row| Run {
        data,
        values: &values[a..z],
        at: At::Whole {
            s: taken.pulses[a][0],
            e: taken.pulses[z - 1][1],
        },
    };
    let runs: Vec<Run> = rows(taken, o[0], n).iter().map(run).collect();
    crate::display::said(&runs).filter(|m| m.level == "identified" && m.device != SERIAL)
}

/// D/C and the eight data lines among `n` (9 or 10): the eight as they come in the recording, or the other way round.
fn orders(n: usize) -> Vec<Order> {
    let mut out = vec![];
    for dc in 0..n {
        let rest: Vec<usize> = (0..n).filter(|&i| i != dc).collect();
        // (as Python's combinations: the last left out first)
        for left in (0..rest.len()).rev().take(if n > LINES.0 { n } else { 1 }) {
            let mut of = rest.clone();
            if n > LINES.0 {
                of.remove(left);
            }
            let there = [&[dc], &of[..]].concat();
            of.reverse();
            let back = [&[dc], &of[..]].concat();
            out.extend([there, back].into_iter().filter_map(|o| Order::try_from(o).ok()));
        }
    }
    out
}

fn known(m: &Match) -> (i64, i64) {
    let of = |k: &str| m.evidence.get(k).and_then(|v| v.as_i64()).unwrap_or(0);
    (of("known_commands"), -of("unknown_commands"))
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn reading(wr: &Channel, view: &View, given: &[[&str; 9]]) -> Option<Candidate> {
    // (from its first fall on)
    let edges = &wr.edges[(1 - wr.initial as usize).min(wr.edges.len())..];
    let pulses = edges.as_chunks::<2>().0;
    let m = pulses.len();
    if m < PULSES {
        return None;
    }
    let beside = |c: &&Channel| {
        c.name != wr.name && !c.edges.is_empty() && c.edges.len() as f64 <= FEW * m as f64 + STEPS as f64
    };
    let beside: Vec<&Channel> = view.channels.iter().filter(beside).collect();
    if beside.len() < LINES.0 {
        return None;
    }
    let (mut lines, mut levels, mut select): (Vec<&str>, Vec<u16>, Option<&str>) = (vec![], vec![0; m], None);
    for ch in beside {
        let (mut at, mut calm, mut high) = (0, 0usize, 0usize);
        let level: Vec<bool> = (pulses.iter().enumerate())
            .map(|(k, p)| {
                // (a line that changes with WR's rise: after it)
                let last = at;
                at += ch.edges[at..].partition_point(|&x| x < p[1]);
                calm += (k > 0 && at - last <= STEPS) as usize;
                let v = (ch.initial as usize + at) & 1 == 1;
                high += v as usize;
                v
            })
            .collect();
        if (calm as f64) < HELD * (m - 1) as f64 {
            continue;
        }
        if high == 0 {
            select = select.or(Some(ch.name)); // (low through every byte, and not always)
        } else if high < m {
            if lines.len() == LINES.1 {
                return None;
            }
            let bit = lines.len();
            levels.iter_mut().zip(level).for_each(|(l, v)| *l |= (v as u16) << bit);
            lines.push(ch.name);
        }
    }
    if lines.len() < LINES.0 {
        return None;
    }
    let taken = Taken {
        pulses: pulses.to_vec(),
        levels,
    };
    let place = |g: &[&str; 9]| -> Option<Order> {
        let at: Option<Vec<usize>> = g.iter().map(|n| lines.iter().position(|l| l == n)).collect();
        at?.try_into().ok()
    };
    let mut tried: Vec<Order> = given.iter().filter_map(place).collect();
    if tried.is_empty() {
        tried = orders(lines.len());
    }
    let some = m.min(LOOKED);
    let (mut best, mut alike): (Option<Best>, usize) = (None, 0);
    for o in tried {
        let commands = taken.levels[..some].iter().filter(|l| *l >> o[0] & 1 == 0).count();
        let Some(got) = told(&taken, &o, if commands >= ENOUGH { some } else { m }) else {
            continue;
        };
        let key = known(&got);
        match &best {
            Some((k, _)) if key == *k => alike += 1,
            Some((k, _)) if key < *k => {}
            _ => (best, alike) = (Some((key, o)), 1),
        }
    }
    let (_, o) = best?;
    let n = taken.levels.iter().filter(|l| *l >> o[0] & 1 == 0).count();
    let values = bytes(&taken, &o, m);
    if given.is_empty() && (n > COMMANDS.max(m - n) || again(&taken, &o, &values) > AGAIN) {
        return None; // (words with a bit taken for D/C, a camera's)
    }
    let (known, unknown) = known(&told(&taken, &o, m)?);
    let share = known as f64 / (known - unknown) as f64;
    let score = share * evidence(known as f64 * COMMAND_BITS + DISPLAY_BITS) * if alike > 1 { UNSURE } else { 1.0 };
    let (mut writes, mut words) = (vec![], vec![]);
    for (data, a, z) in rows(&taken, o[0], m) {
        let what = if data { "data" } else { "command" };
        writes.push(json!({"s": pulses[a][0], "e": pulses[z - 1][1], what: hex(&values[a..z])}));
        // (each byte by itself: from WR's fall to the next one, in its row)
        for k in a..z {
            let e = if k + 1 < z { pulses[k + 1][0] - 1 } else { pulses[k][1] };
            let mut w = json!({"s": pulses[k][0], "e": e, "value": format!("{:02x}", values[k])});
            if !data {
                w["command"] = json!(true);
            }
            words.push(w);
        }
    }
    let mut roles = vec![("wr", wr.name)];
    roles.extend(ROLES.iter().zip(o).map(|(r, i)| (*r, lines[i])));
    roles.extend(select.map(|l| ("cs", l)));
    Some(Candidate {
        protocol: "lcd8080".into(),
        roles: roles.into_iter().map(|(r, l)| (r.to_string(), l.to_string())).collect(),
        score,
        alt: None,
        params: obj(vec![("data_bits", json!(8))]),
        evidence: obj(vec![
            ("bytes", json!(m)),
            ("known_commands", json!(known)),
            ("unknown_commands", json!(-unknown)),
            ("orders", json!(alike)),
        ]),
        layers: crate::claim::raw(json!({"words": words, "writes": writes}).to_string()),
    })
}

/// What is written (a reading's layers), where it works a display.
pub(crate) fn read(layers: &Map<String, Value>) -> Option<Match> {
    let of = |w: &Value| {
        let data = w.get("data").and_then(|v| v.as_str());
        let h = data.or(w.get("command").and_then(|v| v.as_str()))?;
        let b: Option<Vec<u8>> = (0..h.len() / 2)
            .map(|i| u8::from_str_radix(h.get(2 * i..2 * i + 2)?, 16).ok())
            .collect();
        Some((data.is_some(), b?, w.get("s")?.as_i64()?, w.get("e")?.as_i64()?))
    };
    let all: Option<Vec<_>> = layers.get("writes")?.as_array()?.iter().map(of).collect();
    let all = all?;
    let runs: Vec<Run> = (all.iter())
        .map(|(data, values, s, e)| Run {
            data: *data,
            values,
            at: At::Whole { s: *s, e: *e },
        })
        .collect();
    crate::display::said(&runs)
}

/// The lines a bus of the hints gives D/C, D0 to D7 (None: not all of them).
fn named(b: &crate::Setting) -> Option<[&str; 9]> {
    let l: Option<Vec<&str>> = ROLES.iter().map(|r| b.roles.get(*r).map(|l| l.as_str())).collect();
    l?.try_into().ok()
}

/// The displays of a part: each line with pulses enough as WR.
pub fn candidates(view: &View, h: &crate::Hints) -> Vec<Candidate> {
    let of = |wr: &str| -> Vec<[&str; 9]> {
        let on = |b: &&crate::Setting| b.protocol == "lcd8080" && b.roles.get("wr").is_some_and(|l| l == wr);
        h.buses.iter().filter(on).filter_map(named).collect()
    };
    (view.channels.iter())
        .filter(|c| c.edges.len() >= 2 * PULSES)
        .filter_map(|wr| reading(wr, view, &of(wr.name)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A display's lines, a byte put out as WR falls and taken as it rises: WR, D/C, D0 to D7.
    fn lines(said: &[(u8, &[u8])]) -> [Vec<i64>; 10] {
        let (mut out, mut level, mut t) = ([const { vec![] }; 10], [1u8, 1, 0, 0, 0, 0, 0, 0, 0, 0], 100);
        for (c, data) in said {
            for (k, v) in std::iter::once(c).chain(*data).enumerate() {
                let mut put = |k: usize, v: u8, t: i64| {
                    if level[k] != v {
                        level[k] = v;
                        out[k].push(t);
                    }
                };
                put(1, (k > 0) as u8, t);
                (0..8).for_each(|i| put(2 + i, v >> i & 1, t));
                put(0, 0, t);
                put(0, 1, t + 4);
                t += 8;
            }
        }
        out
    }

    fn found(e: &[Vec<i64>; 10], names: [&str; 10]) -> Vec<Candidate> {
        let first = [1, 1, 0, 0, 0, 0, 0, 0, 0, 0];
        let lines = names.iter().zip(e).zip(first);
        let channels = lines.map(|((n, e), v)| Channel::new(n, v, e)).collect();
        let view = View::new(1e6, 100_000, channels).unwrap();
        candidates(&view, &crate::Hints::default())
    }

    const AREA: [(u8, &[u8]); 3] = [
        (0x2A, &[0, 10, 0, 13]),
        (0x2B, &[0, 20, 0, 21]),
        (0x2C, &[0xF8, 0, 7, 0xE0, 0, 0x1F, 0xFF, 0xFF, 1, 2, 3, 4, 5, 6, 7, 8]),
    ];

    #[test]
    fn a_screen_filled_tells_its_lines() {
        let c = found(&lines(&AREA), ["A", "B", "C", "D", "E", "F", "G", "H", "I", "J"]).remove(0);
        assert_eq!((c.protocol.as_str(), c.roles["wr"].as_str()), ("lcd8080", "A"));
        assert_eq!(
            (c.roles["dc"].as_str(), c.roles["d0"].as_str(), c.roles["d7"].as_str()),
            ("B", "C", "J")
        );
        let lay: Map<String, Value> = serde_json::from_str(c.layers.get()).unwrap();
        assert_eq!(lay["writes"][1], json!({"s": 108, "e": 136, "data": "000a000d"}));
        let m = read(&lay).unwrap();
        assert_eq!((m.device.as_str(), m.level), ("MIPI display", "identified"));
        assert_eq!(m.messages[2]["text"], "4 x 2 pixels");
    }

    #[test]
    fn a_counter_s_lines_are_none() {
        let count: Vec<u8> = (0..200).collect();
        let said: Vec<(u8, &[u8])> = count.chunks(5).map(|c| (c[0], &c[1..])).collect();
        assert!(found(&lines(&said), ["A", "B", "C", "D", "E", "F", "G", "H", "I", "J"]).is_empty());
    }

    #[test]
    fn nine_lines_and_ten() {
        assert_eq!((orders(9).len(), orders(10).len()), (18, 180));
        assert_eq!(orders(9)[1], [0, 8, 7, 6, 5, 4, 3, 2, 1]);
    }
}
