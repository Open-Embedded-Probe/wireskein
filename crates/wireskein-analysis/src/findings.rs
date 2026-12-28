//! What is worth a look in a part, found by itself (docs/analysis-format.md §4 `findings`): where a target held the
//! clock, who did not answer, a line held low, a thin pulse, an edge that bounced, a speed off the usual one, a frame
//! broken. Each tells its kind, how much it matters, the claim and lines it is on, its ticks, and its figures; the words
//! are the viewer's and the command line's (a document has none).
//!
//! Made from the claims after their verdicts, by rules anyone can check on the waveform. A rule keeps silent where the
//! recording cannot tell (too few samples in a bit); a claim that is only ambiguous is not looked at.

mod misused;

use crate::beside;
use crate::drives;
use crate::order;
use crate::other_lines;
use crate::volts::Volts;
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use wireskein_io::Line;

/// Findings of one kind given at most: a line of noise makes thousands, and the first tell as much.
pub const MOST: usize = 200;

/// The rates most UARTs are set to: what one a little off was meant to be.
pub const USUAL_BAUDS: [u32; 16] = [
    1200, 2400, 4800, 9600, 19200, 38400, 57600, 115200, 230400, 460800, 500000, 921600, 1000000, 1500000, 2000000,
    3000000,
];
/// Rates some use on purpose (MIDI's, SBUS's, a bootloader's 74880, those a round clock divides to): not off a usual one.
pub const OWN_BAUDS: [u32; 20] = [
    300, 600, 1800, 7200, 10400, 14400, 28800, 31250, 56000, 62500, 74880, 76800, 100000, 125000, 128000, 153600,
    250000, 256000, 420000, 576000,
];
/// Off by this much, in %, from the usual rate nearest: less is what clocks differ by and receivers take; more is a rate
/// of its own.
const OFF: (f64, f64) = (2.0, 7.5);

/// A UART's rate `baud` near a usual one but off it: that one, and by how many % (negative: slower). None where the rate
/// is not measured finely enough to say so: a character of nine bits, each end a sample or so off.
pub fn off_usual(baud: f64, tick_hz: f64) -> Option<(u32, f64)> {
    let b = Some(baud).filter(|b| b.is_finite() && *b > 0.0)?;
    let off = |u: u32| (b / f64::from(u) - 1.0) * 100.0;
    let fine = 100.0 * 2.0 / (9.0 * tick_hz / b);
    let least = OFF.0.max(fine);
    if OWN_BAUDS.into_iter().any(|u| off(u).abs() < least) {
        return None;
    }
    let near = USUAL_BAUDS
        .into_iter()
        .min_by(|&x, &y| off(x).abs().total_cmp(&off(y).abs()))?;
    (off(near).abs() >= least && off(near).abs() <= OFF.1).then_some((near, off(near)))
}

/// How much a finding matters: `NOTE` a thing the bus is meant to do, but seldom seen (a stretched clock); `WARN` it
/// works, or may, with less room than it should have; `ERROR` something did not work.
pub const NOTE: &str = "note";
pub const WARN: &str = "warn";
pub const ERROR: &str = "error";

struct Found {
    kind: &'static str,
    level: &'static str,
    claim: usize,
    lines: Vec<String>,
    s: i64,
    e: i64,
    more: Value,
}

/// The claim as the rules read it.
pub(crate) struct Bus<'a> {
    pub i: usize,
    pub protocol: &'a str,
    pub roles: &'a BTreeMap<String, String>,
    pub params: &'a Map<String, Value>,
    pub lay: &'a Map<String, Value>,
}

fn items<'a>(lay: &'a Map<String, Value>, key: &str) -> &'a [Value] {
    lay.get(key).and_then(|v| v.as_array()).map_or(&[], |v| &v[..])
}

fn tick(v: &Value, key: &str) -> i64 {
    v[key].as_i64().unwrap_or(0)
}

/// The findings of a part's claims (as `claims_shaped` lists them), in time order; only those inside `window`.
pub fn of(
    claims: &[wireskein_core::Claim],
    lines: &[Line],
    volts: &Volts,
    rate: f64,
    n: i64,
    window: Option<(i64, i64)>,
) -> Vec<Value> {
    let read: Vec<(usize, &wireskein_core::Claim, Map<String, Value>)> = claims
        .iter()
        .enumerate()
        .filter(|(_, c)| !matches!(c.verdict.as_str(), "ambiguous" | "named"))
        .map(|(i, c)| {
            // (an SPI's frames tell their clocks)
            let skip: Vec<&str> = order::sampled_layers(&c.protocol)
                .iter()
                .copied()
                .filter(|l| (c.protocol.as_str(), *l) != ("spi", "frames"))
                .collect();
            let lay = order::layers_without(&c.layers, &skip);
            (i, c, lay)
        })
        .collect();
    let buses: Vec<Bus> = read
        .iter()
        .map(|(i, c, lay)| Bus {
            i: *i,
            protocol: &c.protocol,
            roles: &c.roles,
            params: &c.params,
            lay,
        })
        .collect();
    let mut p = Pieces::default();
    for b in &buses {
        p.read(b, lines, rate, n);
        levels(b, lines, volts, rate, &mut p.out);
    }
    where_it_talks(&buses, &mut p.out);
    p.supplies(volts);
    leds(&buses, rate, &mut p.out);
    misused::at_commands(&buses, rate, n, &mut p.out);
    p.end(window)
}

/// What the buses of a part hold, gathered bus by bus; of a part read in pieces, piece by piece (`split::analyze`; the
/// LEDs' colours are not compared there).
#[derive(Default)]
pub(crate) struct Pieces {
    out: Vec<Found>,
    /// (claim, address) of the I2C addresses that answered at least once; (claim, `ANYBODY`) of a bus where one did
    answered: BTreeSet<(usize, i64)>,
    /// where a supply falls, and where a line moves with the mains: on no claim
    dips: Vec<crate::volts::Dip>,
    hums: Vec<crate::volts::Hum>,
    /// (claim, address) of the I2C parts one of whose answers at least had its check right
    right: BTreeSet<(usize, i64)>,
}

/// The kinds told once for the whole recording.
const OF_ALL: [&str; 10] = [
    "speed_off",
    "inverted",
    "uneven_bits",
    "led_timing",
    "nobody_answers",
    "names_crossed",
    "ten_bit_address",
    "never_right",
    "not_calibrated",
    "still_off",
];

/// Somebody on the bus, whatever the address.
const ANYBODY: i64 = -1;

impl Pieces {
    /// What one bus tells by itself, of `lines` of `n` ticks.
    pub fn read(&mut self, b: &Bus, lines: &[Line], rate: f64, n: i64) {
        match b.protocol {
            "i2c" => {
                i2c(b, lines, n, self);
                ten_bits(b, &mut self.out);
                self.checked(b);
                memory(b, &mut self.out);
                part_says(b, &mut self.out);
                too_early(b, rate, &mut self.out);
                misused::parts(b, rate, n, &mut self.out);
                setup(b, lines, rate, &mut self.out);
            }
            "uart" => {
                uart(b, lines, rate, n, &mut self.out);
                modbus(b, &mut self.out);
                receiver(b, &mut self.out);
                gps(b, &mut self.out);
                uneven(b, lines, "baud", rate, &mut self.out);
            }
            "can" => {
                can(b, &mut self.out);
                uneven(b, lines, "bitrate", rate, &mut self.out);
            }
            "spi" => {
                spi(b, &mut self.out);
                misused::parts(b, rate, n, &mut self.out);
                nobody(b, "sd", self);
                clocks(b, lines, n, &mut self.out);
            }
            "rgb_led" => {
                led_pauses(b, rate, &mut self.out);
                led_times(b, lines, rate, &mut self.out);
            }
            "hx711" => scale(b, lines, rate, &mut self.out),
            "onewire" => onewire(b, &mut self.out),
            "dht" => misused::dht(b, rate, &mut self.out),
            "lin" => lin(b, &mut self.out),
            "mdio" | "sdmmc" => nobody(b, "frames", self),
            "swd" => nobody(b, "packets", self),
            _ => {}
        }
        checksums(b, &mut self.out);
        crossed(b, n, &mut self.out);
        if let Some(unit) = shortest(b, rate) {
            thin(b, lines, unit, &mut self.out);
        }
    }

    /// What its voltages tell (of the whole part, in its own ticks); `lines`: where the bus's clock is measured.
    pub fn levels(&mut self, b: &Bus, lines: &[Line], volts: &Volts, rate: f64) {
        levels(b, lines, volts, rate, &mut self.out);
    }

    /// Where its supplies fall, and where a line moves with the mains (of the whole part, in its own ticks).
    pub fn supplies(&mut self, volts: &Volts) {
        self.dips.clone_from(&volts.dips);
        self.hums.clone_from(&volts.hums);
    }

