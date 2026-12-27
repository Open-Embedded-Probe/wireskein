//! I3C at its first speed (SDR): an I2C's two lines, starts and stops, whose ninth bit is an acknowledge after an
//! address alone. After a byte written it is the byte's parity (odd), after one read it says whether more come. Every
//! transfer opens by the address 0x7E, which no I2C part has; what follows it is a command to all or to one (a CCC),
//! or a transfer of a part's own. As an I2C it reads as a bus of refused bytes. The Python engine has none.

use serde_json::{Map, Value, json};

use crate::Candidate;
use crate::modules::with;
use crate::pulse::{candidate, evidence, hex, obj, pair_views};
use crate::view::{Channel, View};

/// The address every transfer opens by.
const ALL: u8 = 0x7E;
/// Openings answered at least, ninth bits of bytes that fit at least, and the share of them that do.
const OPENED: usize = 2;
const TELLING: usize = 4;
const SHARE: f64 = 0.9;
/// ENTDAA: the parts say who they are, and are given an address each.
const GIVE: u8 = 0x07;

/// The commands by their codes (those of 0x80 and more are to one part).
const COMMANDS: [(u8, &str); 47] = [
    (0x00, "ENEC"),
    (0x01, "DISEC"),
    (0x02, "ENTAS0"),
    (0x03, "ENTAS1"),
    (0x04, "ENTAS2"),
    (0x05, "ENTAS3"),
    (0x06, "RSTDAA"),
    (0x07, "ENTDAA"),
    (0x08, "DEFTGTS"),
    (0x09, "SETMWL"),
    (0x0A, "SETMRL"),
    (0x0B, "ENTTM"),
    (0x0C, "SETBUSCON"),
    (0x12, "ENDXFER"),
    (0x20, "ENTHDR0"),
    (0x21, "ENTHDR1"),
    (0x22, "ENTHDR2"),
    (0x23, "ENTHDR3"),
    (0x28, "SETXTIME"),
    (0x29, "SETAASA"),
    (0x2A, "RSTACT"),
    (0x2B, "DEFGRPA"),
    (0x2C, "RSTGRPA"),
    (0x80, "ENEC"),
    (0x81, "DISEC"),
    (0x82, "ENTAS0"),
    (0x83, "ENTAS1"),
    (0x84, "ENTAS2"),
    (0x85, "ENTAS3"),
    (0x86, "RSTDAA"),
    (0x87, "SETDASA"),
    (0x88, "SETNEWDA"),
    (0x89, "SETMWL"),
    (0x8A, "SETMRL"),
    (0x8B, "GETMWL"),
    (0x8C, "GETMRL"),
    (0x8D, "GETPID"),
    (0x8E, "GETBCR"),
    (0x8F, "GETDCR"),
    (0x90, "GETSTATUS"),
    (0x91, "GETACCCR"),
    (0x94, "GETMXDS"),
    (0x95, "GETCAPS"),
    (0x98, "SETXTIME"),
    (0x99, "GETXTIME"),
    (0x9A, "RSTACT"),
    (0x9B, "SETGRPA"),
];

fn command(c: u8) -> String {
    let known = COMMANDS.iter().find(|x| x.0 == c);
    known.map_or_else(|| format!("command 0x{c:02x}"), |x| x.1.into())
}

/// From a start (`first`: the bus at rest before it) to the next start or a stop: its bits, one a rise of the clock.
struct Segment {
    s: i64,
    e: i64,
    first: bool,
    bits: Vec<u8>,
}

