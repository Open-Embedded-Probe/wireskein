//! A bus told by its lines' names alone. An SPI's command or two are too few for the signal to say what it is (eight
//! clocks and a line that moves are any two lines' in some recording), but whoever named its lines CLK, CS, MOSI and
//! MISO has said it - and so has who names them in a hint, `spi(clk=D0,cs=D1,miso=D2)`. A JTAG's evidence is in its instruction scans: a debugger asking the same register again and
//! again sends none, and TCK, TMS, TDI and TDO are nothing else's names. Such a reading is put beside the claims under a verdict of its own, `named`: it is no evidence,
//! and never stands where the signal says anything surely.

use crate::view::{Channel, View};
use crate::{Candidate, Claim, Hints, jtag, spi, swd};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// The verdict of a reading by its lines' names.
pub const NAMED: &str = "named";
/// A bus's lines by their roles.
type Bus = BTreeMap<&'static str, String>;

const DEBUGGED: f64 = 0.5; // the score of an SWD's reading that says a debug connector's lines are one's
const FIT: f64 = 0.9; // the share of its transfers (those not cut) that are whole bytes, at least

const CLOCKS: [&str; 5] = ["SCK", "SCLK", "CLK", "SPICLK", "SCLOCK"];
const SELECTS: [&str; 12] = [
    "CS", "NCS", "CSN", "CSB", "SS", "NSS", "SSN", "SSEL", "SEL", "CE", "SPICS", "CSX",
];
/// What the controller sends on, and what it is answered on (as the part's pins are named, too).
const SENDS: [&str; 6] = ["MOSI", "COPI", "SI", "DI", "DIN", "SPIMOSI"];
const ANSWERS: [&str; 6] = ["MISO", "CIPO", "SO", "DO", "DOUT", "SPIMISO"];
/// Data, but a part's names, or as often its controller's, the other way about.
const EITHER: [&str; 2] = ["SDI", "SDO"];
/// A shift register's (74HC595): with a line named as its latch, its clock and its data have names of their own.
const LATCHES: [&str; 5] = ["LATCH", "LAT", "RCLK", "STCP", "RCK"];
const SHIFTS: [&str; 3] = ["SRCLK", "SHCP", "SRCK"];
const SERIAL: [&str; 3] = ["DATA", "SER", "DS"];

/// What a line's name says it is, and which bus's: the first of its words `told` knows ("SPI1_SCK": clk, of "SPI1").
/// The words in `aside` say nothing of the bus.
fn role_of(name: &str, told: impl Fn(&str) -> Option<&'static str>, aside: &[&str]) -> Option<(&'static str, String)> {
    let upper = name.to_uppercase();
    let words: Vec<&str> = (upper.split(|c: char| !c.is_alphanumeric()))
        .filter(|w| !w.is_empty())
        .collect();
    let told = |w: &str| told(w.trim_end_matches(|c: char| c.is_ascii_digit()));
    let at = words.iter().position(|w| told(w).is_some())?;
    let number = words[at].trim_start_matches(|c: char| !c.is_ascii_digit());
    let rest = words.iter().enumerate().filter(|(i, _)| *i != at).map(|(_, w)| *w);
    let bus: Vec<&str> = rest
        .chain([number])
        .filter(|w| !w.is_empty() && !aside.contains(w))
        .collect();
    Some((told(words[at])?, bus.join(" ")))
}