    /// A piece's, read from tick `at` of the part on: those that start in its own ticks `own`, in the part's.
    pub fn take(&mut self, piece: Pieces, at: i64, own: (i64, i64)) {
        self.answered.extend(piece.answered);
        self.right.extend(piece.right);
        let mut held: BTreeMap<(&str, usize), usize> = BTreeMap::new();
        for f in &self.out {
            *held.entry((f.kind, f.claim)).or_default() += 1;
        }
        for mut f in piece.out {
            (f.s, f.e) = (f.s + at, f.e + at);
            if OF_ALL.contains(&f.kind) {
                match self.out.iter_mut().find(|x| (x.kind, x.claim) == (f.kind, f.claim)) {
                    Some(x) => x.e = x.e.max(f.e),
                    None => self.out.push(f),
                }
                continue;
            }
            // (whether an address was busy or never there is known at the end)
            let k = held.entry((f.kind, f.claim)).or_default();
            if own.0 <= f.s && f.s < own.1 && (*k < MOST || f.kind == "no_answer") {
                *k += 1;
                self.out.push(f);
            }
        }
    }

    /// The checks of what an I2C bus's known parts answer: one that does not hold (`bad_checksum`), or none that does
    /// (`never_right`: two parts of one address answer at once, say).
    fn checked(&mut self, b: &Bus) {
        const NEVER: usize = 2;
        for d in items(b.lay, "devices") {
            let of = |ok: bool| {
                (d["messages"].as_array().into_iter().flatten())
                    .filter(move |m| m["crc_ok"] == json!(ok))
                    .collect::<Vec<_>>()
            };
            let (wrong, addr) = (of(false), tick(&d["evidence"], "address"));
            let any = !of(true).is_empty();
            if any {
                self.right.insert((b.i, addr));
            }
            let never = !any && wrong.len() >= NEVER;
            for m in wrong.iter().take(if never { 1 } else { wrong.len() }) {
                self.out.push(Found {
                    kind: if never { "never_right" } else { "bad_checksum" },
                    level: ERROR,
                    claim: b.i,
                    lines: b.roles.values().cloned().collect(),
                    s: tick(m, "s"),
                    e: tick(m, "e"),
                    more: match never {
                        true => json!({"device": d["device"], "addr": addr, "answers": wrong.len()}),
                        false => json!({"device": d["device"], "addr": addr}),
                    },
                });
            }
        }
    }

    /// A piece `at` (its ticks) that claim's roles read badly or not at all; pieces one after another are one stretch.
    pub fn not_read(&mut self, claim: usize, lines: Vec<String>, at: (i64, i64)) {
        let before = |f: &&mut Found| (f.kind, f.claim, f.e) == ("not_read", claim, at.0);
        if let Some(f) = self.out.iter_mut().find(before) {
            f.e = at.1;
            return;
        }
        self.out.push(Found {
            kind: "not_read",
            level: WARN,
            claim,
            lines,
            s: at.0,
            e: at.1,
            more: json!({}),
        });
    }

    /// All of them, in time order, as the document has them; only those inside `window`.
    pub fn end(mut self, window: Option<(i64, i64)>) -> Vec<Value> {
        self.judge();
        let (dips, hums) = (std::mem::take(&mut self.dips), std::mem::take(&mut self.hums));
        let mut all = listed(self.out, window);
        if !dips.is_empty() || !hums.is_empty() {
            let seen = |at: (i64, i64)| window.is_none_or(|(a, b)| at.1 > a && at.0 < b);
            let inside = |d: &&crate::volts::Dip| seen(d.at);
            all.extend(hums.iter().filter(|h| seen(h.at)).map(|h| {
                json!({"kind": "floating", "level": WARN, "claim": null, "lines": [h.line], "s": h.at.0, "e": h.at.1,
                       "hz": h.hz})
            }));
            let round = |v: f64| (v * 100.0).round() / 100.0;
            all.extend(dips.iter().filter(inside).map(|d| {
                json!({"kind": "supply_dip", "level": WARN, "claim": null, "lines": [d.line], "s": d.at.0, "e": d.at.1,
                       "volts": round(d.volts), "usual_volts": round(d.usual)})
            }));
            all.sort_by_key(|f| (tick(f, "s"), tick(f, "e")));
        }
        all
    }

    /// Addresses nobody answered: many of them are a scan of the bus (one finding); one that answers elsewhere in the
    /// recording was busy then; else nobody is there.
    fn judge(&mut self) {
        let mut naks: BTreeMap<usize, Vec<Found>> = BTreeMap::new();
        for f in std::mem::take(&mut self.out) {
            match f.kind {
                "no_answer" => naks.entry(f.claim).or_default().push(f),
                "nobody_answers" if self.answered.contains(&(f.claim, ANYBODY)) => {}
                "never_right" if self.right.contains(&(f.claim, tick(&f.more, "addr"))) => {}
                _ => self.out.push(f),
            }
        }
        for (claim, naks) in naks {
            let addr = |f: &Found| tick(&f.more, "addr");
            let busy = |f: &Found| self.answered.contains(&(claim, addr(f)));
            let silent: BTreeSet<i64> = naks.iter().filter(|f| !busy(f)).map(addr).collect();
            let scan = silent.len() >= SCAN;
            if scan && let (Some(first), Some(last)) = (naks.first(), naks.last()) {
                let answered: Vec<i64> = self.answered.iter().filter(|a| a.0 == claim).map(|a| a.1).collect();
                self.out.push(Found {
                    kind: "address_scan",
                    level: NOTE,
                    claim,
                    lines: first.lines.clone(),
                    s: first.s,
                    e: last.e,
                    more: json!({"silent": silent.len(), "answered": answered}),
                });
            }
            for f in naks {
                match busy(&f) {
                    true => self.out.push(Found {
                        kind: "address_busy",
                        level: NOTE,
                        ..f
                    }),
                    false if !scan => self.out.push(f),
                    false => {}
                }
            }
        }
    }
}

/// This many addresses nobody answered at any time are a scan of the bus.
const SCAN: usize = 8;

/// In time order, at most `MOST` of a kind on a claim, as the document has them.
fn listed(mut out: Vec<Found>, window: Option<(i64, i64)>) -> Vec<Value> {
    out.retain(|f| window.is_none_or(|(a, b)| f.e > a && f.s < b));
    out.sort_by_key(|f| (f.s, f.e, f.claim, f.kind));
    let mut seen = BTreeMap::new();
    out.retain(|f| {
        let k = seen.entry((f.kind, f.claim)).or_insert(0usize);
        *k += 1;
        *k <= MOST
    });
    out.into_iter()
        .map(|f| {
            let mut d =
                json!({"kind": f.kind, "level": f.level, "claim": f.claim, "lines": f.lines, "s": f.s, "e": f.e});
            if let (Some(d), Value::Object(more)) = (d.as_object_mut(), f.more) {
                d.extend(more);
            }
            d
        })
        .collect()
}

/// What the lines in no bus tell (`other_lines`, as `does` has them), put among the findings of a part in time order: a
/// contact's bounces, an ultrasonic sensor's echoes with nothing in them, a servo's one pulse unlike the others. On no
/// claim (`claim` null).
pub fn of_other_lines(does: &[Value], lines: &[Line], rate: f64, found: &mut Vec<Value>) {
    let before = found.len();
    // (a line that stays: nothing to look at, and there may be thousands)
    for d in does.iter().filter(|d| d["does"] != "still") {
        let Some(l) = lines.iter().find(|l| d["line"] == l.name.as_str()) else {
            continue;
        };
        let other = || lines.iter().find(|x| d["with"] == x.name.as_str());
        if d["does"] == "contact" || d["bounce_s"].is_number() {
            found.extend(other_lines::bounces(l, other(), rate).take(MOST).map(|(s, e, n)| {
                json!({"kind": "contact_bounce", "level": NOTE, "claim": null, "lines": [l.name], "s": s, "e": e,
                       "changes": n})
            }));
        } else if d["does"] == "bridge" && d["both_on"].as_u64() > Some(0) {
            // (told once, by the first of its lines)
            let place = |l: &Line| lines.iter().position(|x| x.name == l.name);
            let on = d["on"].as_u64().unwrap_or(1) as u8;
            let other = other().filter(|o| place(l) < place(o));
            let both = other.map_or(vec![], |o| drives::both_on(l, o, on));
            found.extend(both.into_iter().take(MOST).map(|(s, e)| {
                json!({"kind": "both_on", "level": WARN, "claim": null, "lines": [l.name, d["with"]], "s": s, "e": e})
            }));
        } else if d["does"] == "enable" && d["early"].is_number() {
            let early = other().map_or(vec![], |busy| beside::let_go(l, busy, d["low"] == true));
            found.extend(early.into_iter().take(MOST).map(|(s, e)| {
                json!({"kind": "enable_early", "level": ERROR, "claim": null, "lines": [l.name, d["with"]], "s": s,
                       "e": e, "with": d["with"]})
            }));
        } else if d["does"] == "steps" && d["part"] == "dir" {
            let late = other().map_or(vec![], |step| drives::turned_late(step, l, rate));
            found.extend(late.into_iter().take(MOST).map(|(s, e, k)| {
                json!({"kind": "dir_late", "level": ([WARN, NOTE][k]), "claim": null, "lines": [l.name, d["with"]],
                       "s": s, "e": e, "setup_s": other_lines::secs((e - s) as f64, rate),
                       "limit_s": drives::DIR_STILL[k]})
            }));
        } else if d["does"] == "servo" {
            found.extend(other_lines::odd_pulses(l, rate).take(MOST).map(|(s, e, usual)| {
                json!({"kind": "odd_pulse", "level": WARN, "claim": null, "lines": [l.name], "s": s, "e": e,
                       "usual_s": other_lines::secs(usual as f64, rate)})
            }));
        } else if d["does"] == "asked" {
            // (from the question to where the answer would have been)
            let (kind, wait, more) = match d["to"].as_str() {
                Some("dht") => ("no_answer", 5e-3, json!("DHT11 / DHT22")),
                _ => ("no_device", 0.48e-3, Value::Null),
            };
            found.extend(l.edges.as_chunks::<2>().0.iter().take(MOST).map(|p| {
                let e = p[1] + (wait * rate) as i64;
                let mut f = json!({"kind": kind, "level": ERROR, "claim": null, "lines": [l.name], "s": p[0], "e": e});
                if !more.is_null() {
                    f["device"] = more.clone();
                }
                f
            }));
        } else if d["does"] == "ultrasonic" && d["part"] == "echo" {
            found.extend(other_lines::silent_echoes(l, rate).take(MOST).map(
                |(s, e)| json!({"kind": "no_echo", "level": WARN, "claim": null, "lines": [l.name], "s": s, "e": e}),
            ));
        }
    }
    if found.len() > before {
        // (the stub of a bit left where a driver is let go is told as that, not as a thin pulse too)
        let let_go: Vec<i64> = found
            .iter()
            .filter(|f| f["kind"] == "enable_early")
            .map(|f| tick(f, "s"))
            .collect();
        found.retain(|f| {
            let (s, e) = (tick(f, "s"), tick(f, "e"));
            f["kind"] != "spike" || !let_go.iter().any(|&t| s <= t && (e - t).abs() < e - s)
        });
        found.sort_by_key(|f| (tick(f, "s"), tick(f, "e")));
    }
}

