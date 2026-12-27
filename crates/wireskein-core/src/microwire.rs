//! Microwire EEPROMs (93C46 to 93C86 and those like them; Python's `_engine/microwire.py`): CS high around each
//! command, DI taken at CLK's rises, DO set after them. A command: zeros (or none), a start 1, two bits of what to do,
//! the address (6 to 11 bits), then the data (16 bits or 8): written on DI, or read on DO after a 0 of its own, word
//! after word as long as the clock goes on. How wide address and data are, the commands' lengths tell. After a write,
//! with CS high again, DO is low until the chip is done.

use crate::Candidate;
use crate::pulse::{candidate, evidence, obj};
use crate::view::{Channel, View};
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;

/// (address, data) of the 93C46, C56/C66 and C76/C86, on sixteen bits and on eight.
const WIDTHS: [(usize, usize); 6] = [(6, 16), (8, 16), (10, 16), (7, 8), (9, 8), (11, 8)];
const HEAD: usize = 3; // the start bit and the two after it
const LEAST: usize = 9; // the clocks of the shortest command
const FIT: f64 = 0.9; // the share of the commands that are one, at least
const STEADY: f64 = 0.9; // the share of DI's changes that come while CLK is low, at least
const LOOKED: usize = 200; // the commands the widths are told by
const QUIET: usize = 8; // so many bits of DI all alike after a read's address say something
const READ_BITS: f64 = 2.0; // what a read tells, and another command
const SENT_BITS: f64 = 3.0;
const QUIET_BITS: f64 = 2.0; // ... and those bits all alike, and DO's 0
const ANSWER_BITS: f64 = 1.0;

/// A command's bits from its start on, of these widths: what it does, the words with it, the clocks past them.
fn parsed(b: &[u8], a: usize, d: usize) -> Option<(&'static str, usize, usize)> {
    let left = b.len().checked_sub(HEAD + a)?;
    let op = match (b[1], b[2], b[3], b[4]) {
        (1, 0, ..) => "READ",
        (0, 1, ..) => "WRITE",
        (1, 1, ..) => "ERASE",
        (_, _, 1, 1) => "EWEN",
        (_, _, 0, 0) => "EWDS",
        (_, _, 1, 0) => "ERAL",
        _ => "WRAL",
    };
    if op == "READ" {
        // (a clock more: a host that takes DO at the rise after)
        return (left >= d && left % d <= 1).then_some((op, left / d, left % d));
    }
    let n = matches!(op, "WRITE" | "WRAL") as usize;
    (left == n * d).then_some((op, n, 0))
}

/// CS high: from its rise to its fall, the clock's rises in it (from the start bit on, of a command).
#[derive(Clone, Copy)]
struct Window {
    up: i64,
    down: i64,
    from: usize,
    to: usize,
}

/// The lines, and what CS and the clock make of them.
struct Lines<'a> {
    clk: &'a Channel<'a>,
    di: &'a Channel<'a>,
    rise: &'a [i64],
    /// DI's level at each
    level: Vec<u8>,
    windows: &'a [Window],
}

struct Reading {
    score: f64,
    widths: (usize, usize),
    commands: usize,
    odd: usize,
    /// different commands and addresses
    heads: usize,
    rows: Vec<Map<String, Value>>,
    out: Option<String>,
}

fn number(b: &[u8]) -> u32 {
    b.iter().fold(0, |v, &x| v << 1 | x as u32)
}