/// The role on a bus of `protocol` that a line's name says and nothing else could be meant by (None: it says none, or
/// two): what a reading's roles are held against. A part's own names (SI, SO, SDI, SDO) are as often the controller's,
/// the other way about: none.
pub fn told(protocol: &str, name: &str) -> Option<&'static str> {
    let of: &[(&str, &'static str)] = match protocol {
        "i2c" => &[("SCL", "scl"), ("SDA", "sda")],
        "spi" => &[
            ("SCK", "clk"),
            ("SCLK", "clk"),
            ("CLK", "clk"),
            ("CS", "cs"),
            ("NCS", "cs"),
            ("CSN", "cs"),
            ("NSS", "cs"),
            ("MOSI", "mosi"),
            ("COPI", "mosi"),
            ("MISO", "miso"),
            ("CIPO", "miso"),
        ],
        "jtag" => &[("TCK", "tck"), ("TMS", "tms"), ("TDI", "tdi"), ("TDO", "tdo")],
        "swd" => &[("SWCLK", "swclk"), ("SWDIO", "swdio")],
        _ => return None,
    };
    let upper = name.to_uppercase();
    let mut said = (upper.split(|c: char| !c.is_alphanumeric()))
        .map(|w| w.trim_end_matches(|c: char| c.is_ascii_digit()))
        .filter_map(|w| of.iter().find(|x| x.0 == w).map(|x| x.1));
    let first = said.next()?;
    said.all(|r| r == first).then_some(first)
}

/// A line of an SPI by its name.
fn role(name: &str) -> Option<(&'static str, String)> {
    let told = |w: &str| {
        let has = |of: &[&str]| of.contains(&w);
        [
            (has(&CLOCKS), "clk"),
            (has(&SELECTS), "cs"),
            (has(&SENDS), "mosi"),
            (has(&ANSWERS), "miso"),
            (has(&EITHER), "data"),
        ]
        .into_iter()
        .find_map(|(is, r)| is.then_some(r))
    };
    role_of(name, told, &[])
}

/// A line of a shift register by its name, where its latch is among the lines.
fn shift_role(name: &str) -> Option<(&'static str, String)> {
    let told = |w: &str| {
        let is = |of: &[&str]| of.contains(&w);
        (is(&SHIFTS).then_some("clk")).or(is(&SERIAL).then_some("data"))
    };
    role_of(name, told, &[])
}

/// A line of a JTAG by its name; "TMS/SWDIO" and the like name both uses of a debug connector's pin.
fn jtag_role(name: &str) -> Option<(&'static str, String)> {
    let told = |w: &str| {
        ["tck", "tms", "tdi", "tdo"]
            .into_iter()
            .find(|r| w.eq_ignore_ascii_case(r))
    };
    role_of(name, told, &["JTAG", "SWD", "SWDIO", "SWCLK", "SWO"])
}

/// The JTAGs the names tell: role -> line, each with one TCK, one TMS, and TDI or TDO.
fn jtags(channels: &[&Channel]) -> Vec<BTreeMap<&'static str, String>> {
    let mut of: BTreeMap<String, Vec<(&'static str, String)>> = BTreeMap::new();
    for ch in channels {
        if let Some((r, bus)) = jtag_role(ch.name) {
            of.entry(bus).or_default().push((r, ch.name.to_string()));
        }
    }
    (of.into_values())
        .filter_map(|ls| {
            let n = ls.len();
            let bus: BTreeMap<_, _> = ls.into_iter().collect();
            let has = |r| bus.contains_key(r);
            (bus.len() == n && n >= 3 && has("tck") && has("tms")).then_some(bus)
        })
        .collect()
}