/// The command that asks a flash memory (and many a chip like it) who it is: 9F, then clocks for its answer. What
/// follows it is known without a datasheet, so a fault shows by itself: nothing comes back, or the select is let go
/// before anything could.
const WHO: &str = "9f";

fn spi(b: &Bus, out: &mut Vec<Found>) {
    let line = |r: &str| b.roles.get(r);
    let Some(sent) = line("mosi").or(line("data0")) else {
        return;
    };
    let back = line("miso").or(line("data1"));
    let ts = items(b.lay, "transfers");
    let bytes = |t: &Value, l: &str| t[l].as_str().unwrap_or("").to_string();
    // clocks for an answer: the same 00 or FF all along
    let idle = |s: &str| !s.is_empty() && (s.bytes().all(|c| c == b'0') || s.bytes().all(|c| c == b'f'));
    for (k, t) in ts.iter().enumerate() {
        let s = bytes(t, sent);
        let Some(rest) = s.strip_prefix(WHO) else { continue };
        if rest.len() >= 4 && idle(rest) {
            // (the line's level while the command is sent tells nothing)
            let answer = back.map(|l| bytes(t, l));
            if answer.as_ref().is_none_or(|a| a.get(2..).is_some_and(idle)) {
                out.push(Found {
                    kind: "id_no_answer",
                    level: if back.is_some() { WARN } else { NOTE },
                    claim: b.i,
                    lines: vec![back.unwrap_or(sent).clone()],
                    s: tick(t, "s"),
                    e: tick(t, "e"),
                    more: json!({"command": WHO}),
                });
            }
        }
        let alone = |t: &Value| {
            let x = bytes(t, sent);
            x.len() == 2 && idle(&x)
        };
        if let (true, Some(cs), Some(next)) = (rest.is_empty(), line("cs"), ts.get(k + 1..k + 4))
            && next.iter().all(alone)
        {
            out.push(Found {
                kind: "cs_each_byte",
                level: WARN,
                claim: b.i,
                lines: vec![cs.clone()],
                s: tick(t, "s"),
                e: tick(&next[2], "e"),
                more: json!({"command": WHO}),
            });
        }
    }
}

/// So many of an SPI's selections hold whole words, or more: one that does not is a slip, no word of another length.
const WHOLE: f64 = 0.75;

/// An SPI's clocks, selection by selection: a number of them that is no whole number of words where the others' are (a
/// clock too many or too few: every bit after it is read one place off; `odd_clocks`), and levels of the clock too short
/// for it (`thin`, against the selection's own pace: a flash asked who it is slowly and read fast).
fn clocks(b: &Bus, lines: &[Line], n: i64, out: &mut Vec<Found>) {
    let of = |r: &str| b.roles.get(r).and_then(|x| lines.iter().find(|l| &l.name == x));
    let Some(clk) = of("clk") else { return };
    let frames: Vec<(i64, i64, u64)> = items(b.lay, "frames")
        .iter()
        .map(|f| (tick(f, "s"), tick(f, "e"), f["bits"].as_u64().unwrap_or(0)))
        .collect();
    // (a flash's commands on two or four lines take the clocks they take: `commands` tells the ones cut short)
    if let Some(cs) = of("cs").filter(|_| b.params.get("commands").is_none()) {
        let word = b.params.get("word_bits").and_then(|x| x.as_u64()).unwrap_or(8).max(1);
        // (a selection the recording starts or ends in is not held whole)
        let held = |f: &&(i64, i64, u64)| {
            cs.edges.first().is_some_and(|&a| a <= f.0) && cs.edges.last().is_some_and(|&z| z >= f.1 && z < n)
        };
        let held: Vec<_> = frames.iter().filter(held).collect();
        let whole = held.iter().filter(|f| f.2.is_multiple_of(word)).count();
        if whole >= 3 && whole as f64 >= WHOLE * held.len() as f64 {
            for f in held.iter().filter(|f| !f.2.is_multiple_of(word)) {
                out.push(Found {
                    kind: "odd_clocks",
                    level: WARN,
                    claim: b.i,
                    lines: vec![clk.name.clone()],
                    s: f.0,
                    e: f.1,
                    more: json!({"clocks": f.2, "word": word}),
                });
            }
        }
    }
    for &(s, e, _) in &frames {
        let at = |t: i64| clk.edges.partition_point(|&x| x < t);
        let from = at(s);
        let edges = &clk.edges[from..at(e + 1)];
        if edges.len() < 8 {
            continue;
        }
        // (its usual high and its usual low, the shorter of them: a clock made by a program is high for a moment only)
        let usual = [0, 1].map(|k| {
            let mut v: Vec<f64> = edges
                .windows(2)
                .skip(k)
                .step_by(2)
                .map(|w| (w[1] - w[0]) as f64)
                .collect();
            crate::report::median(&mut v)
        });
        let usual = usual[0].min(usual[1]);
        if usual < 10.0 * clk.step.max(1) as f64 {
            continue;
        }
        let short = |k: usize| (edges[k + 1] - edges[k]) as f64 * 3.0 < usual;
        thin_on(b.i, clk, edges, short, out);
    }
}

/// I2C's data setup time, SDA settled before SCL rises, by the bus's speed: (up to this clock, the least, ns).
/// UM10204's table 10: 250 ns to 100 kHz, 100 ns to 400 kHz, 50 ns to 1 MHz (each with a tenth to spare).
const SETUP_NS: [(f64, f64); 3] = [(110e3, 250.0), (440e3, 100.0), (1.1e6, 50.0)];

/// The least an I2C bit has of it where that is under its limit (`short_setup`, once a bus: how short, in how many
/// bits), of lines sampled finely enough to tell. Pulled up too weakly, a bit's rise comes late: here is where it is
/// read wrong first.
fn setup(b: &Bus, lines: &[Line], rate: f64, out: &mut Vec<Found>) {
    let of = |r: &str| b.roles.get(r).and_then(|x| lines.iter().find(|l| &l.name == x));
    let (Some(scl), Some(sda)) = (of("scl"), of("sda")) else {
        return;
    };
    let Some((_, limit)) = clock_ticks(scl).and_then(|t| SETUP_NS.iter().find(|m| rate / t <= m.0)) else {
        return;
    };
    let least = limit * 1e-9 * rate;
    if least < 5.0 * scl.step.max(sda.step).max(1) as f64 {
        return;
    }
    let mut short: Vec<(i64, i64)> = vec![];
    let mut k = 0;
    for (i, w) in scl.edges.windows(3).enumerate() {
        // SCL low from w[0], high from w[1] to w[2]
        if scl.initial ^ (i % 2 == 0) as u8 != 0 {
            continue;
        }
        let at = |k: usize, t: i64| k + sda.edges[k..].partition_point(|&x| x < t);
        let (a, z) = (at(k, w[0]), at(k, w[1]));
        k = z;
        // (a line moving while SCL is high makes a START or a STOP: no bit; one back where it was, a pulse)
        if (z - a) % 2 == 1 && at(z, w[2]) == z && ((w[1] - sda.edges[z - 1]) as f64) < least {
            short.push((sda.edges[z - 1], w[1]));
        }
    }
    if let Some(&(s, e)) = short.iter().min_by_key(|x| x.1 - x.0) {
        out.push(Found {
            kind: "short_setup",
            level: WARN,
            claim: b.i,
            lines: vec![sda.name.clone()],
            s,
            e,
            more: json!({
                "setup_ns": ((e - s) as f64 / rate * 1e9).round(),
                "limit_ns": limit,
                "bits": short.len(),
            }),
        });
    }
}

/// The ticks of a clock line's period: from one of its changes to the next but one, the middle of them.
fn clock_ticks(l: &Line) -> Option<f64> {
    let mut p: Vec<f64> = l.edges.windows(3).map(|w| (w[2] - w[0]) as f64).collect();
    (!p.is_empty()).then(|| crate::report::median(&mut p))
}