/// The segments of two lines: the data changing while the clock is high begins or ends one.
fn segments(scl: &Channel, sda: &Channel) -> Vec<Segment> {
    let marks: Vec<(i64, bool)> = sda
        .edges
        .iter()
        .filter(|&&t| scl.level_at(t) == 1 && scl.level_at(t - 1) == 1)
        .map(|&t| (t, sda.level_at(t) == 0))
        .collect();
    let rises = |a: i64, b: i64| {
        let (i, j) = (
            scl.edges.partition_point(|t| *t <= a),
            scl.edges.partition_point(|t| *t < b),
        );
        scl.edges[i..j].iter().filter(|t| scl.level_at(**t) == 1).copied()
    };
    let mut out = vec![];
    for (k, w) in marks.windows(2).enumerate() {
        let ((s, true), (e, _)) = (w[0], w[1]) else { continue };
        let bits = rises(s, e).map(|t| sda.level_at(t)).collect();
        let first = k == 0 || !marks[k - 1].1;
        out.push(Segment { s, e, first, bits });
    }
    out
}

/// What the ninth bits say, of the transfers opened by 0x7E.
#[derive(Default)]
struct Ninth {
    opened: usize,
    good: usize,
    bad: usize,
}

fn number(b: &[u8]) -> u64 {
    b.iter().fold(0, |v, x| v << 1 | u64::from(*x))
}

/// Whether the ninth bits of bytes written are their parities.
fn odd(b: &(u8, u8)) -> bool {
    (b.0.count_ones() as u8 + b.1) & 1 == 1
}

/// What a segment is: its row's kind, whether all of it holds, its bytes, its text; None: only the opening.
fn row(g: &Segment, code: &mut Option<u8>, opened: &mut bool, n: &mut Ninth) -> Option<Map<String, Value>> {
    let bytes: Vec<(u8, u8)> = g
        .bits
        .as_chunks::<9>()
        .0
        .iter()
        .map(|b| (number(&b[..8]) as u8, b[8]))
        .collect();
    let (&(head, nack), rest) = bytes.split_first()?;
    let (addr, read) = (head >> 1, head & 1 != 0);
    if g.first {
        (*code, *opened) = (None, false);
    }
    let data: Vec<u8> = rest.iter().map(|b| b.0).collect();
    let said = |kind: &str, ok: bool, data: &[u8], text: String| {
        Some(obj(vec![
            ("s", json!(g.s)),
            ("e", json!(g.e)),
            ("kind", json!(kind)),
            ("addr", json!(addr)),
            ("rw", json!(if read { "read" } else { "write" })),
            ("ok", json!(ok)),
            ("data", json!(hex(data))),
            ("text", json!(text)),
        ]))
    };
    if addr == ALL && !read {
        *opened = nack == 0;
        n.opened += usize::from(nack == 0);
        *code = data.first().copied();
        let Some(c) = *code else {
            return (nack != 0)
                .then(|| said("command", false, &[], "nobody answers".into()))
                .flatten();
        };
        let good = rest.iter().filter(|b| odd(b)).count();
        n.good += good;
        n.bad += rest.len() - good;
        let ok = good == rest.len();
        let to = if c < 0x80 { "all: " } else { "" };
        let mut text = with(format!("{to}{}", command(c)), &data[1..]);
        if !ok {
            text += ", its parity fails";
        }
        return said("command", ok, &data, text);
    }
    if addr == ALL && *code == Some(GIVE) {
        if nack != 0 {
            return said("give", true, &[], "no more parts".into());
        }
        // (who it is: 48 bits, two bytes of what it can do; then the address it is given, with its parity)
        let who = g.bits.get(9..9 + 64 + 9)?;
        let of = |a: usize, b: usize| number(&who[a..b]);
        let (to, ok) = (of(64, 71), who[64..72].iter().sum::<u8>() & 1 == 1 && who[72] == 0);
        let text = format!(
            "0x{to:02x} is given to {:012x}, BCR {:02x}, DCR {:02x}{}",
            of(0, 48),
            of(48, 56),
            of(56, 64),
            if ok { "" } else { ", refused" }
        );
        let id: Vec<u8> = who[..64].chunks(8).map(|b| number(b) as u8).collect();
        return said("give", ok, &id, text);
    }
    if nack != 0 {
        return said("transfer", false, &[], format!("0x{addr:02x} does not answer"));
    }
    // (an I2C part's on the same lines: every byte acknowledged, whatever its parity; the last read refused)
    let (last, before) = rest.split_last()?;
    let ninths_low = rest.iter().all(|b| b.1 == 0);
    let old = if read {
        last.1 == 1 && before.iter().all(|b| b.1 == 0) && !before.is_empty()
    } else {
        ninths_low && !rest.iter().all(odd)
    };
    let does = if read { "read" } else { "write" };
    if old {
        return said("i2c", true, &data, with(format!("0x{addr:02x} (I2C) {does}"), &data));
    }
    let good = if read {
        before.iter().filter(|b| b.1 == 1).count() + usize::from(last.1 == 0)
    } else {
        rest.iter().filter(|b| odd(b)).count()
    };
    if *opened {
        n.good += good;
        n.bad += rest.len() - good;
    }
    let ok = good == rest.len() || (read && good + 1 == rest.len() && last.1 == 1);
    let mut text = match *code {
        Some(c) => with(format!("{} 0x{addr:02x}", command(c)), &data),
        // (a part that begins one itself has something to say)
        None if read && g.first => with(format!("0x{addr:02x} calls"), &data),
        None => with(format!("0x{addr:02x} {does}"), &data),
    };
    if !ok && !read {
        text += ", its parity fails";
    }
    let kind = match *code {
        Some(_) => "command",
        None if read && g.first => "call",
        None => "transfer",
    };
    said(kind, ok, &data, text)
}

