//! What is worth a look in a part, found by itself (docs/analysis-format.md §4 `findings`): where a target held the
//! clock, who did not answer, a line held low, a thin pulse, an edge that bounced, a speed off the usual one, a frame
//! broken. Each tells its kind, how much it matters, the claim and lines it is on, its ticks, and its figures; the words
//! are the viewer's and the command line's (a document has none).
//!
//! Made from the claims after their verdicts, by rules anyone can check on the waveform. A rule keeps silent where the
//! recording cannot tell (too few samples in a bit); a claim that is only ambiguous is not looked at.

use crate::order;
use crate::volts::Volts;
use serde_json::{Map, Value, json};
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
struct Bus<'a> {
    i: usize,
    protocol: &'a str,
    claim: &'a wireskein_core::Claim,
    lay: Map<String, Value>,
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
    let buses: Vec<Bus> = claims
        .iter()
        .enumerate()
        .filter(|(_, c)| c.verdict != "ambiguous")
        .map(|(i, c)| Bus {
            i,
            protocol: &c.protocol,
            claim: c,
            lay: order::layers_without(&c.layers, order::sampled_layers(&c.protocol)),
        })
        .collect();
    let mut out = vec![];
    for b in &buses {
        match b.protocol {
            "i2c" => i2c(b, lines, n, &mut out),
            "uart" => uart(b, rate, n, &mut out),
            "can" => can(b, &mut out),
            _ => {}
        }
        if let Some(unit) = shortest(b, rate) {
            thin(b, lines, unit, &mut out);
        }
        levels(b, lines, volts, rate, &mut out);
    }
    leds(&buses, rate, &mut out);
    listed(out, window)
}

/// In time order, at most `MOST` of a kind on a claim, as the document has them.
fn listed(mut out: Vec<Found>, window: Option<(i64, i64)>) -> Vec<Value> {
    out.retain(|f| window.is_none_or(|(a, b)| f.e > a && f.s < b));
    out.sort_by_key(|f| (f.s, f.e, f.claim, f.kind));
    let mut seen = std::collections::BTreeMap::new();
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

/// The ticks of the shortest level the bus means: half a clock, a bit. None: not told.
fn shortest(b: &Bus, rate: f64) -> Option<f64> {
    let median = |mut v: Vec<f64>| (!v.is_empty()).then(|| crate::report::median(&mut v));
    match b.protocol {
        "i2c" => median(
            items(&b.lay, "transactions")
                .iter()
                .filter_map(|t| t["scl_low_ticks"].as_f64())
                .collect(),
        ),
        "uart" => b.claim.params.get("baud").and_then(|x| x.as_f64()).map(|x| rate / x),
        "can" => b.claim.params.get("bitrate").and_then(|x| x.as_f64()).map(|x| rate / x),
        _ => None,
    }
    .filter(|t| t.is_finite() && *t > 0.0)
}

/// Levels far shorter than any the bus means: a fifth of its shortest, on a line sampled finely enough to tell (ten
/// samples in one). A run of them that leaves the line where it was is a thin pulse (`spike`); one that leaves it at the
/// other level is an edge that crossed the threshold more than once (`bounce`).
fn thin(b: &Bus, lines: &[Line], unit: f64, out: &mut Vec<Found>) {
    for name in b.claim.roles.values() {
        let Some(l) = lines.iter().find(|l| &l.name == name) else {
            continue;
        };
        if unit < 10.0 * l.step.max(1) as f64 {
            continue;
        }
        let e = &l.edges;
        let short = |k: usize| (e[k + 1] - e[k]) as f64 * 5.0 < unit;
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
                claim: b.i,
                lines: vec![name.clone()],
                s: e[from],
                e: e[k],
                more: json!({"changes": changes}),
            });
            k += 1;
        }
    }
}