/// The ticks of the shortest level the bus means: half a clock, a bit. None: not told.
fn shortest(b: &Bus, rate: f64) -> Option<f64> {
    let median = |mut v: Vec<f64>| (!v.is_empty()).then(|| crate::report::median(&mut v));
    match b.protocol {
        "i2c" => median(
            items(b.lay, "transactions")
                .iter()
                .filter_map(|t| t["scl_low_ticks"].as_f64())
                .collect(),
        ),
        // (its zeros may be pulses shorter than a bit: IrDA, KNX)
        "uart" => match b.params.get("pulse_s").and_then(|x| x.as_f64()) {
            Some(s) => Some(s * rate),
            None => b.params.get("baud").and_then(|x| x.as_f64()).map(|x| rate / x),
        },
        "can" => b.params.get("bitrate").and_then(|x| x.as_f64()).map(|x| rate / x),
        _ => None,
    }
    .filter(|t| t.is_finite() && *t > 0.0)
}

/// Levels far shorter than any the bus means: a fifth of its shortest, on a line sampled finely enough to tell (ten
/// samples in one). A run of them that leaves the line where it was is a thin pulse (`spike`); one that leaves it at the
/// other level is an edge that crossed the threshold more than once (`bounce`).
fn thin(b: &Bus, lines: &[Line], unit: f64, out: &mut Vec<Found>) {
    for name in b.roles.values() {
        let Some(l) = lines.iter().find(|l| &l.name == name) else {
            continue;
        };
        if unit < 10.0 * l.step.max(1) as f64 {
            continue;
        }
        let short = |k: usize| (l.edges[k + 1] - l.edges[k]) as f64 * 5.0 < unit;
        thin_on(b.i, l, &l.edges, short, out);
    }
}

/// The runs of `short` levels among a line's changes `e` (`short(k)`: the one from `e[k]` to the next).
fn thin_on(claim: usize, l: &Line, e: &[i64], short: impl Fn(usize) -> bool, out: &mut Vec<Found>) {
    let mut k = 0;
    while k + 1 < e.len() {
        if !short(k) {
            k += 1;
            continue;
        }
        let from = k;
        while k + 1 < e.len() && short(k) {
            k += 1;
        }
        // edges from..=k are one burst
        let changes = k - from + 1;
        let kind = if changes.is_multiple_of(2) { "spike" } else { "bounce" };
        out.push(Found {
            kind,
            level: WARN,
            claim,
            lines: vec![l.name.clone()],
            s: e[from],
            e: e[k],
            more: json!({"changes": changes}),
        });
        k += 1;
    }
}

fn i2c(b: &Bus, lines: &[Line], n: i64, to: &mut Pieces) {
    let out = &mut to.out;
    let line = |role: &str| {
        let name = b.roles.get(role)?;
        lines.iter().find(|l| &l.name == name)
    };
    let (Some(scl), Some(sda)) = (line("scl"), line("sda")) else {
        return;
    };
    let ts = items(b.lay, "transactions");
    let both = || vec![scl.name.clone(), sda.name.clone()];
    let mut waits: Vec<(i64, i64)> = vec![];
    for t in ts {
        for w in t["scl_waits"].as_array().into_iter().flatten() {
            let (s, ticks) = (tick(w, "s"), tick(w, "ticks"));
            waits.push((s, s + ticks));
            out.push(Found {
                kind: "clock_stretch",
                level: NOTE,
                claim: b.i,
                lines: vec![scl.name.clone()],
                s,
                e: s + ticks,
                // (the byte it comes after: 0 the address, -1 inside it)
                more: json!({"addr": t["addr"], "rw": t["rw"], "after": w["after_word"], "bit": w["bit"]}),
            });
        }
    }
    for t in ts {
        if t["addr_ack"] == json!(true) {
            to.answered.insert((b.i, tick(t, "addr")));
        } else if t["addr_ack"] == json!(false) {
            // (`Pieces::judge` tells what it was)
            out.push(Found {
                kind: "no_answer",
                level: ERROR,
                claim: b.i,
                lines: both(),
                s: tick(t, "s"),
                e: tick(t, "e"),
                // (a chip with no address, known by its commands)
                more: match b.params.get("device") {
                    Some(d) => json!({"device": d}),
                    None => json!({"addr": t["addr"], "rw": t["rw"]}),
                },
            });
        }
    }
    // a byte written that the target did not take
    for t in ts {
        if t["rw"] == json!("write")
            && t["addr_ack"] == json!(true)
            && let Some(k) = t["acks"]
                .as_array()
                .and_then(|a| a.iter().position(|x| x == &json!(false)))
        {
            out.push(Found {
                kind: "data_nak",
                level: WARN,
                claim: b.i,
                lines: both(),
                s: tick(t, "s"),
                e: tick(t, "e"),
                more: json!({"addr": t["addr"], "byte": k + 1}),
            });
        }
    }
    // SCL silent from some point on, longer than ever before, SDA going on: the bus is read up to there only
    if let (Some(&last), Some(&end)) = (scl.edges.last(), sda.edges.last()) {
        let after = sda.edges.len() - sda.edges.partition_point(|&e| e <= last);
        let quiet = scl.edges.windows(2).map(|w| w[1] - w[0]).max().unwrap_or(0);
        if after >= crate::report::STOPPED_AFTER && end - last > quiet && scl.initial ^ (scl.edges.len() & 1) as u8 == 1
        {
            out.push(Found {
                kind: "clock_stopped",
                level: ERROR,
                claim: b.i,
                lines: vec![scl.name.clone()],
                s: last,
                e: end,
                more: json!({"others_after": after}),
            });
        }
    }
    // a line held low with nothing going on: ten clocks and more
    let Some(low) = shortest(b, 1.0) else { return };
    let long = (low * 20.0) as i64;
    let runs = |l: &Line| -> Vec<(i64, i64, u8)> {
        let mut at = vec![0];
        at.extend(&l.edges);
        at.push(n);
        at.windows(2)
            .enumerate()
            .map(|(k, w)| (w[0], w[1], l.initial ^ (k & 1) as u8))
            .collect()
    };
    let scl_runs: Vec<_> = runs(scl).into_iter().filter(|r| r.1 - r.0 >= long).collect();
    for &(s, e, level) in &scl_runs {
        if level == 0 && !waits.iter().any(|w| w.0 < e && s < w.1) {
            out.push(Found {
                kind: "scl_held",
                level: ERROR,
                claim: b.i,
                lines: vec![scl.name.clone()],
                s,
                e,
                more: json!({}),
            });
        }
    }
    let quiet: Vec<_> = scl_runs.iter().filter(|r| r.2 == 1).collect();
    if quiet.is_empty() {
        return;
    }
    for (s, e, level) in runs(sda) {
        if level == 1 || e - s < long {
            continue;
        }
        for q in &quiet {
            let (a, z) = (s.max(q.0), e.min(q.1));
            if z - a >= long {
                out.push(Found {
                    kind: "sda_held",
                    level: ERROR,
                    claim: b.i,
                    lines: vec![sda.name.clone()],
                    s: a,
                    e: z,
                    more: json!({}),
                });
            }
        }
    }
}

fn uart(b: &Bus, lines: &[Line], rate: f64, n: i64, out: &mut Vec<Found>) {
    let Some(baud) = b.params.get("baud").and_then(|x| x.as_f64()) else {
        return;
    };
    let chars = items(b.lay, "chars");
    let line: Vec<String> = b.roles.values().cloned().collect();
    let bits = b.params.get("L").and_then(|x| x.as_f64()).unwrap_or(10.0);
    let end = |c: &Value| ((tick(c, "s") as f64 + bits * rate / baud).round() as i64).min(n);
    let (Some(first), Some(last)) = (chars.first(), chars.last()) else {
        return;
    };
    let mut whole = |kind, level, more| {
        out.push(Found {
            kind,
            level,
            claim: b.i,
            lines: line.clone(),
            s: tick(first, "s"),
            e: end(last),
            more,
        })
    };
    // (a few characters measure no rate)
    if chars.len() >= 8
        && let Some((usual, off)) = off_usual(baud, rate)
    {
        whole(
            "speed_off",
            WARN,
            json!({"baud": baud.round(), "usual": usual, "percent": (off * 10.0).round() / 10.0}),
        );
    }
    // (SBUS is sent so)
    let sbus = || items(b.lay, "rc").iter().any(|m| m["kind"] == "SBUS");
    if b.params.get("idle").and_then(|x| x.as_i64()) == Some(0) && !sbus() && !b.params.contains_key("pulses") {
        whole("inverted", NOTE, json!({}));
    }
    // the line away from its rest for longer than a character: no character can be that (one the recording starts in is
    // a line not driven yet, as often as not)
    let idle = b.params.get("idle").and_then(|x| x.as_i64()).unwrap_or(1) as u8;
    let mut breaks: Vec<(i64, i64)> = vec![];
    if let Some(l) = b
        .roles
        .values()
        .next()
        .and_then(|x| lines.iter().find(|l| &l.name == x))
    {
        for (k, &s) in l.edges.iter().enumerate() {
            let e = l.edges.get(k + 1).copied().unwrap_or(n);
            if l.initial ^ (k % 2 == 0) as u8 != idle && (e - s) as f64 > (bits + 0.5) * rate / baud {
                breaks.push((s, e));
            }
        }
    }
    for &(s, e) in &breaks {
        out.push(Found {
            kind: "break",
            // (a line that never comes back: its sender gone, or its wire)
            level: if e < n { NOTE } else { WARN },
            claim: b.i,
            lines: line.clone(),
            s,
            e,
            more: json!({}),
        });
    }
    let in_break = |c: &&Value| {
        let s = tick(c, "s");
        breaks.iter().any(|&(a, z)| a <= s + (rate / baud) as i64 && s < z)
    };
    for c in chars.iter().filter(|c| c["ok"] == json!(false) && !in_break(c)) {
        out.push(Found {
            kind: "bad_character",
            level: WARN,
            claim: b.i,
            lines: line.clone(),
            s: tick(c, "s"),
            e: end(c),
            more: json!({"value": c["value"], "parity": c.get("parity_ok") == Some(&json!(false))}),
        });
    }
}