/// The buses the names tell: role -> line, each with one clock and a data line, a select where one is named.
fn buses(channels: &[&Channel]) -> Vec<BTreeMap<&'static str, String>> {
    let mut of: BTreeMap<String, Vec<(&'static str, &str)>> = BTreeMap::new();
    let latch = |n: &str| role_of(n, |w| LATCHES.contains(&w).then_some("latch"), &[]).is_some();
    let latched = channels.iter().any(|c| latch(c.name));
    for ch in channels {
        if let Some((r, bus)) = role(ch.name).or_else(|| shift_role(ch.name).filter(|_| latched)) {
            of.entry(bus).or_default().push((r, ch.name));
        }
    }
    // (a lone select with a number of its own, CS0 beside SCK and MOSI: the lone clock's)
    let has = |ls: &[(&str, &str)], r: &str| ls.iter().any(|l| l.0 == r);
    let clocked: Vec<String> = (of.iter())
        .filter(|(_, ls)| has(ls, "clk"))
        .map(|(b, _)| b.clone())
        .collect();
    let selects: Vec<String> = (of.iter())
        .filter(|(_, ls)| ls.len() == 1 && has(ls, "cs"))
        .map(|(b, _)| b.clone())
        .collect();
    if let ([clk], [cs]) = (clocked.as_slice(), selects.as_slice())
        && !has(&of[clk], "cs")
        && let Some(line) = of.remove(cs)
    {
        of.entry(clk.clone()).or_default().extend(line);
    }
    (of.into_values())
        .filter(|ls| {
            let n = |r: &str| ls.iter().filter(|l| l.0 == r).count();
            let each = [n("mosi"), n("miso"), n("data")];
            n("clk") == 1
                && n("cs") <= 1
                && each[0] <= 1
                && each[1] <= 1
                && (1..=2).contains(&each.iter().sum::<usize>())
        })
        .map(|ls| {
            // (which is which told of both, or of none)
            let told = !ls.iter().any(|l| l.0 == "data");
            let mut numbers = ["data0", "data1"].into_iter();
            ls.into_iter()
                .filter_map(|(r, l)| {
                    let r = if told || matches!(r, "clk" | "cs") {
                        r
                    } else {
                        numbers.next()?
                    };
                    Some((r, l.to_string()))
                })
                .collect()
        })
        .collect()
}

/// The buses of `protocol` the hints name with each line's role: a clock and a data line at least of an SPI, and of a
/// JTAG its TMS too. (Line by line under `pins`: one bus, so where a role is said of two lines, none.)
fn given(h: &Hints, protocol: &str) -> Vec<BTreeMap<&'static str, String>> {
    let roles: &[&'static str] = match protocol {
        "jtag" => &["tck", "tms", "tdi", "tdo"],
        _ => &["clk", "cs", "mosi", "miso", "data", "data0", "data1", "data2", "data3"],
    };
    let said: Vec<(&str, &str)> = (h.pins.iter())
        .filter(|(_, p)| p.protocol.as_deref() == Some(protocol))
        .filter_map(|(l, p)| Some((p.role.as_deref()?, l.as_str())))
        .collect();
    let mut pins: BTreeMap<&str, &str> = said.iter().copied().collect();
    if pins.len() < said.len() {
        pins.clear();
    }
    let of = (h.buses.iter()).filter(|b| b.protocol == protocol);
    let of = of.map(|b| b.roles.iter().map(|(r, l)| (r.as_str(), l.as_str())).collect());
    of.chain([pins])
        .filter_map(|bus: BTreeMap<&str, &str>| {
            let known = |(r, l): (&&str, &&str)| Some((*roles.iter().find(|x| *x == r)?, l.to_string()));
            let bus: BTreeMap<&'static str, String> = bus.iter().map(known).collect::<Option<_>>()?;
            let has = |r| bus.contains_key(r);
            let whole = match protocol {
                "jtag" => has("tck") && has("tms") && (has("tdi") || has("tdo")),
                _ => has("clk") && bus.keys().any(|r| !matches!(*r, "clk" | "cs")),
            };
            whole.then_some(bus)
        })
        .collect()
}

/// The buses the hints name line by line and those the lines' names tell (`names: false` in the hints: none of these),
/// on lines no claim is sure of, in place of what is not sure on them. What a hint says of a line goes before its name.
pub fn add(view: &View, hints: &Value, claims: &mut Vec<Claim>) {
    let h = Hints::from_json(hints);
    let (mut jtags_of, mut buses_of) = (given(&h, "jtag"), given(&h, "spi"));
    if hints["names"] != false {
        let lines: Vec<&Channel> = (view.channels.iter()).filter(|c| !h.exclude.contains(c.name)).collect();
        // (a bus of the hints that says of some of its lines what their names say is no other)
        let free = |protocol: &str, bus: &Bus| {
            (h.buses.iter()).all(|b| {
                let same = |(r, l): (&String, &String)| b.protocol == protocol && bus.get(r.as_str()) == Some(l);
                b.roles.iter().all(same) || !b.roles.values().any(|l| bus.values().any(|x| x == l))
            })
        };
        let (j, s) = (jtags(&lines), buses(&lines));
        let j = j.into_iter().filter(|b| free("jtag", b) && !jtags_of.contains(b));
        let j: Vec<Bus> = j.collect();
        jtags_of.extend(j);
        let s = s.into_iter().filter(|b| free("spi", b) && !buses_of.contains(b));
        let s: Vec<Bus> = s.collect();
        buses_of.extend(s);
    }
    for bus in jtags_of {
        let of = |r: &str| bus.get(r).map(|l| l.as_str());
        put(claims, &h, &bus, || {
            jtag::fixed(view, &bus["tck"], &bus["tms"], of("tdi"), of("tdo"))
                .filter(|_| !debugged(view, &bus["tck"], &bus["tms"]))
        });
    }
    for bus in buses_of {
        put(claims, &h, &bus, || spi_of(view, &h, &bus));
    }
}