fn read(scl: &Channel, sda: &Channel, k: i64) -> Option<Candidate> {
    let of = segments(scl, sda);
    // (0x7E written opens most of them: looked at before anything else)
    let opens = |g: &&Segment| g.first && g.bits.len() >= 9 && number(&g.bits[..9]) == u64::from(ALL) << 2;
    if of.iter().filter(opens).count() < OPENED {
        return None;
    }
    let (mut code, mut opened, mut n) = (None, false, Ninth::default());
    let rows: Vec<_> = of
        .iter()
        .filter_map(|g| row(g, &mut code, &mut opened, &mut n))
        .collect();
    let share = n.good as f64 / (n.good + n.bad).max(1) as f64;
    if n.good < TELLING || share < SHARE {
        return None;
    }
    let ev = obj(vec![
        ("opened", json!(n.opened)),
        ("ninth_bits_ok", json!(n.good)),
        ("ninth_bits_failed", json!(n.bad)),
    ]);
    let score = share * evidence((8 * n.opened + n.good) as f64);
    let roles = [("scl", scl.name), ("sda", sda.name)];
    Some(candidate("i3c", &roles, score, Map::new(), ev, "frames", &rows, k))
}

/// The I3C buses of a part: each line that moves enough for a clock with each other line, the best of its views.
pub fn candidates(view: &View) -> Vec<Candidate> {
    let mut out = vec![];
    for a in view
        .channels
        .iter()
        .filter(|c| c.edges.len() >= 2 * 9 * (OPENED + TELLING))
    {
        for b in view.channels.iter().filter(|c| c.name != a.name && c.edges.len() >= 8) {
            let read_of = |(ea, eb, k): (Vec<i64>, Vec<i64>, i64)| {
                read(
                    &Channel::new(a.name, a.initial, &ea),
                    &Channel::new(b.name, b.initial, &eb),
                    k,
                )
            };
            let views = pair_views(a, b, view.n_samples).into_iter();
            out.extend(
                views
                    .filter_map(read_of)
                    .reduce(|x, y| if y.score > x.score { y } else { x }),
            );
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The two lines driven a bit at a time.
    struct Bus {
        t: i64,
        c: Vec<i64>,
        d: Vec<i64>,
        now: u8,
    }

    impl Bus {
        fn data(&mut self, v: u8) {
            if v != self.now {
                self.d.push(self.t);
                self.now = v;
            }
            self.t += 4;
        }
        fn clock(&mut self) {
            self.c.push(self.t);
            self.t += 4;
        }
        fn bit(&mut self, v: u8) {
            self.data(v);
            self.clock();
            self.clock();
        }
        /// A start, or one again where the clock is low.
        fn start(&mut self) {
            if self.c.len() % 2 == 1 {
                self.data(1);
                self.clock();
            }
            self.data(0);
            self.clock();
        }
        fn stop(&mut self) {
            self.data(0);
            self.clock();
            self.data(1);
            self.t += 200;
        }
        fn byte(&mut self, v: u8, ninth: u8) {
            (0..8).rev().for_each(|k| self.bit(v >> k & 1));
            self.bit(ninth);
        }
        /// Bytes written, each with its parity.
        fn write(&mut self, b: &[u8]) {
            b.iter().for_each(|v| self.byte(*v, 1 ^ (v.count_ones() & 1) as u8));
        }
    }

    fn told(b: &Bus) -> Option<Vec<String>> {
        let lines = vec![Channel::new("C", 1, &b.c), Channel::new("D", 1, &b.d)];
        let c = candidates(&View::new(100e6, b.t, lines).unwrap()).into_iter().next()?;
        assert!(c.score > crate::SPECIFIC && c.roles["scl"] == "C");
        let lay: Value = serde_json::from_str(c.layers.get()).unwrap();
        let rows = lay["frames"].as_array().unwrap();
        Some(rows.iter().map(|r| r["text"].as_str().unwrap().to_string()).collect())
    }

    fn bus() -> Bus {
        Bus {
            t: 1000,
            c: vec![],
            d: vec![],
            now: 1,
        }
    }

    #[test]
    fn commands_addresses_given_and_transfers() {
        let mut b = bus();
        b.start();
        b.byte(0xFC, 0);
        b.write(&[0x06]);
        b.stop();
        b.start();
        b.byte(0xFC, 0);
        b.write(&[0x07]);
        b.start();
        b.byte(0xFD, 0);
        for v in [0x04u8, 0x6A, 0, 0, 0, 0x0B, 0x44, 0xA0] {
            (0..8).rev().for_each(|k| b.bit(v >> k & 1));
        }
        b.byte(0x08 << 1, 0);
        b.start();
        b.byte(0xFD, 1);
        b.stop();
        for (code, d) in [(0x8E, 0x44), (0x8F, 0xA0)] {
            b.start();
            b.byte(0xFC, 0);
            b.write(&[code]);
            b.start();
            b.byte(0x11, 0);
            b.byte(d, 0);
            b.stop();
        }
        b.start();
        b.byte(0xFC, 0);
        b.start();
        b.byte(0x10, 0);
        b.write(&[0x0F]);
        b.start();
        b.byte(0x11, 0);
        b.byte(0x6C, 1);
        b.byte(0x33, 0);
        b.stop();
        // (an I2C part's, and one that calls)
        b.start();
        b.byte(0xA0, 0);
        b.byte(0x00, 0);
        b.byte(0x55, 0);
        b.stop();
        b.start();
        b.byte(0x11, 0);
        b.byte(0x02, 0);
        b.stop();
        let want = [
            "all: RSTDAA",
            "all: ENTDAA",
            "0x08 is given to 046a0000000b, BCR 44, DCR a0",
            "no more parts",
            "GETBCR",
            "GETBCR 0x08: 44",
            "GETDCR",
            "GETDCR 0x08: a0",
            "0x08 write: 0f",
            "0x08 read: 6c 33",
            "0x50 (I2C) write: 00 55",
            "0x08 calls: 02",
        ];
        assert_eq!(told(&b).unwrap(), want);
    }

    #[test]
    fn an_i2c_is_none() {
        let mut b = bus();
        for k in 0..20u8 {
            b.start();
            b.byte(0xA0, 0);
            b.byte(k, 0);
            b.byte(k * 7, 0);
            b.stop();
        }
        assert!(told(&b).is_none());
    }
}