/// A line's changes one way late by this share of a bit or more are told, its bits still read.
const UNEVEN_FROM: f64 = 0.15;

/// The changes of a line of bits coming late one way (`uneven_bits`, once a bus): every low longer than whole bits and
/// every high as much shorter, or the other way round. A pull-up too weak, an opto-coupler, a level shifter, or a
/// threshold far off the middle of the line's swing. `speed`: the parameter its bits' rate is.
fn uneven(b: &Bus, lines: &[Line], speed: &str, rate: f64, out: &mut Vec<Found>) {
    let bits = b.params.get(speed).and_then(|x| x.as_f64()).filter(|x| *x > 0.0);
    let line = b.roles.values().find_map(|x| lines.iter().find(|l| &l.name == x));
    let (Some(bits), Some(l)) = (bits, line) else {
        return;
    };
    if b.params.contains_key("pulses") {
        return;
    }
    let idle = b.params.get("idle").and_then(|x| x.as_i64()).unwrap_or(1) as u8;
    let ch = wireskein_core::Channel::new(&l.name, l.initial, &l.edges);
    let Some((unit, off)) = wireskein_core::uart::uneven(&ch, idle, Some(rate / bits)) else {
        return;
    };
    let share = off.abs() / unit;
    if share < UNEVEN_FROM {
        return;
    }
    // (pulses away from the idle level too long: back to it late)
    let late = if (off > 0.0) == (idle == 1) { "rise" } else { "fall" };
    out.push(Found {
        kind: "uneven_bits",
        level: WARN,
        claim: b.i,
        lines: vec![l.name.clone()],
        s: l.edges[0],
        e: l.edges[l.edges.len() - 1],
        more: json!({"late": late, "late_ns": (off.abs() / rate * 1e9).round(), "percent": (share * 100.0).round()}),
    });
}

fn can(b: &Bus, out: &mut Vec<Found>) {
    let line: Vec<String> = b.roles.values().cloned().collect();
    let mut add = |kind, f: &Value, more| {
        out.push(Found {
            kind,
            level: ERROR,
            claim: b.i,
            lines: line.clone(),
            s: tick(f, "s"),
            e: tick(f, "e"),
            more,
        })
    };
    for f in items(b.lay, "errors") {
        add("error_frame", f, json!({"id": f["id"], "error": f["error"]}));
    }
    for f in items(b.lay, "frames") {
        if f["ack"] == json!(false) {
            add("no_ack", f, json!({"id": f["id"]}));
        } else if f["ok"] == json!(false) {
            add("bad_frame", f, json!({"id": f["id"], "error": f["error"]}));
        }
    }
}

/// A high under this many volts is not sure to be one at an input of 3.3 V or 5 V logic (their V_IH, 2.0 V); a low over
/// this many not a low (their V_IL, 0.8 V).
const HIGH_FROM: f64 = 2.0;
const LOW_TO: f64 = 0.8;
/// The rise I2C allows, in ns, by its clock's rate (Hz): standard mode, fast, fast plus. (A clock is seldom exactly at
/// its mode's rate: a tenth more is still that mode's.)
const RISE_NS: [(f64, f64); 3] = [(110e3, 1000.0), (440e3, 300.0), (1.1e6, 120.0)];

/// Whether a bus talks at a place; one whose transfers are not known may.
fn talks(b: &Bus, at: (i64, i64)) -> bool {
    let ts = items(b.lay, "transfers");
    ts.is_empty() || ts.iter().any(|t| tick(t, "s") < at.1 && tick(t, "e") > at.0)
}

/// A level told of a line that several buses share (an SPI's targets, each with its select): of the one that talks
/// there, where one does.
fn where_it_talks(buses: &[Bus], out: &mut Vec<Found>) {
    let talking = |f: &Found| {
        buses
            .iter()
            .find(|b| b.i == f.claim)
            .is_none_or(|b| talks(b, (f.s, f.e)))
    };
    let level = |f: &Found| ["low_high", "high_low"].contains(&f.kind);
    let of_talking: Vec<_> = out
        .iter()
        .filter(|f| level(f) && talking(f))
        .map(|f| (f.kind, f.lines.clone(), f.s, f.e))
        .collect();
    out.retain(|f| !level(f) || talking(f) || !of_talking.contains(&(f.kind, f.lines.clone(), f.s, f.e)));
}

/// What a bus's voltages tell that its bits do not: levels an input may not take, a rise slower than I2C allows, edges
/// that ring. One a line, where it is plainest.
fn levels(b: &Bus, lines: &[Line], volts: &Volts, rate: f64, out: &mut Vec<Found>) {
    // (a pair whose voltages are not logic levels)
    if ["can", "usb", "ethernet"].contains(&b.protocol) {
        return;
    }
    let clock_hz = || {
        let l = lines.iter().find(|l| Some(&l.name) == b.roles.get("scl"))?;
        clock_ticks(l).map(|t| rate / t)
    };
    let round = |v: f64| (v * 100.0).round() / 100.0;
    for name in b.roles.values() {
        let Some(f) = volts.lines.get(name) else { continue };
        let mut add = |kind, level, at: (i64, i64), more| {
            out.push(Found {
                kind,
                level,
                claim: b.i,
                lines: vec![name.clone()],
                s: at.0,
                e: at.1,
                more,
            })
        };
        if f.high < HIGH_FROM && f.high_at.1 > 0 {
            add("low_high", NOTE, f.high_at, json!({"volts": round(f.high)}));
        }
        if f.low > LOW_TO && f.low_at.1 > 0 {
            add("high_low", WARN, f.low_at, json!({"volts": round(f.low)}));
        }
        // (some of them only: while this bus talks, where the line is on several)
        let mine = |at| talks(b, at);
        for (l, usual) in [(0, f.low), (1, f.high)] {
            let Some(p) = f.apart[l].as_ref().filter(|p| mine(p.at)) else {
                continue;
            };
            let more = json!({"volts": round(p.volts), "usual_volts": round(usual), "runs": p.runs});
            if l == 0 && usual <= LOW_TO && p.volts > LOW_TO {
                add("high_low", WARN, p.at, more);
            } else if l == 1 && usual >= HIGH_FROM && p.volts < HIGH_FROM {
                add("low_high", WARN, p.at, more);
            }
        }
        if let Some(p) = &f.ringing {
            let more = json!({"volts": round(p.volts), "edges": p.edges});
            add("ringing", WARN, p.at, more);
        }
        if b.protocol == "i2c"
            && let Some(r) = &f.rise
            && let Some((_, limit)) = clock_hz().and_then(|h| RISE_NS.iter().find(|m| h <= m.0))
        {
            let ns = r.ticks / rate * 1e9;
            if ns > *limit {
                add(
                    "slow_rise",
                    WARN,
                    r.at,
                    json!({"rise_ns": ns.round(), "limit_ns": limit}),
                );
            }
        }
    }
}

/// The longest rest inside a string's data that is a pause of its sender (an interrupt, a radio's work), s: at more the
/// LEDs have taken what they got as the whole, whatever kind they are (a WS2812B's reset is 280 us at the longest).
const LED_PAUSE_S: f64 = 300e-6;
/// ... and from here on every kind has, s (the data sheets' reset of the first ones); some do from 9 us.
const LED_LATCHES_S: f64 = 50e-6;