/// Whether two lines read as an SWD's: a debug connector's TCK and TMS are its SWCLK and SWDIO.
fn debugged(view: &View, tck: &str, tms: &str) -> bool {
    let lines = view.channels.iter().filter(|c| [tck, tms].contains(&c.name)).cloned();
    let two = View::new(view.rate, view.n_samples, lines.collect());
    two.is_ok_and(|v| (swd::candidates(&v).iter()).any(|c| c.score >= DEBUGGED && c.roles["swclk"] == tck))
}

/// A reading of a bus's lines put among the claims, where none is sure on them. (Two targets of one clock, each with a
/// select of its own, are two buses of the hints: neither goes for the other.)
fn put(claims: &mut Vec<Claim>, h: &Hints, bus: &BTreeMap<&'static str, String>, read: impl Fn() -> Option<Candidate>) {
    let lines: BTreeSet<&String> = bus.values().collect();
    let on = |c: &Claim| c.roles.values().any(|l| lines.contains(l));
    let sure = |c: &Claim| matches!(c.verdict.as_str(), "confirmed" | "likely");
    if claims.iter().any(|c| on(c) && sure(c)) {
        return;
    }
    let Some(mut c) = read().filter(|c| h.allows(c)) else {
        return;
    };
    h.order_bits(&mut c);
    claims.retain(|c| !on(c) || c.verdict == NAMED);
    claims.push(Claim {
        protocol: c.protocol,
        roles: c.roles,
        verdict: NAMED.into(),
        score: (c.score * 1e4).round() / 1e4,
        margin: 0.0,
        params: c.params,
        evidence: c.evidence,
        layers: c.layers,
        total: c.score,
        rival: false,
        bus: None,
    });
}

/// An SPI's reading on the lines named for it.
fn spi_of(view: &View, h: &Hints, bus: &BTreeMap<&'static str, String>) -> Option<Candidate> {
    let data: Vec<(&str, &str)> = (bus.iter())
        .filter(|(r, _)| !matches!(**r, "clk" | "cs"))
        .map(|(r, l)| (*r, l.as_str()))
        .collect();
    let ls: Vec<&str> = data.iter().map(|d| d.1).collect();
    let cs = bus.get("cs").map(|l| l.as_str());
    // (the select's settings before the clock's: another target's may be on it too)
    let given = h.spi_given();
    let of = |l: &str| given.get(l).copied().unwrap_or_default();
    let (own, clock) = (cs.map(of).unwrap_or_default(), of(&bus["clk"]));
    let g = spi::Given {
        rise: own.rise.or(clock.rise),
        cs_active: own.cs_active.or(clock.cs_active),
        word_bits: own.word_bits.or(clock.word_bits),
        ..clock
    };
    let any = |cs, g| spi::fixed(view, &bus["clk"], cs, &ls, g);
    let read = |cs, g| any(cs, g).filter(whole);
    // (another bus may clock more while the select is off: at the low level then, and at the high one where the low one
    // holds no transfer at all)
    let at = |level| {
        let g = spi::Given {
            cs_active: Some(level),
            ..g
        };
        any(cs, g).filter(|_| cs.is_some())
    };
    let either = || {
        let low = at(0).filter(|c| count(c, "frames_whole") > 0.0);
        low.or_else(|| at(1)).filter(|c| g.cs_active.is_none() && whole(c))
    };
    // (a select that never moves, or one another way about: the bursts then)
    let mut c = read(cs, g).or_else(either).or_else(|| cs.and_then(|_| read(None, g)))?;
    c.roles.retain(|r, _| !r.starts_with("data"));
    c.roles.extend(data.iter().map(|(r, l)| (r.to_string(), l.to_string())));
    c.evidence.remove("reading_only");
    Some(c)
}