impl Lines<'_> {
    /// The windows that have a command, from its start bit on, and those that have none.
    fn cut(&self, of: impl Iterator<Item = Window>) -> (Vec<Window>, Vec<Window>) {
        of.map(|w| {
            let zeros = self.level[w.from..w.to].iter().take_while(|&&x| x == 0).count();
            Window {
                from: w.from + zeros,
                ..w
            }
        })
        .partition(|w| w.to - w.from >= HEAD)
    }

    /// The level a line came to after the i-th rise (before the next one, or CS's fall).
    fn after(&self, ch: &Channel, i: usize, w: &Window) -> u8 {
        ch.level_at(self.rise.get(i + 1).map_or(w.down, |&r| r.min(w.down)) - 1)
    }

    /// How many reads a line answers with a 0 after the address (all but a few, its data not all alike; 0: none).
    fn zero(&self, ch: &Channel, a: usize, d: usize, of: &[(Window, (&str, usize, usize))]) -> usize {
        let reads = of.iter().filter(|x| x.1.0 == "READ");
        let (mut good, mut all, mut told) = (0, 0, [false; 2]);
        for (w, (_, n, _)) in reads {
            let s = w.from + HEAD + a;
            all += 1;
            good += (self.after(ch, s - 1, w) == 0) as usize;
            (s..s + n * d).for_each(|k| told[self.after(ch, k, w) as usize] = true);
        }
        if told == [true; 2] && good as f64 >= FIT * all as f64 {
            good
        } else {
            0
        }
    }

    fn read(&self, others: &[&Channel]) -> Option<Reading> {
        let (looked, _) = self.cut(
            self.windows
                .iter()
                .copied()
                .filter(|w| w.to - w.from >= HEAD)
                .take(LOOKED),
        );
        if looked.len() < 2 {
            return None;
        }
        let answers: Vec<&Channel> = others.iter().copied().chain([self.di]).collect();
        // (how many fit, how many answered with a 0, the fewest words and clocks past them)
        let mut best: Option<([i64; 4], usize, usize, Option<&Channel>)> = None;
        for (a, d) in WIDTHS {
            let of: Vec<(Window, (&str, usize, usize))> = (looked.iter())
                .filter_map(|w| Some((*w, parsed(&self.level[w.from..w.to], a, d)?)))
                .collect();
            if (of.len() as f64) < FIT * looked.len() as f64 {
                continue;
            }
            let (mut n, mut out) = (0, None);
            for ch in &answers {
                let k = self.zero(ch, a, d, &of);
                if k > n {
                    (n, out) = (k, Some(*ch));
                }
            }
            let words = of.iter().filter(|x| x.1.1 > 1).count();
            let past: usize = of.iter().map(|x| x.1.2).sum();
            let key = [of.len() as i64, n as i64, -(words as i64), -(past as i64)];
            if best.as_ref().is_none_or(|b| key > b.0) {
                best = Some((key, a, d, out));
            }
        }
        let (_, a, d, out) = best?;
        self.told(a, d, out)
    }

    /// The commands of these widths, the chip's data on `out`.
    fn told(&self, a: usize, d: usize, out: Option<&Channel>) -> Option<Reading> {
        let (commands, polls) = self.cut(self.windows.iter().copied());
        let (mut rows, mut seen, mut heads) = (vec![], BTreeSet::new(), BTreeSet::new());
        let (mut info, mut odd, mut low, mut changes) = (0.0, 0, 0, 0);
        for w in &commands {
            let b = &self.level[w.from..w.to];
            let data = w.from + HEAD + a;
            let p = parsed(b, a, d);
            let said = b.get(HEAD + a..).unwrap_or(&[]);
            let of = |ch: &Channel, n: usize| -> Vec<u8> { (0..n * d).map(|k| self.after(ch, data + k, w)).collect() };
            // (a host says nothing while it reads; where one line is both, or a resistor joins them, the chip does)
            let quiet = said.windows(2).all(|x| x[0] == x[1]);
            let bits = match (p, out) {
                (Some(("READ", n, _)), Some(ch)) => of(ch, n),
                _ => said.to_vec(),
            };
            let Some((op, n, _)) = p.filter(|p| p.0 != "READ" || quiet || bits == of(self.di, p.1)) else {
                odd += 1;
                rows.push(obj(vec![
                    ("s", json!(self.rise[w.from])),
                    ("e", json!(self.rise[w.to - 1])),
                    ("ok", json!(false)),
                ]));
                continue;
            };
            let last = if op == "READ" { data - 1 } else { w.to - 1 };
            let x = self.di.edges;
            for &c in &x[x.partition_point(|&t| t <= w.up)..x.partition_point(|&t| t < self.rise[last])] {
                changes += 1;
                low += (self.clk.level_at(c) == 0) as usize;
            }
            let mut r = obj(vec![
                ("s", json!(self.rise[w.from])),
                ("e", json!(w.down)),
                ("op", json!(op)),
            ]);
            if matches!(op, "READ" | "WRITE" | "ERASE") {
                r.insert("addr".into(), json!(number(&b[HEAD..HEAD + a])));
            }
            let mut words = None;
            if n > 0 && (op != "READ" || out.is_some()) {
                let hex = |x: &[u8]| format!("{:0width$x}", number(x), width = d / 4);
                words = Some(bits[..n * d].chunks(d).map(hex).collect::<String>());
                r.insert("data".into(), json!(words));
            }
            if n > 0 {
                r.insert("words".into(), json!(n));
            }
            r.insert("ok".into(), json!(true));
            rows.push(r);
            let head = &b[..HEAD + a];
            heads.insert(head);
            if !seen.insert((head, words)) {
                continue;
            }
            info += if op == "READ" {
                let answered = out.is_some_and(|ch| self.after(ch, data - 1, w) == 0);
                READ_BITS
                    + if quiet && said.len() >= QUIET { QUIET_BITS } else { 0.0 }
                    + if answered { ANSWER_BITS } else { 0.0 }
            } else {
                SENT_BITS
            };
        }
        let fit = 1.0 - odd as f64 / commands.len() as f64;
        if seen.len() < 2 || fit < FIT || (low as f64) < STEADY * changes as f64 {
            return None;
        }
        if let Some(ch) = out {
            rows.extend(waits(&rows, &polls, ch));
            rows.sort_by_key(|r| r["s"].as_i64());
        }
        Some(Reading {
            score: fit * evidence(info),
            widths: (a, d),
            commands: commands.len(),
            odd,
            heads: heads.len(),
            rows,
            out: out.map(|ch| ch.name).filter(|n| *n != self.di.name).map(String::from),
        })
    }
}