/// A string's data that stops for a while in the middle (`led_paused`): the LEDs take the pause for the end, those after
/// it keep what they had, and what follows goes to the first ones again - the flicker of a sender whose interrupts or
/// radio get in between. Told by the pieces: as long together as the string's data usually is (two frames so at
/// least), or a piece that ends inside an LED with the rest of it in the next.
fn led_pauses(b: &Bus, rate: f64, out: &mut Vec<Found>) {
    let frames = items(b.lay, "frames");
    let bits = |f: &Value| f["bits"].as_u64().unwrap_or(0);
    let mut count: BTreeMap<u64, usize> = BTreeMap::new();
    for f in frames {
        *count.entry(bits(f)).or_default() += 1;
    }
    let usual = count
        .iter()
        .filter(|(l, c)| **c >= 2 && (l.is_multiple_of(24) || l.is_multiple_of(32)))
        .max_by_key(|(l, c)| (**c, **l))
        .map(|(l, _)| *l);
    // (a string's LEDs are of 24 bits, or of 32: with a white one)
    let led = |l: u64| if l.is_multiple_of(24) { 24 } else { 32 };
    let line: Vec<String> = b.roles.values().cloned().collect();
    let mut k = 0;
    while k + 1 < frames.len() {
        let (mut sum, mut z) = (bits(&frames[k]), k);
        let whole = |sum: u64, z: usize| match usual {
            Some(u) => sum == u,
            None => z == k + 1 && !bits(&frames[k]).is_multiple_of(8) && sum.is_multiple_of(24),
        };
        while z + 1 < frames.len()
            && !whole(sum, z)
            && usual.is_none_or(|u| sum < u)
            && ((tick(&frames[z + 1], "s") - tick(&frames[z], "e")) as f64) < LED_PAUSE_S * rate
        {
            z += 1;
            sum += bits(&frames[z]);
        }
        if z == k || !whole(sum, z) {
            k += 1;
            continue;
        }
        let mut before = 0;
        for i in k..z {
            before += bits(&frames[i]);
            let (s, e) = (tick(&frames[i], "e"), tick(&frames[i + 1], "s"));
            let long = (e - s) as f64 >= LED_LATCHES_S * rate;
            out.push(Found {
                kind: "led_paused",
                level: if long { ERROR } else { WARN },
                claim: b.i,
                lines: line.clone(),
                s,
                e,
                more: json!({"led": before / led(sum) + 1, "leds": sum / led(sum)}),
            });
        }
        k = z + 1;
    }
}

/// A 0's high at most and a 1's at least, s: what a WS2812B's data sheet allows (0.35 and 0.7 us, 0.15 either way).
const LED_0_MOST_S: f64 = 0.5e-6;
const LED_1_LEAST_S: f64 = 0.55e-6;

/// The high of a string's 0s too long or of its 1s too short for the LEDs (`led_timing`, once a bus): the sender's
/// timing is off, and some LEDs read one for the other. Of a string at 800 kHz, sampled finely enough to tell.
fn led_times(b: &Bus, lines: &[Line], rate: f64, out: &mut Vec<Found>) {
    let bit = b.params.get("bit_s").and_then(|x| x.as_f64()).unwrap_or(0.0);
    let line = b.roles.values().find_map(|x| lines.iter().find(|l| &l.name == x));
    let (Some(l), true) = (line, (1e-6..1.6e-6).contains(&bit)) else {
        return;
    };
    // (the highs by the bit each was read as, of the frames of whole bytes)
    let mut highs: [Vec<f64>; 2] = [vec![], vec![]];
    let frames = items(b.lay, "frames");
    for f in frames {
        let data = f["data"].as_str().unwrap_or("");
        if f["bits"].as_u64() != Some(4 * data.len() as u64) {
            continue;
        }
        let from = l.edges.partition_point(|&x| x < tick(f, "s"));
        for (k, w) in l.edges[from..]
            .as_chunks::<2>()
            .0
            .iter()
            .take(4 * data.len())
            .enumerate()
        {
            let Some(d) = data.get(k / 4..k / 4 + 1).and_then(|x| u8::from_str_radix(x, 16).ok()) else {
                break;
            };
            highs[(d >> (3 - k % 4) & 1) as usize].push((w[1] - w[0]) as f64);
        }
    }
    let one = l.step.max(1) as f64;
    let mid = |v: &mut Vec<f64>| (v.len() >= 8).then(|| crate::report::median(v));
    let (t0, t1) = (mid(&mut highs[0]), mid(&mut highs[1]));
    let mut add = |high: u8, ticks: f64, limit: f64| {
        out.push(Found {
            kind: "led_timing",
            level: WARN,
            claim: b.i,
            lines: vec![l.name.clone()],
            s: tick(&frames[0], "s"),
            e: tick(&frames[frames.len() - 1], "e"),
            more: json!({"bit": high, "high_ns": (ticks / rate * 1e9).round(), "limit_ns": (limit * 1e9).round()}),
        })
    };
    // (past the limit by more than a sample: how finely the high is measured)
    if let Some(t) = t0.filter(|t| t - one > LED_0_MOST_S * rate) {
        add(0, t, LED_0_MOST_S);
    } else if let Some(t) = t1.filter(|t| t + one < LED_1_LEAST_S * rate) {
        add(1, t, LED_1_LEAST_S);
    }
}

/// Modbus RTU's requests that a device refused (`modbus_refused`), and those that none answered, on a line that carries
/// answers too (`modbus_no_answer`; the last of a recording may still be answered after it, and unit 0 is everyone, who
/// answer nothing).
fn modbus(b: &Bus, out: &mut Vec<Found>) {
    let ms = items(b.lay, "modbus_rtu");
    let answered = ms.iter().any(|m| m["kind"] == "answer");
    for (k, m) in ms.iter().enumerate() {
        let next = ms.get(k + 1);
        let (kind, more) = if m["error"].is_i64() || m["error"].is_u64() {
            // (5: taken, and still at work)
            if m["error"] == 5 {
                continue;
            }
            let more = json!({"unit": m["unit"], "function": m["function"], "error": m["error"]});
            ("modbus_refused", more)
        } else if answered && m["kind"] == "request" && m["unit"] != 0 && next.is_some_and(|x| x["kind"] == "request") {
            let more = json!({"unit": m["unit"], "function": m["function"]});
            ("modbus_no_answer", more)
        } else {
            continue;
        };
        out.push(Found {
            kind,
            level: ERROR,
            claim: b.i,
            lines: b.roles.values().cloned().collect(),
            s: tick(m, "s"),
            e: tick(m, "e"),
            more,
        });
    }
}

/// A LIN master's headers that no slave answers (`lin_no_answer`): not the last of a recording, whose answer may come
/// after it.
fn lin(b: &Bus, out: &mut Vec<Found>) {
    let fs = items(b.lay, "frames");
    let asked = fs.split_last().map_or(&[][..], |x| x.1);
    out.extend(asked.iter().filter(|m| m["answered"] == false).map(|m| Found {
        kind: "lin_no_answer",
        level: ERROR,
        claim: b.i,
        lines: b.roles.values().cloned().collect(),
        s: tick(m, "s"),
        e: tick(m, "e"),
        more: json!({"id": m["id"]}),
    }));
}

/// A bus where the host asks and nobody ever answers (`nobody_answers`): no PHY, no card in the slot, no target.
fn nobody(b: &Bus, layer: &str, p: &mut Pieces) {
    let asked = items(b.lay, layer);
    let (Some(first), Some(last)) = (asked.first(), asked.last()) else {
        return;
    };
    // (an SD card's command that the recording ends right after may have been answered)
    let cut = |m: &Value| m.get("r1").is_some_and(Value::is_null);
    if asked.iter().any(|m| m["answered"] != false && !cut(m)) {
        p.answered.insert((b.i, ANYBODY));
        return;
    }
    p.out.push(Found {
        kind: "nobody_answers",
        level: ERROR,
        claim: b.i,
        lines: b.roles.values().cloned().collect(),
        s: tick(first, "s"),
        e: tick(last, "e"),
        more: json!({}),
    });
}

/// A target that answers where addresses of ten bits begin (0x78 to 0x7B; `ten_bit_address`), and every write to it begins
/// with the same byte, some with more after it: that byte is the rest of its address, unless it is a part of seven bits
/// that is only ever told one thing. Read as seven bits until it is said (`addr_bits`).
fn ten_bits(b: &Bus, out: &mut Vec<Found>) {
    const TOLD: usize = 2;
    if b.params.contains_key("addr_bits") {
        return;
    }
    for high in 0x78..=0x7B {
        let known = items(b.lay, "devices")
            .iter()
            .any(|d| d["evidence"]["address"] == json!(high) && d["level"] == json!("identified"));
        let to: Vec<&Value> = (items(b.lay, "transactions").iter())
            .filter(|t| t["addr"] == json!(high) && t["addr_ack"] == json!(true))
            .collect();
        let sent: Vec<&str> = (to.iter())
            .filter(|t| t["rw"] == json!("write"))
            .filter_map(|t| t["bytes"].as_str())
            .collect();
        let low = sent.first().and_then(|x| x.get(..2));
        let same = low.is_some() && sent.iter().all(|x| x.get(..2) == low);
        if known || !same || sent.len() < TOLD || sent.iter().all(|x| x.len() <= 2) {
            continue;
        }
        let low = low.and_then(|x| i64::from_str_radix(x, 16).ok()).unwrap_or(0);
        out.push(Found {
            kind: "ten_bit_address",
            level: NOTE,
            claim: b.i,
            lines: b.roles.values().cloned().collect(),
            s: tick(to[0], "s"),
            e: tick(to[0], "e"),
            more: json!({"addr": (high & 3) << 8 | low, "read_as": high}),
        });
    }
}

/// Lines whose names say another role of the bus than they were read in (`names_crossed`): SDA read as the clock. The
/// probe's wires, or the names, are the other way about.
fn crossed(b: &Bus, n: i64, out: &mut Vec<Found>) {
    // (of two data lines whose direction is not known, neither is read as the other)
    let data = |role: &str| role.starts_with("data") || role.starts_with("io");
    let of: Vec<(&String, &String)> = (b.roles.iter())
        .filter(|(role, line)| {
            wireskein_core::named::told(b.protocol, line)
                .is_some_and(|said| said != role.as_str() && !(data(role) && matches!(said, "mosi" | "miso")))
        })
        .collect();
    if of.is_empty() {
        return;
    }
    let roles: Vec<Value> = of.iter().map(|(r, l)| json!({"line": l, "role": r})).collect();
    out.push(Found {
        kind: "names_crossed",
        level: NOTE,
        claim: b.i,
        lines: of.iter().map(|x| x.1.clone()).collect(),
        s: 0,
        e: (n - 1).max(0),
        more: json!({"roles": roles}),
    });
}