/// "mosi" or "miso" where a line's name says it is.
pub(crate) fn direction(line: &str) -> Option<&'static str> {
    role(line).map(|r| r.0).filter(|r| matches!(*r, "mosi" | "miso"))
}

/// The data lines of the SPI claims whose signal does not tell which is which (`params.direction` "unknown"), by their
/// names: MOSI, MISO and the like (`params.direction` "names").
pub fn directions(claims: &mut [Claim]) {
    for c in claims {
        if c.protocol != "spi" || c.params.get("direction").is_none_or(|d| d != "unknown") {
            continue;
        }
        let data: Vec<(String, String)> = (c.roles.iter())
            .filter(|(r, _)| r.starts_with("data"))
            .map(|(r, l)| (r.clone(), l.clone()))
            .collect();
        let says = direction;
        let other = |r: &str| if r == "mosi" { "miso" } else { "mosi" };
        let of: Vec<Option<&str>> = data.iter().map(|(_, l)| says(l)).collect();
        // (one named tells the other)
        let roles = match of.as_slice() {
            [Some(r)] => vec![*r],
            [Some(r), None] => vec![*r, other(r)],
            [None, Some(r)] => vec![other(r), *r],
            [Some(a), Some(b)] if a != b => vec![*a, *b],
            _ => continue,
        };
        for ((number, line), r) in data.into_iter().zip(roles) {
            c.roles.remove(&number);
            c.roles.insert(r.into(), line);
        }
        c.params.insert("direction".into(), "names".into());
    }
}

/// Whether a reading's transfers are whole bytes: another bus named alike has none.
fn whole(c: &Candidate) -> bool {
    let fit = count(c, "frames_fit");
    fit >= 1.0 && fit >= FIT * count(c, "frames_whole")
}