/// The chip busy after a write: CS high again, DO low until it is done.
fn waits(rows: &[Map<String, Value>], polls: &[Window], out: &Channel) -> Vec<Map<String, Value>> {
    let mut got = vec![];
    let at = |r: &Map<String, Value>, k: &str| r[k].as_i64().unwrap_or(0);
    let writes = |r: &&Map<String, Value>| {
        let op = r.get("op").and_then(|o| o.as_str());
        op.is_some_and(|o| matches!(o, "WRITE" | "ERASE" | "ERAL" | "WRAL"))
    };
    for end in rows.iter().filter(writes).map(|r| at(r, "e")) {
        let next = rows.get(rows.partition_point(|r| at(r, "s") < end)).map(|r| at(r, "s"));
        let mut busy: Option<(i64, i64)> = None;
        for p in &polls[polls.partition_point(|p| p.up < end)..] {
            if next.is_some_and(|n| p.up > n) {
                break;
            }
            // (DO is put low a moment after CS rises)
            let k = out.edges.partition_point(|&x| x <= p.up);
            let inside = &out.edges[k..k.max(out.edges.partition_point(|&x| x < p.down))];
            let level = out.level_at(p.up);
            let Some(from) = (if level == 0 {
                Some(p.up)
            } else {
                inside.first().copied()
            }) else {
                break;
            };
            let done = inside.get((level == 1) as usize).copied();
            busy = Some((busy.map_or(from, |b| b.0), done.unwrap_or(p.down)));
            if done.is_some() {
                break;
            }
        }
        got.extend(busy.map(|(s, e)| {
            obj(vec![
                ("s", json!(s)),
                ("e", json!(e)),
                ("op", json!("BUSY")),
                ("ok", json!(true)),
            ])
        }));
    }
    got
}

/// The EEPROMs of a part: a clock with its select, high around each command, and the line that says them.
pub fn candidates(view: &View) -> Vec<Candidate> {
    let chs: Vec<&Channel> = view.channels.iter().filter(|c| c.edges.len() >= 2).collect();
    let mut found = vec![];
    for clk in chs.iter().filter(|c| c.edges.len() >= 4 * LEAST) {
        let rise: Vec<i64> = clk
            .edges
            .iter()
            .skip(clk.initial as usize)
            .step_by(2)
            .copied()
            .collect();
        for cs in chs.iter().filter(|c| c.name != clk.name && c.edges.len() >= 4) {
            let whole = cs.edges[cs.initial as usize..].as_chunks::<2>().0;
            let windows: Vec<Window> = (whole.iter())
                .map(|w| Window {
                    up: w[0],
                    down: w[1],
                    from: rise.partition_point(|&x| x < w[0]),
                    to: rise.partition_point(|&x| x < w[1]),
                })
                .collect();
            let clocks = |w: &Window| w.to - w.from;
            // (whole bytes alone: an SPI's to read)
            if windows.iter().filter(|w| clocks(w) >= LEAST).count() < 2 || windows.iter().all(|w| clocks(w) % 8 == 0) {
                continue;
            }
            let rest: Vec<&Channel> = (chs.iter().copied())
                .filter(|c| c.name != clk.name && c.name != cs.name)
                .collect();
            let mut best: Option<(Reading, &str)> = None;
            for di in &rest {
                let lines = Lines {
                    clk,
                    di,
                    rise: &rise,
                    level: levels(di, &rise),
                    windows: &windows,
                };
                let others: Vec<&Channel> = rest.iter().copied().filter(|c| c.name != di.name).collect();
                let Some(r) = lines.read(&others) else { continue };
                // (of two lines a resistor joins, the host's: the chip's 0 hides an address bit on its own)
                let key = |r: &Reading| ((r.score * 100.0).round_ties_even(), r.heads as f64, r.score);
                if best.as_ref().is_none_or(|b| key(&r) > key(&b.0)) {
                    best = Some((r, di.name));
                }
            }
            let Some((r, di)) = best else { continue };
            let mut roles = vec![("clk", clk.name), ("cs", cs.name), ("di", di)];
            roles.extend(r.out.as_deref().map(|o| ("do", o)));
            found.push(candidate(
                "microwire",
                &roles,
                r.score,
                obj(vec![
                    ("address_bits", json!(r.widths.0)),
                    ("data_bits", json!(r.widths.1)),
                ]),
                obj(vec![
                    ("commands", json!(r.commands)),
                    ("odd", json!(r.odd)),
                    ("heads", json!(r.heads)),
                ]),
                "transactions",
                &r.rows,
                0,
            ));
        }
    }
    found
}

/// A line's level at each of these ticks, which increase.
fn levels(ch: &Channel, at: &[i64]) -> Vec<u8> {
    let mut k = 0;
    at.iter()
        .map(|&t| {
            k += ch.edges[k..].iter().take_while(|&&x| x <= t).count();
            ch.initial ^ (k & 1) as u8
        })
        .collect()
}