/// What a known part tells of itself: a clock, that it had stopped since it was set (`time_lost`: the time it tells is
/// not the right one), and a sensor whose every value is 0, that it was not woken (`asleep`). Each once for the part,
/// until it is written to.
fn part_says(b: &Bus, out: &mut Vec<Found>) {
    for d in items(b.lay, "devices") {
        let mut told: Option<&str> = None;
        for m in d["messages"].as_array().into_iter().flatten() {
            if !m["write"].is_null() {
                told = None;
            }
            let kind = match m {
                m if m["stopped"] == json!(true) => "time_lost",
                m if m["asleep"] == json!(true) => "asleep",
                _ => continue,
            };
            if told.replace(kind) == Some(kind) {
                continue;
            }
            out.push(Found {
                kind,
                level: WARN,
                claim: b.i,
                lines: b.roles.values().cloned().collect(),
                s: tick(m, "s"),
                e: tick(m, "e"),
                more: json!({"device": d["device"], "addr": d["evidence"]["address"]}),
            });
        }
    }
}

/// Of an ADS1115 or an ADS1015: a result read sooner after it was told to measure than a measurement takes
/// (`too_early`). What is read is then the one before, of another input as may be. A twelve-bit ADS1015 is the faster
/// one: told by its results, whose last four bits are always 0.
fn too_early(b: &Bus, rate: f64, out: &mut Vec<Found>) {
    let ads = |d: &&Value| d["device"].as_str().is_some_and(|x| x.starts_with("ADS1115"));
    for d in items(b.lay, "devices").iter().filter(ads) {
        let messages = || d["messages"].as_array().into_iter().flatten();
        let word = |m: &Value| u16::from_str_radix(m["value"].as_str().unwrap_or(""), 16).unwrap_or(0);
        let twelve = messages()
            .filter(|m| m["read"] == "conversion")
            .all(|m| word(m) & 15 == 0);
        // (since when it measures, how long that takes, what; and what the measurement before was of)
        let mut now: Option<(i64, f64, u16)> = None;
        let mut before: Option<u16> = None;
        for m in messages() {
            if m["write"] == "config" {
                let v = word(m);
                if v & 0x8000 != 0 || v & 0x100 == 0 {
                    let per_s = ADS_RATES[twelve as usize][v as usize >> 5 & 7];
                    now = Some((tick(m, "e"), 1.0 / per_s, v & INPUT_AND_RANGE));
                }
            } else if m["read"] == "config" && word(m) & 0x8000 != 0 {
                before = now.take().map(|n| n.2).or(before);
            } else if m["read"] == "conversion"
                && let Some((since, takes, of)) = now
            {
                let waited = (tick(m, "s") - since) as f64 / rate;
                if waited >= takes * ADS_CLOCK {
                    (now, before) = (None, Some(of));
                    continue;
                }
                out.push(Found {
                    kind: "too_early",
                    level: if before == Some(of) { WARN } else { ERROR },
                    claim: b.i,
                    lines: b.roles.values().cloned().collect(),
                    s: tick(m, "s"),
                    e: tick(m, "e"),
                    more: json!({"device": d["device"], "addr": d["evidence"]["address"],
                                 "waited_s": waited, "takes_s": takes}),
                });
            }
        }
    }
}

/// How many measurements a second an ADS1115 makes, and an ADS1015, by the setting (its bits 5 to 7).
const ADS_RATES: [[f64; 8]; 2] = [
    [8.0, 16.0, 32.0, 64.0, 128.0, 250.0, 475.0, 860.0],
    [128.0, 250.0, 490.0, 920.0, 1600.0, 2400.0, 3300.0, 3300.0],
];
const ADS_CLOCK: f64 = 0.9; // (its own clock may be a tenth fast)
const INPUT_AND_RANGE: u16 = 0x7E00;

/// Of a memory on I2C: the writings that went past the end of its page (`page_wrap`), as what is read back tells, those
/// it did not take (`not_kept`), and the addresses not answered while it wrote.
fn memory(b: &Bus, out: &mut Vec<Found>) {
    for d in items(b.lay, "devices")
        .iter()
        .filter(|d| !d["evidence"]["pointer_bytes"].is_null())
    {
        let ev = &d["evidence"];
        for m in d["messages"].as_array().into_iter().flatten() {
            if m["command"] == "BUSY" {
                let of = |f: &&mut Found| (f.kind, f.claim) == ("no_answer", b.i) && f.more["addr"] == ev["address"];
                for f in out.iter_mut().filter(of) {
                    if (tick(m, "s")..tick(m, "e")).contains(&f.s) {
                        f.more["writing"] = json!(true);
                    }
                }
            }
            if m["not_kept"] == json!(true) {
                out.push(Found {
                    kind: "not_kept",
                    level: ERROR,
                    claim: b.i,
                    lines: b.roles.values().cloned().collect(),
                    s: tick(m, "s"),
                    e: tick(m, "e"),
                    more: json!({"addr": ev["address"], "at": m["write"]}),
                });
            }
            if m["past_page"].is_null() {
                continue;
            }
            out.push(Found {
                kind: "page_wrap",
                level: ERROR,
                claim: b.i,
                lines: b.roles.values().cloned().collect(),
                s: tick(m, "s"),
                e: tick(m, "e"),
                more: json!({"addr": ev["address"], "page": ev["page"], "bytes": m["past_page"], "at": m["lands_at"]}),
            });
        }
    }
}

/// What came with a checksum that does not hold (`bad_checksum`), where a bus's frames have one each.
fn checksums(b: &Bus, out: &mut Vec<Found>) {
    let (layer, field) = match b.protocol {
        "lin" | "j1850" | "dshot" => ("frames", "ok"),
        "dcc" => ("packets", "ok"),
        "ir_nec" => ("frames", "cmd_ok"),
        "dht" => ("readings", "checksum_ok"),
        "onewire" => ("resets", "checksum_ok"),
        _ => return,
    };
    for m in items(b.lay, layer).iter().filter(|m| m[field] == false) {
        out.push(Found {
            kind: "bad_checksum",
            level: ERROR,
            claim: b.i,
            lines: b.roles.values().cloned().collect(),
            s: tick(m, "s"),
            e: tick(m, "e"),
            more: json!({}),
        });
    }
}

/// A 1-Wire bus's resets that no device answers (`no_device`), and a thermometer's temperature that is the one it has
/// before its first conversion (`power_on_value`: 85 degrees).
fn onewire(b: &Bus, out: &mut Vec<Found>) {
    for m in items(b.lay, "resets") {
        let (kind, level, more) = if m["presence"] == false {
            ("no_device", ERROR, json!({}))
        } else if m["values"][0]["value"] == 85.0 {
            ("power_on_value", WARN, json!({"value": 85}))
        } else {
            continue;
        };
        out.push(Found {
            kind,
            level,
            claim: b.i,
            lines: b.roles.values().cloned().collect(),
            s: tick(m, "s"),
            e: tick(m, "e"),
            more,
        });
    }
}

/// What a radio receiver says of its own link in SBUS: `rc_failsafe` (it hears its transmitter no more and sends what
/// it was told to send then) and `rc_lost` (frames it did not hear), the frames next to each other once.
fn receiver(b: &Bus, out: &mut Vec<Found>) {
    let of = |m: &Value| match () {
        _ if m["failsafe"] == true => Some(("rc_failsafe", ERROR)),
        _ if m["lost"] == true => Some(("rc_lost", WARN)),
        _ => None,
    };
    for run in items(b.lay, "rc").chunk_by(|a, z| of(a) == of(z)) {
        let Some((kind, level)) = of(&run[0]) else { continue };
        out.push(Found {
            kind,
            level,
            claim: b.i,
            lines: b.roles.values().cloned().collect(),
            s: tick(&run[0], "s"),
            e: tick(&run[run.len() - 1], "e"),
            more: json!({"frames": run.len()}),
        });
    }
}

/// The sentences in which a GPS says that it has no position yet (`no_fix`), one after another as one; `in_view`: how
/// many satellites it says it sees, of all its systems.
fn gps(b: &Bus, out: &mut Vec<Found>) {
    let mut searching: Option<Found> = None;
    let mut seen: BTreeMap<String, i64> = BTreeMap::new();
    for m in items(b.lay, "nmea") {
        let said = |k: &str| m[k].as_str().unwrap_or("");
        let (kind, text) = (said("text").get(..3).unwrap_or(""), said("text"));
        if kind == "GSV" {
            let mut f = said("sentence").split(',');
            if let (Some(who), Some(n)) = (f.next(), f.nth(2).and_then(|n| n.parse().ok())) {
                seen.insert(who.into(), n);
            }
        }
        if !["GGA", "RMC", "GSA"].contains(&kind) {
            // (a sentence of neither: it may be between two that say so)
        } else if text.contains("no fix") {
            let f = searching.get_or_insert_with(|| Found {
                kind: "no_fix",
                level: NOTE,
                claim: b.i,
                lines: b.roles.values().cloned().collect(),
                s: tick(m, "s"),
                e: 0,
                more: json!({}),
            });
            f.e = tick(m, "e");
        } else {
            out.extend(searching.take());
        }
        if let Some(f) = &mut searching
            && !seen.is_empty()
        {
            f.more["in_view"] = json!(seen.values().sum::<i64>());
        }
    }
    out.extend(searching);
}