fn count(c: &Candidate, k: &str) -> f64 {
    c.evidence.get(k).and_then(|v| v.as_u64()).unwrap_or(0) as f64
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Channel;

    #[test]
    fn what_a_name_says() {
        let of = role;
        for (n, r, bus) in [
            ("CLK", "clk", ""),
            ("CS#", "cs", ""),
            ("/CS", "cs", ""),
            ("SPI1_SCK", "clk", "SPI1"),
            ("SPI1.MISO", "miso", "SPI1"),
            ("mosi", "mosi", ""),
            ("SCK2", "clk", "2"),
            ("flash DI", "mosi", "FLASH"),
            ("SDO", "data", ""),
        ] {
            assert_eq!(of(n), Some((r, bus.to_string())), "{n}");
        }
        for n in ["D0", "TX", "SCL", "SDA", "TCK", "CLOCKWISE", "CSI", ""] {
            assert_eq!(of(n), None, "{n}");
        }
    }

    /// One byte in mode 0: too little to say what it is, but for the names; the status register's of a flash.
    #[test]
    fn a_byte_or_two_are_read_by_the_names() {
        let clk: Vec<i64> = (0..32).map(|k| 1000 + 100 * k).collect();
        // 05 00 on one line, xx 03 on the other
        let (cs, mosi, miso) = (vec![900, 4300], vec![1910, 2110, 2310, 2510], vec![3710]);
        let view = |names: [&'static str; 4]| {
            View::new(
                1e6,
                5000,
                vec![
                    Channel::new(names[0], 1, &cs),
                    Channel::new(names[1], 0, &clk),
                    Channel::new(names[2], 0, &mosi),
                    Channel::new(names[3], 0, &miso),
                ],
            )
            .unwrap()
        };
        let named = |names, hints: Value| -> Vec<Claim> {
            let mut c = crate::analyze(&view(names), &hints);
            c.retain(|c| c.verdict == NAMED);
            c
        };
        let c = named(["CS#", "CLK", "MOSI", "MISO"], Value::Null);
        assert_eq!(c.len(), 1);
        let roles: Vec<(&str, &str)> = c[0].roles.iter().map(|(r, l)| (r.as_str(), l.as_str())).collect();
        assert_eq!(
            roles,
            [("clk", "CLK"), ("cs", "CS#"), ("miso", "MISO"), ("mosi", "MOSI")]
        );
        let layers: Value = serde_json::from_str(c[0].layers.get()).unwrap();
        assert_eq!(layers["transfers"][0]["MISO"], "0003", "{layers}");
        // (as the signal alone: not said)
        assert!(named(["D0", "D1", "D2", "D3"], Value::Null).is_empty());
        assert!(named(["CS#", "CLK", "MOSI", "MISO"], serde_json::json!({"names": false})).is_empty());
        assert!(
            named(
                ["CS#", "CLK", "MOSI", "MISO"],
                serde_json::json!({"protocols": ["uart"]})
            )
            .is_empty()
        );
    }

    /// The same byte or two on lines whose names say nothing, the hint saying which is which.
    #[test]
    fn a_bus_a_hint_names_line_by_line_is_read_as_it_says() {
        let clk: Vec<i64> = (0..32).map(|k| 1000 + 100 * k).collect();
        let (cs, miso) = (vec![900, 4300], vec![3710]);
        let lines = vec![
            Channel::new("D0", 1, &cs),
            Channel::new("D1", 0, &clk),
            Channel::new("D2", 0, &miso),
        ];
        let v = View::new(1e6, 5000, lines).unwrap();
        let read = |hints: Value| crate::analyze(&v, &hints);
        let bus = |p: Value| serde_json::json!({"names": false, "buses": [{"protocol": "spi", "pins": p}]});
        let c = read(bus(serde_json::json!({"clk": "D1", "cs": "D0", "miso": "D2"})));
        assert_eq!(
            (c.len(), c[0].protocol.as_str(), c[0].verdict.as_str()),
            (1, "spi", NAMED)
        );
        assert_eq!((&c[0].roles["miso"][..], &c[0].roles["cs"][..]), ("D2", "D0"));
        let pin = |r: &str| serde_json::json!({"protocol": "spi", "role": r});
        let c = read(serde_json::json!({"pins": {"D1": pin("clk"), "D0": pin("cs"), "D2": pin("miso")}}));
        assert_eq!((c.len(), c[0].verdict.as_str()), (1, NAMED));
        // (a slower bus on the same two lines while the select is off, its first clock right after the select's end)
        let mut both: Vec<i64> = (0..16).map(|k| 1000 + 4 * k).collect();
        both.extend((0..200).map(|k| 1070 + 30 * k));
        let (cs, miso) = (vec![990, 1065], vec![1021]);
        let lines = vec![
            Channel::new("D0", 1, &cs),
            Channel::new("D1", 0, &both),
            Channel::new("D2", 0, &miso),
        ];
        let shared = View::new(1e6, 9000, lines).unwrap();
        let pins = serde_json::json!({"clk": "D1", "cs": "D0", "miso": "D2"});
        let c = crate::analyze(&shared, &bus(pins));
        assert_eq!((c.len(), c[0].verdict.as_str()), (1, NAMED));
        let layers: Value = serde_json::from_str(c[0].layers.get()).unwrap();
        assert_eq!(layers["transfers"].as_array().unwrap().len(), 1, "{layers}");
        // (a clock alone, or no whole bytes on what it is said to be: none)
        assert!(
            read(bus(serde_json::json!({"clk": "D1", "cs": "D0"})))
                .iter()
                .all(|c| c.verdict != NAMED)
        );
        let c = read(bus(serde_json::json!({"clk": "D2", "miso": "D1"})));
        assert!(c.iter().all(|c| c.verdict != NAMED));
    }

    /// Bytes sent on (clock, select, data), each `cs` low for its own: 8 clocks of 100 a byte, most significant bit
    /// first, from `at`.
    fn sent(clk: &mut Vec<i64>, cs: &mut Vec<i64>, data: &mut Vec<i64>, at: i64, bytes: &[u8]) {
        cs.push(at - 60);
        let mut level = 0;
        for (i, bit) in bytes
            .iter()
            .flat_map(|b| (0..8).map(move |k| b >> (7 - k) & 1))
            .enumerate()
        {
            let t = at + 100 * i as i64;
            if bit != level {
                data.push(t - 40);
                level = bit;
            }
            clk.extend([t, t + 50]);
        }
        let end = at + 800 * bytes.len() as i64;
        if level == 1 {
            data.push(end);
        }
        cs.push(end + 10);
    }

    #[test]
    fn what_a_hint_says_of_a_bus_is_kept_to() {
        use serde_json::json;
        let (mut clk, mut a, mut b, mut data) = (vec![], vec![], vec![], vec![]);
        // (a byte to each: too little for the signal to tell the bus by itself)
        sent(&mut clk, &mut a, &mut data, 1000, &[0x05]);
        sent(&mut clk, &mut b, &mut data, 4000, &[0x9F]);
        let lines = |names: [&'static str; 4]| {
            let ch = [&clk, &a, &b, &data];
            let of = |k: usize| Channel::new(names[k], u8::from(k == 1 || k == 2), ch[k]);
            View::new(1e6, 6000, (0..4).map(of).collect()).unwrap()
        };
        let read = |names, hints: Value| -> Vec<Claim> {
            let mut c = crate::analyze(&lines(names), &hints);
            c.retain(|c| c.verdict == NAMED);
            c
        };
        let bytes = |c: &Claim, l: &str| -> Vec<String> {
            let lay: Value = serde_json::from_str(c.layers.get()).unwrap();
            let all = lay["transfers"].as_array().unwrap().iter();
            all.filter_map(|t| Some(t[l].as_str()?.to_string())).collect()
        };
        let plain = ["D0", "D1", "D2", "D3"];
        let bus = |cs: &str, params: Value| json!({"protocol": "spi", "pins": {"clk": "D0", "cs": cs, "mosi": "D3"}, "params": params});
        // two targets on a clock, each with its select
        let c = read(
            plain,
            json!({"names": false, "buses": [bus("D1", json!({})), bus("D2", json!({}))]}),
        );
        let mut selects: Vec<&str> = c.iter().map(|c| &c.roles["cs"][..]).collect();
        selects.sort_unstable();
        assert_eq!(selects, ["D1", "D2"]);
        // the order of a word's bits
        let c = read(
            plain,
            json!({"names": false, "buses": [bus("D1", json!({"bit_order": "lsb"}))]}),
        );
        assert_eq!(
            (bytes(&c[0], "D3")[0].as_str(), &c[0].params["bit_order"]),
            ("a0", &json!("lsb"))
        );
        // a line's name says nothing where a hint has said another thing of it, nor on a line left out
        let named = ["SCK", "CS", "CS_B", "MOSI"];
        assert_eq!(read(named, Value::Null).len(), 1);
        let other = json!({"buses": [{"protocol": "spi", "pins": {"clk": "SCK", "cs": "CS_B", "mosi": "MOSI"}}]});
        let c = read(named, other);
        assert_eq!((c.len(), &c[0].roles["cs"][..]), (1, "CS_B"));
        assert!(read(named, json!({"exclude_pins": ["MOSI"]})).is_empty());
        // (two lines of one role: two buses' pins, not told apart)
        let pin = |r: &str| json!({"protocol": "spi", "role": r});
        let two =
            json!({"names": false, "pins": {"D0": pin("clk"), "D1": pin("cs"), "D2": pin("cs"), "D3": pin("mosi")}});
        assert!(read(plain, two).is_empty());
    }

    /// A debugger asking one register again and again: DR scans alone, no instruction to tell a JTAG by.
    #[test]
    fn a_jtag_of_one_register_is_read_by_the_names() {
        use crate::jtag::tests::{lines_of, session};
        let one = (false, 35, 0x2_0000_0005, 0x1_8000_0001);
        let (tms, tdi, tdo) = session(&[one; 6]);
        // (from Run-Test/Idle: no reset on the way)
        let rows = [&tms[6..], &tdi[6..], &tdo[6..]];
        let (clk, l, n) = lines_of(&rows);
        let read = |names: [&'static str; 4], hints: Value| -> Vec<Claim> {
            let v = View::new(
                1e6,
                n,
                vec![
                    Channel::new(names[0], 0, &clk),
                    Channel::new(names[1], rows[0][0], &l[0]),
                    Channel::new(names[2], rows[1][0], &l[1]),
                    Channel::new(names[3], rows[2][0], &l[2]),
                ],
            )
            .unwrap();
            let mut c = crate::analyze(&v, &hints);
            c.retain(|c| c.protocol == "jtag");
            c
        };
        let c = read(["TCK/SWCLK", "TMS/SWDIO", "TDI", "TDO/SWO"], Value::Null);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].verdict, NAMED);
        assert_eq!(c[0].roles["tms"], "TMS/SWDIO");
        let lay: Value = serde_json::from_str(c[0].layers.get()).unwrap();
        let last = lay["scans"].as_array().unwrap().last().unwrap().clone();
        assert_eq!((&last["type"], &last["bits"]), (&"DR".into(), &35.into()), "{lay}");
        assert_eq!((&last["tdi"], &last["tdo"]), (&"200000005".into(), &"180000001".into()));
        assert!(read(["D0", "D1", "D2", "D3"], Value::Null).is_empty());
        // one instruction and one register: too few to tell where TMS began (idle)
        let (tms, mut tdi, tdo) = session(&[(true, 4, 0xE, 0x1), (false, 32, 0, 0x4F1F_0F0F)]);
        // (TDI put back to rest only after the instruction's scan)
        let last = tdi.iter().rposition(|b| *b == 1).unwrap();
        tdi[last + 1] = 1;
        let rows = [&tms[6..], &tdi[6..], &tdo[6..]];
        let (clk, l, n) = lines_of(&rows);
        let named = ["TCK", "TMS", "TDI", "TDO"];
        let l0 = l[0].clone();
        let l = std::iter::once(Channel::new(named[0], 0, &clk))
            .chain((0..3).map(|k| Channel::new(named[k + 1], rows[k][0], &l[k])));
        let c = crate::analyze(&View::new(1e6, n, l.collect()).unwrap(), &Value::Null);
        let lay: Value = serde_json::from_str(c[0].layers.get()).unwrap();
        assert_eq!((c.len(), &c[0].protocol[..], &c[0].verdict[..]), (1, "jtag", NAMED));
        let said = |k: usize| (lay["scans"][k]["type"].clone(), lay["scans"][k]["tdo"].clone());
        assert_eq!(said(1), ("DR".into(), "4f1f0f0f".into()), "{lay}");
        assert_eq!(said(0).0, "IR");
        assert!(read(["TCK", "TMS", "TDI", "TDO"], serde_json::json!({"names": false})).is_empty());
        // (SWD on a debug connector's lines, its TDI and TDO at rest: no JTAG)
        let rest = View::new(
            1e6,
            n,
            vec![
                Channel::new("TCK", 0, &clk),
                Channel::new("TMS", rows[0][0], &l0),
                Channel::new("TDI", 1, &[]),
                Channel::new("TDO", 1, &[]),
            ],
        );
        assert!(crate::analyze(&rest.unwrap(), &Value::Null).is_empty());
        // (named the other way about: TDI's changes are where no bits are shifted)
        assert!(read(["TCK", "TDI", "TMS", "TDO"], Value::Null).is_empty());
    }
}