fn i2c(b: &Bus, lines: &[Line], n: i64, out: &mut Vec<Found>) {
    let line = |role: &str| {
        let name = b.claim.roles.get(role)?;
        lines.iter().find(|l| &l.name == name)
    };
    let (Some(scl), Some(sda)) = (line("scl"), line("sda")) else {
        return;
    };
    let ts = items(&b.lay, "transactions");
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
    nobody(b, ts, &both, out);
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

/// Addresses nobody answered: many of them one after another are a scan of the bus (one finding); one that answers
/// elsewhere in the recording was busy then; else nobody is there.
fn nobody(b: &Bus, ts: &[Value], both: &dyn Fn() -> Vec<String>, out: &mut Vec<Found>) {
    let naks: Vec<&Value> = ts.iter().filter(|t| t["addr_ack"] == json!(false)).collect();
    let answered: std::collections::BTreeSet<i64> = ts
        .iter()
        .filter(|t| t["addr_ack"] == json!(true))
        .map(|t| tick(t, "addr"))
        .collect();
    let silent: std::collections::BTreeSet<i64> = naks
        .iter()
        .map(|t| tick(t, "addr"))
        .filter(|a| !answered.contains(a))
        .collect();
    let scan = silent.len() >= 8;
    if scan && let (Some(first), Some(last)) = (naks.first(), naks.last()) {
        out.push(Found {
            kind: "address_scan",
            level: NOTE,
            claim: b.i,
            lines: both(),
            s: tick(first, "s"),
            e: tick(last, "e"),
            more: json!({"silent": silent.len(), "answered": answered}),
        });
    }
    for t in naks {
        let busy = answered.contains(&tick(t, "addr"));
        if scan && !busy {
            continue;
        }
        out.push(Found {
            kind: if busy { "address_busy" } else { "no_answer" },
            level: if busy { NOTE } else { ERROR },
            claim: b.i,
            lines: both(),
            s: tick(t, "s"),
            e: tick(t, "e"),
            more: json!({"addr": t["addr"], "rw": t["rw"]}),
        });
    }
}

fn uart(b: &Bus, rate: f64, n: i64, out: &mut Vec<Found>) {
    let Some(baud) = b.claim.params.get("baud").and_then(|x| x.as_f64()) else {
        return;
    };
    let chars = items(&b.lay, "chars");
    let line: Vec<String> = b.claim.roles.values().cloned().collect();
    let bits = b.claim.params.get("L").and_then(|x| x.as_f64()).unwrap_or(10.0);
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
    if b.claim.params.get("idle").and_then(|x| x.as_i64()) == Some(0) {
        whole("inverted", NOTE, json!({}));
    }
    for c in chars.iter().filter(|c| c["ok"] == json!(false)) {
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

fn can(b: &Bus, out: &mut Vec<Found>) {
    let line: Vec<String> = b.claim.roles.values().cloned().collect();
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
    for f in items(&b.lay, "errors") {
        add("error_frame", f, json!({"id": f["id"], "error": f["error"]}));
    }
    for f in items(&b.lay, "frames") {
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

/// What a bus's voltages tell that its bits do not: levels an input may not take, a rise slower than I2C allows, edges
/// that ring. One a line, where it is plainest.
fn levels(b: &Bus, lines: &[Line], volts: &Volts, rate: f64, out: &mut Vec<Found>) {
    // (a pair whose voltages are not logic levels)
    if ["can", "usb", "ethernet"].contains(&b.protocol) {
        return;
    }
    // an I2C clock's rate: from one of its changes to the next but one, the middle of them
    let clock_hz = || {
        let l = lines.iter().find(|l| Some(&l.name) == b.claim.roles.get("scl"))?;
        let mut p: Vec<f64> = l.edges.windows(3).map(|w| (w[2] - w[0]) as f64).collect();
        (!p.is_empty()).then(|| rate / crate::report::median(&mut p))
    };
    let round = |v: f64| (v * 100.0).round() / 100.0;
    for name in b.claim.roles.values() {
        let Some(f) = volts.get(name) else { continue };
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

/// An LED's output beside its input: the first LED keeps three bytes and sends the rest on. Where what it sends is
/// nearly what it was sent, the LEDs that get something else are named (the input read wrong).
fn leds(buses: &[Bus], rate: f64, out: &mut Vec<Found>) {
    let strips: Vec<&Bus> = buses.iter().filter(|b| b.protocol == "rgb_led").collect();
    let name = |b: &Bus| b.claim.roles.values().next().cloned().unwrap_or_default();
    for a in &strips {
        for z in &strips {
            if a.i == z.i {
                continue;
            }
            let bit = z.claim.params.get("bit_s").and_then(|x| x.as_f64()).unwrap_or(1.25e-6) * rate;
            for f in items(&z.lay, "frames") {
                let sent = items(&a.lay, "frames")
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