/// The ends of an HX711's 24 bits: what it gives for a voltage past them.
const FULL: [i64; 2] = [-0x80_0000, 0x7f_ffff];

/// An HX711's readings that are none: its clock held high so long inside one that the chip turned off (`chip_off`, on
/// the clock's own high), and those at an end of its range (`out_of_range`: the sensor's wires off or crossed, too much
/// weight).
fn scale(b: &Bus, lines: &[Line], rate: f64, out: &mut Vec<Found>) {
    let Some(clk) = b.roles.get("clk") else { return };
    // (of several chips on one clock, each has its own line)
    let line_of = |r: &Value| r["pin"].as_str().map(String::from).or(b.roles.get("data").cloned());
    let mut told = -1;
    let edges = lines.iter().find(|l| &l.name == clk).map_or(&[][..], |l| &l.edges);
    for r in items(b.lay, "readings") {
        let (s, e) = (tick(r, "s"), tick(r, "e"));
        if r["ok"] == false {
            // (once for the chips of one clock)
            if s == std::mem::replace(&mut told, s) {
                continue;
            }
            // (the reading starts at a rise)
            let from = edges.partition_point(|&x| x < s);
            let highs = edges[from..].as_chunks::<2>().0.iter().take_while(|w| w[1] <= e);
            let Some(w) = highs.max_by_key(|w| w[1] - w[0]) else {
                continue;
            };
            out.push(Found {
                kind: "chip_off",
                level: ERROR,
                claim: b.i,
                lines: vec![clk.clone()],
                s: w[0],
                e: w[1],
                more: json!({"bit": r["off_at"], "high_ns": ((w[1] - w[0]) as f64 / rate * 1e9).round(), "limit_ns": 60000.0}),
            });
        } else if r["value"].as_i64().is_some_and(|v| FULL.contains(&v)) {
            out.push(Found {
                kind: "out_of_range",
                level: WARN,
                claim: b.i,
                lines: line_of(r).into_iter().collect(),
                s,
                e,
                more: json!({"value": r["value"]}),
            });
        }
    }
}

/// An LED's output beside its input: the first LED keeps three bytes and sends the rest on. Where what it sends is
/// nearly what it was sent, the LEDs that get something else are named (the input read wrong).
fn leds(buses: &[Bus], rate: f64, out: &mut Vec<Found>) {
    let strips: Vec<&Bus> = buses.iter().filter(|b| b.protocol == "rgb_led").collect();
    let name = |b: &Bus| b.roles.values().next().cloned().unwrap_or_default();
    for a in &strips {
        for z in &strips {
            if a.i == z.i {
                continue;
            }
            let bit = z.params.get("bit_s").and_then(|x| x.as_f64()).unwrap_or(1.25e-6) * rate;
            for f in items(z.lay, "frames") {
                let sent = items(a.lay, "frames")
                    .iter()
                    .find(|g| tick(g, "s") < tick(f, "s") && tick(f, "s") < tick(g, "e"));
                let (Some(sent), Some(got)) = (sent.and_then(|g| g["data"].as_str()), f["data"].as_str()) else {
                    continue;
                };
                let Some(sent) = sent.get(6..).filter(|s| s.len() == got.len() && got.len() >= 12) else {
                    continue;
                };
                let each = |s: &str| -> Vec<u32> {
                    (0..s.len() / 6)
                        .filter_map(|k| u32::from_str_radix(s.get(6 * k..6 * k + 6)?, 16).ok())
                        .collect()
                };
                let (sent, got) = (each(sent), each(got));
                let wrong: u32 = sent.iter().zip(&got).map(|(x, y)| (x ^ y).count_ones()).sum();
                // (one in ten bits and less: another strip's data is no such copy)
                if wrong == 0 || wrong as usize * 10 > 24 * got.len() {
                    continue;
                }
                for (k, (x, y)) in sent.iter().zip(&got).enumerate().filter(|(_, (x, y))| x != y) {
                    let s = tick(f, "s") as f64 + k as f64 * 24.0 * bit;
                    out.push(Found {
                        kind: "led_changed",
                        level: ERROR,
                        claim: z.i,
                        lines: vec![name(a), name(z)],
                        s: s.round() as i64,
                        e: (s + 24.0 * bit).round() as i64,
                        more: json!({"led": k + 2, "sent": format!("{x:06x}"), "got": format!("{y:06x}")}),
                    });
                }
            }
        }
    }
}

/// What analyze finds worth a look (docs/analysis-format.md §4.2), in words (Python's `summary.FOUND`).
pub const NAMES: [(&str, &str); 62] = [
    ("clock_stretch", "clock stretch"),
    ("no_answer", "no answer"),
    ("address_busy", "no answer this time"),
    ("address_scan", "address scan"),
    ("data_nak", "byte not taken"),
    ("sda_held", "SDA held low"),
    ("scl_held", "SCL held low"),
    ("clock_stopped", "clock stopped"),
    ("spike", "thin pulse"),
    ("bounce", "bouncing edge"),
    ("speed_off", "speed off"),
    ("inverted", "rests low (inverted)"),
    ("uneven_bits", "edges late one way"),
    ("bad_character", "bad stop bit or parity"),
    ("break", "break"),
    ("error_frame", "error frame"),
    ("no_ack", "not acknowledged"),
    ("bad_frame", "broken frame"),
    ("led_changed", "LED colour changed"),
    ("led_paused", "paused in the middle"),
    ("led_timing", "LED pulse out of range"),
    ("modbus_refused", "Modbus request refused"),
    ("modbus_no_answer", "Modbus request not answered"),
    ("lin_no_answer", "LIN header not answered"),
    ("nobody_answers", "nobody ever answers"),
    ("bad_checksum", "checksum wrong"),
    ("never_right", "every checksum wrong: two parts of one address?"),
    ("page_wrap", "written past the end of a memory's page"),
    ("not_kept", "written to a memory that kept what it had"),
    ("too_early", "read before the measurement was over"),
    ("time_lost", "a clock that had stopped: its time is not right"),
    ("asleep", "every value 0: a sensor not woken yet"),
    ("not_measured", "a value from before the first measurement"),
    (
        "not_calibrated",
        "current 0 with a voltage across the shunt: no calibration",
    ),
    ("still_off", "used while it is turned off"),
    ("no_line_end", "AT command without its line end"),
    ("names_crossed", "lines read in other roles than their names say"),
    ("ten_bit_address", "perhaps an address of ten bits"),
    ("no_device", "no device answers the reset"),
    ("power_on_value", "85 degrees, the value at power-on"),
    ("rc_failsafe", "receiver in failsafe"),
    ("rc_lost", "radio frames lost"),
    ("no_fix", "GPS without a position yet"),
    ("chip_off", "clock high too long, chip off"),
    ("out_of_range", "at the end of its range"),
    ("id_no_answer", "no answer to 9F"),
    ("cs_each_byte", "CS let go after every byte"),
    ("odd_clocks", "clocks not in whole bytes"),
    ("low_high", "high level low"),
    ("high_low", "low level high"),
    ("slow_rise", "slow rise"),
    ("short_setup", "data late before the clock"),
    ("ringing", "ringing"),
    ("not_read", "read badly or not at all"),
    ("contact_bounce", "bouncing contact"),
    ("no_echo", "no echo came back"),
    ("both_on", "both halves of a bridge on at once"),
    ("odd_pulse", "a pulse unlike the others"),
    ("enable_early", "a driver let go before the last character is out"),
    ("dir_late", "DIR changes just before a step"),
    ("supply_dip", "the supply falls"),
    ("floating", "moves with the mains: driven by nothing?"),
];

/// A kind of finding in words ("thin pulse"; one of a later version: as it is).
pub fn name(kind: &str) -> &str {
    NAMES.iter().find(|x| x.0 == kind).map_or(kind, |x| x.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_level_of_a_shared_line_is_of_the_bus_that_talks_there() {
        let lay = |s: i64, e: i64| {
            json!({"transfers": [{"s": s, "e": e}]})
                .as_object()
                .cloned()
                .unwrap_or_default()
        };
        let (one, other, none) = (lay(0, 100), lay(200, 300), BTreeMap::new());
        let bus = |i, lay| Bus {
            i,
            protocol: "spi",
            roles: &none,
            params: lay,
            lay,
        };
        let buses = [bus(0, &one), bus(1, &other)];
        let low = |claim, s, e| Found {
            kind: "high_low",
            level: WARN,
            claim,
            lines: vec!["MISO".into()],
            s,
            e,
            more: json!({}),
        };
        let told = |s, e| {
            let mut out = vec![low(0, s, e), low(1, s, e)];
            where_it_talks(&buses, &mut out);
            out.iter().map(|f| f.claim).collect::<Vec<_>>()
        };
        assert_eq!(told(210, 220), [1]);
        // (while neither talks: of both)
        assert_eq!(told(120, 180), [0, 1]);
    }
}
