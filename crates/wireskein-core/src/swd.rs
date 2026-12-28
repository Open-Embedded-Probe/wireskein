//! ARM SWD (Python's `decl/swd.toml`): SWCLK and SWDIO, SWDIO read at SWCLK's rises; packets found anywhere in a
//! burst: a request (start 1, APnDP, RnW, A[2:3], even parity, stop 0, park 1), a turnaround, an ACK (OK, WAIT,
//! FAULT), and on OK 32 data bits with their even parity (a turnaround around them as the direction asks).

use crate::Candidate;
use crate::kernels::{deglitch, median};
use crate::sync::{bursts, edges_to};
use crate::view::{Channel, View};
use serde_json::{Value, json};

pub const EVIDENCE_BITS: f64 = 8.0;
pub const LOST: f64 = 0.5; // packets answered where no target answers (`after_resets`), over this share: down to 0.05
pub const SELECTED: f64 = 0.5; // packets a chip select frames keep this share of their score

// A debugger's try to connect that no target answers (ADIv5 / ADIv6): a line reset (50 ones or more, then zeros), the
// first read a target takes after it (DPIDR), and an ACK of three ones, the line's pull-up: no target drove it. Before
// the first there may be the switch from JTAG (16 bits, 0xE79E LSB first) between two line resets. A request alone, with
// three ones after it, is little; behind a line reset it is a debugger's.
pub const RESET_ONES: usize = 50;
pub const SWITCH_ONES: usize = 8; // before the switch: a line reset's, or its last ones where the capture begins
const DPIDR: [u8; 8] = [1, 0, 1, 0, 0, 1, 0, 1]; // start, DP, R, A 00, parity, stop, park
/// The most a connection scores that is one read of DPIDR answered and nothing else, and the share of the bus's bits it
/// has to be.
pub const MET_ONCE: f64 = 0.8;
pub const MET_ALL: f64 = 0.9;
const SWITCH: [u8; 16] = [0, 1, 1, 1, 1, 0, 0, 1, 1, 1, 1, 0, 0, 1, 1, 1];
pub const TRY_BITS: usize = 11; // the request and the ACK

// SWDIO has two drivers: the host's bits change at SWCLK's fall, the target's at its rise. Where the two are about as
// many, how the line keeps to one phase of the clock says little (an ST-Link's, an FTDI adapter's: 0.3-0.5): packets
// that hold nearly every bit of the bus say it instead.
pub const SURE: f64 = 0.98; // a reading of this score is not tried another way
pub const MIN_PERIOD: f64 = 4.0; // ticks: a faster clock is aliased, its bits lost (an SD card's at 25 MHz and 50 MS/s)
pub const FILLED: f64 = 0.9; // of the bits that carry something, the share the packets hold ...
pub const FILLING: usize = 6; // ... and how many of them were answered OK, their data passing its parity

/// (The reads of DPIDR no target answers, as packets; the switches from JTAG) of a clock's bits, all its bursts in one:
/// a clock may stop between the line reset and the request.
fn tries(bits: &[u8], t: &[i64]) -> (Vec<Value>, usize) {
    let (mut out, mut switches) = (vec![], 0usize);
    let mut a = 0usize;
    while a < bits.len() {
        let end = |from: usize| from + bits[from..].iter().take_while(|&&b| b == bits[from]).count();
        let z = end(a);
        if bits[a] == 1 && z - a >= SWITCH_ONES && z < bits.len() {
            let on = z + 13; // (the switch's last three ones begin the next line reset)
            let p = end(z);
            if bits[z..].starts_with(&SWITCH) && bits[on..].iter().take_while(|&&b| b == 1).count() >= RESET_ONES {
                switches += 1;
            } else if z - a < RESET_ONES {
                // (no line reset)
            } else if bits[p..].starts_with(&DPIDR) && bits.get(p + 9..p + 12).is_some_and(|k| k == [1, 1, 1]) {
                out.push(
                    json!({"s": t[p], "e": t[p + 11], "apndp": "DP", "rnw": "R", "a": 0, "ack": "NONE", "data": null,
                           "answered": false}),
                );
            }
        }
        a = z;
    }
    (out, switches)
}

fn lsb(b: &[u8]) -> u64 {
    b.iter().enumerate().fold(0u64, |a, (i, &x)| a | ((x as u64) << i))
}

/// The packets in one burst's bits: (packets, bits of evidence their checks hold, bits they cover, each packet's bits).
fn packets(bits: &[u8], t: &[i64]) -> (Vec<Value>, f64, usize, Vec<Vec<u8>>) {
    let (mut out, mut info, mut covered, mut keys) = (vec![], 0.0, 0usize, vec![]);
    let mut i = 0usize;
    while i + 12 <= bits.len() {
        let h = &bits[i..i + 8];
        let par = (h[1] + h[2] + h[3] + h[4]) & 1;
        if !(h[0] == 1 && h[6] == 0 && h[7] == 1 && h[5] == par) {
            i += 1;
            continue;
        }
        let ack = lsb(&bits[i + 9..i + 12]);
        if ![1, 2, 4].contains(&ack) {
            i += 1;
            continue;
        }
        let (apndp, rnw, a) = (h[1], h[2], lsb(&h[3..5]));
        let mut j = i + 12;
        let mut data = Value::Null;
        // the request's start, stop, park and parity, the ACK's code: 4 + 2 bits
        info += 6.0;
        if ack == 1 {
            if rnw == 0 {
                j += 1; // the turnaround back to the host before its data
            }
            if j + 33 > bits.len() {
                break;
            }
            let d = lsb(&bits[j..j + 32]);
            let dp = bits[j + 32];
            if (d.count_ones() as u8 & 1) != dp {
                i += 1;
                info -= 6.0;
                continue;
            }
            info += 1.0;
            data = json!(d);
            j += 33 + rnw as usize;
        } else {
            j += 1;
        }
        out.push(
            json!({"s": t[i], "e": t[(j - 1).min(t.len() - 1)], "apndp": if apndp == 1 { "AP" } else { "DP" },
                        "rnw": if rnw == 1 { "R" } else { "W" }, "a": a,
                        "ack": match ack { 1 => "OK", 2 => "WAIT", _ => "FAULT" }, "data": data}),
        );
        keys.push(bits[i..j.min(bits.len())].to_vec());
        covered += j - i;
        i = j;
    }
    (out, info, covered, keys)
}

/// The bits of a burst that carry something: those outside runs of 8 or more equal bits (the host's idle clocks, a
/// line reset's ones).
fn active(bits: &[u8]) -> usize {
    let mut n = 0usize;
    let mut i = 0usize;
    while i < bits.len() {
        let mut j = i;
        while j < bits.len() && bits[j] == bits[i] {
            j += 1;
        }
        if j - i < 8 {
            n += j - i;
        }
        i = j;
    }
    n
}

/// The share of the packets answered right behind a line reset (50 ones or more, then zeros or none) that are no read of
/// DPIDR, the only one a target answers there: another bus's bytes, FFs between them (an SD card on SPI; Python's
/// `swd_connect.after_resets`).
fn after_resets(bits: &[u8], t: &[i64], packets: &[Value]) -> f64 {
    let lost = packets
        .iter()
        .filter(|p| {
            let i = t.partition_point(|&x| x < p["s"].as_i64().unwrap_or(0));
            let ones = bits[..i].iter().rev().skip_while(|&&b| b == 0).take_while(|&&b| b == 1);
            let id = p["apndp"] == "DP" && p["rnw"] == "R" && p["a"] == 0;
            !id && ones.take(RESET_ONES).count() == RESET_ONES
        })
        .count();
    lost as f64 / packets.len().max(1) as f64
}

/// SWDIO's level just before each rise: what the host latches, wherever the target drives its next bit from the rise
/// itself (its changes on the rise's own sample) and the host its own from the fall.
fn before(dio: &Channel, rises: &[i64]) -> Vec<u8> {
    let mut j = 0usize;
    rises
        .iter()
        .map(|&x| {
            while j < dio.edges.len() && dio.edges[j] < x {
                j += 1;
            }
            dio.initial ^ (j as u8 & 1)
        })
        .collect()
}

/// A debugger's connections a target answered, so short that each is one packet: every packet a read of DPIDR behind a
/// line reset, the same target's.
fn met(bits: &[u8], t: &[i64], packets: &[Value]) -> bool {
    let one = |p: &Value| {
        let i = t.partition_point(|&x| x < p["s"].as_i64().unwrap_or(0));
        let ones = bits[..i].iter().rev().skip_while(|&&b| b == 0).take_while(|&&b| b == 1);
        bits[i..].starts_with(&DPIDR) && p["ack"] == "OK" && ones.take(RESET_ONES).count() == RESET_ONES
    };
    !packets.is_empty() && packets.iter().all(|p| p["data"] == packets[0]["data"] && one(p))
}

/// The tries nobody answered, and the connections a target did, in time order.
fn connections(nobody: Vec<Value>, answered: Vec<Value>, met: bool) -> Vec<Value> {
    let mut found = nobody;
    if met {
        found.extend(answered);
        found.sort_by_key(|p| p["s"].as_i64().unwrap_or(0));
    }
    found
}

/// One reading of the two lines: SWCLK as it is (`as_is`: a clock with runs of a sample of its own) or with its short
/// pulses out, SWDIO read as it settles at each rise or just before it (`early`).
fn read(view: &View, clk: &Channel, dio: &Channel, as_is: bool, early: bool) -> Option<Candidate> {
    if clk.edges.len() < 24 {
        return None;
    }
    let d: Vec<f64> = clk.edges.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
    let half = median(&d);
    let k = ((0.3 * half) as i64).max(2);
    let ce = if as_is {
        clk.edges.to_vec()
    } else {
        deglitch(clk.edges, k)
    };
    let de = deglitch(dio.edges, k);
    let cc = Channel::new(clk.name, clk.initial, &ce);
    let dc = Channel::new(dio.name, dio.initial, &de);
    let kept = crate::sync::keeping(&de, &cc) >= 0.5;
    let rises = edges_to(&cc, 1);
    // (from rise to rise: a clock's lows may be shorter than its highs)
    let period = median(&rises.windows(2).map(|w| (w[1] - w[0]) as f64).collect::<Vec<_>>());
    if period < MIN_PERIOD {
        return None;
    }
    // SWDIO at each rise as the host latches it: where the target drives its bits on the rise itself (its changes
    // on the rise's own sample, a share of them), the level before (`clocked::sample`, Python's sync_bits)
    let settled = crate::clocked::sample(dc.initial, &de, &rises, &edges_to(&cc, 0));
    let sampled = if early { before(&dc, &rises) } else { settled.clone() };
    if early && sampled == settled {
        return None; // (read so already)
    }
    let (nobody, switches) = tries(&sampled, &rises);
    let (mut all, mut info, mut clocked, mut covered, mut busy) = (vec![], 0.0, 0usize, 0usize, 0usize);
    let mut keys: Vec<Vec<u8>> = vec![];
    for (a, b) in bursts(&ce) {
        let lo = rises.partition_point(|&x| x < a);
        let hi = rises.partition_point(|&x| x <= b);
        let t = &rises[lo..hi];
        clocked += t.len();
        let bits: Vec<u8> = sampled[lo..hi].to_vec();
        let (p, i, c, k) = packets(&bits, t);
        all.extend(p);
        keys.extend(k);
        info += i;
        covered += c;
        busy += active(&bits);
    }
    let mut params = serde_json::Map::new();
    params.insert("clock_hz".into(), json!(view.rate / period));
    let mut evidence = serde_json::Map::new();
    let done = |score: f64, params, evidence, packets: Vec<Value>| Candidate {
        protocol: "swd".into(),
        roles: [
            ("swclk".to_string(), clk.name.to_string()),
            ("swdio".to_string(), dio.name.to_string()),
        ]
        .into(),
        score,
        alt: None,
        params,
        evidence,
        layers: crate::claim::raw(serde_json::to_string(&json!({ "packets": packets })).unwrap()),
    };
    // a bus of SWD is its packets (and idle clocks, line resets): a long burst of other bits holds a few packets by
    // chance anywhere it is searched, and leaves most of its bits to no packet
    let coverage = (covered as f64 / busy.max(1) as f64).min(1.0);
    let sound = all.iter().filter(|p| p["ack"] == "OK").count();
    let kept = kept || (coverage >= FILLED && sound >= FILLING);
    let met = met(&sampled, &rises, &all);
    let known = TRY_BITS * nobody.len() + SWITCH.len() * switches + if met { covered } else { 0 };
    // (that read alone, no switch before it: only where it is all there is, its value a DPIDR's, whose bit 0 is 1)
    let answered = if met { all.len() } else { 0 };
    let once = met
        && all.len() == 1
        && nobody.is_empty()
        && switches == 0
        && known as f64 >= MET_ALL * busy as f64
        && all[0]["data"].as_u64().is_some_and(|d| d & 1 == 1);
    let alone = if once {
        MET_ONCE * (1.0 - 0.5f64.powf(known as f64 / EVIDENCE_BITS))
    } else if (nobody.is_empty() && !met) || nobody.len() + switches + answered < 2 {
        0.0
    } else {
        (1.0 - 0.5f64.powf(known as f64 / EVIDENCE_BITS)) * (known as f64 / busy.max(1) as f64).min(1.0)
    };
    let only_tries = |evidence: &mut serde_json::Map<String, Value>| {
        evidence.insert("tries".into(), json!(nobody.len()));
        evidence.insert("switches".into(), json!(switches));
    };
    if !kept || all.len() < 2 {
        // (how SWDIO keeps to the clock is not asked of a debugger's tries: a line that rests for most of them has few
        // changes to tell it by)
        if alone <= 0.0 {
            return None;
        }
        only_tries(&mut evidence);
        return Some(done(alone, params, evidence, connections(nobody, all, met)));
    }
    // a periodic line read as packets repeats one packet; real traffic varies (Python's declarative `degenerate` term:
    // the share of the commonest packet, every field of it - request, ACK, data and the bits between - down to 0.05 as
    // it goes from a half to all; rust plan notes §79: the demo device's counter, D3 the clock D1 / 4, read as one
    // DP write of FAULT again and again and confirmed, where the data words alone, none, said nothing)
    let degenerate = {
        let mut c = std::collections::HashMap::new();
        for k in &keys {
            *c.entry(k).or_insert(0usize) += 1;
        }
        let top = c.values().max().copied().unwrap_or(0) as f64 / keys.len().max(1) as f64;
        if top <= 0.5 {
            1.0
        } else {
            (1.0 - (top - 0.5) / 0.5).max(0.05)
        }
    };
    // and SWDIO no clock divided (its runs of one length for each level, a bit the median between rises: crosstalk
    // breaks a counter's repeated packet into others, which degenerate does not see; Python's declarative term
    // `divided`, rust plan notes §80)
    let divided = crate::kernels::divided(&de, period, view.channel(dio.name).map(|c| c.edges));
    // and packets a chip select frames are an SPI's bytes, read so by chance (an SD card's commands)
    let spans: Vec<(i64, i64)> = all
        .iter()
        .map(|p| (p["s"].as_i64().unwrap_or(0), p["e"].as_i64().unwrap_or(0)))
        .collect();
    let chosen = spans.len() >= 3 && crate::sync::selected(view, &spans, [clk.name, dio.name]);
    let framed = if chosen { SELECTED } else { 1.0 };
    // nor does a target answer anything but the DPIDR's read after a line reset
    let lost = after_resets(&sampled, &rises, &all);
    let framed = framed * (1.0 - (lost - LOST) / 0.4).clamp(0.05, 1.0);
    // (a scan tries many places, so each packet pays for those tried for it: the bits no packet holds and its own
    // start; Python's declarative scan the same)
    let n = all.len() as f64;
    let tried = busy.saturating_sub(covered) as f64 + n;
    let info = (info - n * (tried / n).max(1.0).log2()).max(0.0);
    let score = (1.0 - 0.5f64.powf(info / EVIDENCE_BITS)) * degenerate * coverage * divided * framed;
    if alone > score {
        // (a few packets read by chance in the switches and the tries)
        only_tries(&mut evidence);
        return Some(done(alone, params, evidence, connections(nobody, all, met)));
    }
    evidence.insert("packets".into(), json!(all.len()));
    evidence.insert("clocks".into(), json!(clocked));
    evidence.insert("coverage".into(), json!(coverage));
    evidence.insert("degenerate".into(), json!(degenerate));
    if chosen {
        evidence.insert("selected".into(), json!(SELECTED));
    }
    if lost > LOST {
        evidence.insert("after_resets".into(), json!(lost));
    }
    if divided < 1.0 {
        evidence.insert("divided".into(), json!(divided));
    }
    // the tries no target answered, among the packets of those it did
    let tick = |p: &Value, k: &str| p[k].as_i64().unwrap_or(0);
    for x in nobody {
        if all
            .iter()
            .all(|r| tick(&x, "e") < tick(r, "s") || tick(&x, "s") > tick(r, "e"))
        {
            all.push(x);
        }
    }
    all.sort_by_key(|p| tick(p, "s"));
    Some(done(score, params, evidence, all))
}

/// The better of a pair's readings: SWCLK as it is (where its runs of a sample are its own: a clock of a few samples a
/// period, an ST-Link's lows of one at 8 MS/s) and with its short pulses out, each read as SWDIO settles at the rises
/// and just before them.
fn best(view: &View, clk: &Channel, dio: &Channel) -> Option<Candidate> {
    let own = crate::slowat::own_short_runs(clk.edges);
    let mut best: Option<Candidate> = None;
    for as_is in [true, false] {
        for early in [false, true] {
            if (as_is && !own) || best.as_ref().is_some_and(|b| b.score >= SURE) {
                continue;
            }
            if let Some(c) = read(view, clk, dio, as_is, early)
                && best.as_ref().is_none_or(|b| c.score > b.score)
            {
                best = Some(c);
            }
        }
    }
    best
}

/// The SWD readings of a part: each clock of 24 changes or more with each other line keeping to it.
pub fn candidates(view: &View) -> Vec<Candidate> {
    let mut out = vec![];
    // each line as it is and with its pulses of a tick out (crosstalk, spikes: a clock's median half period taken
    // from them otherwise), each pair read on both, the better kept
    let quiet: Vec<Vec<i64>> = view.channels.iter().map(|c| deglitch(c.edges, 2)).collect();
    for (i, c) in view.channels.iter().enumerate() {
        for (j, d) in view.channels.iter().enumerate() {
            if c.name == d.name {
                continue;
            }
            // (the clock the line changing more, as it is or as it settles)
            let mut best = if d.edges.len() >= 4 && d.edges.len() <= c.edges.len() {
                self::best(view, c, d)
            } else {
                None
            };
            if (quiet[i].len() != c.edges.len() || quiet[j].len() != d.edges.len())
                && quiet[j].len() >= 4
                && quiet[j].len() <= quiet[i].len()
            {
                let (qc, qd) = (
                    Channel::new(c.name, c.initial, &quiet[i]),
                    Channel::new(d.name, d.initial, &quiet[j]),
                );
                if let Some(q) = self::best(view, &qc, &qd)
                    && best.as_ref().is_none_or(|b| q.score > b.score)
                {
                    best = Some(q);
                }
            }
            out.extend(best);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_counter_is_no_bus() {
        // the demo device's demo:counter: line k changes every 2^k samples (rust plan notes §79: D1 and D3 read as
        // SWD, one DP write of FAULT again and again, confirmed; D3..D11 as I2S, SD the bit clock / 2)
        let n = 1i64 << 14;
        let edges: Vec<Vec<i64>> = (0..12).map(|k| (1i64 << k..n).step_by(1 << k).collect()).collect();
        for lines in [
            &[0usize, 1, 2, 3, 4, 5, 6, 7][..],
            &[1, 2, 3, 4],
            &[3, 5],
            &[2, 4, 6],
            &[3, 4, 5, 6, 7, 8, 9, 10, 11],
        ] {
            let names: Vec<String> = lines.iter().map(|k| format!("D{k}")).collect();
            let chans = lines
                .iter()
                .zip(&names)
                .map(|(&k, name)| Channel::new(name, 0, &edges[k]))
                .collect();
            let v = View::new(1e6, n, chans).unwrap();
            let sure: Vec<_> = crate::analyze(&v, &Value::Null)
                .into_iter()
                .filter(|c| c.verdict != "ambiguous")
                .map(|c| (c.protocol, c.roles))
                .collect();
            assert!(sure.is_empty(), "{lines:?}: {sure:?}");
        }
    }

    #[test]
    fn bounced_divided_lines_are_no_bus() {
        // lines dividing the sample clock by 7, 11 and 23, and a counter's, each with a bounce at a tenth of its
        // edges, were read as an LED string, a UART, SD's CMD (rust plan notes §80: divclk-27, 58, 142 + bounce;
        // Python's tests/test_divided_clock.py the same)
        use crate::kernels::tests::bounced;
        let n = 60_000i64;
        let sets: Vec<(f64, Vec<Vec<i64>>)> = vec![
            (
                4e6,
                [7i64, 11, 23]
                    .iter()
                    .map(|&k| {
                        let mut e = vec![];
                        let mut t = 0;
                        while t + k < n {
                            e.extend([t + k / 2, t + k]);
                            t += k;
                        }
                        bounced(&e, 10, 3)
                    })
                    .collect(),
            ),
            (
                2e6,
                (0..4usize)
                    .map(|k| bounced(&(8i64 << k..n).step_by(8 << k).collect::<Vec<_>>(), 10, k))
                    .collect(),
            ),
        ];
        for (rate, lines) in &sets {
            let names: Vec<String> = (0..lines.len()).map(|i| format!("D{i}")).collect();
            let chans = lines
                .iter()
                .zip(&names)
                .map(|(e, name)| Channel::new(name, 0, e))
                .collect();
            let v = View::new(*rate, n, chans).unwrap();
            let sure: Vec<_> = crate::analyze(&v, &Value::Null)
                .into_iter()
                // (sure: confirmed or likely, as Python's test reads them - an unknown framing is no protocol named)
                .filter(|c| c.verdict == "confirmed" || c.verdict == "likely")
                .map(|c| (c.protocol, c.roles))
                .collect();
            assert!(sure.is_empty(), "{rate}: {sure:?}");
        }
    }

    #[test]
    fn reads_a_debugger_no_target_answers() {
        // three tries: a line reset, the switch from JTAG, a line reset, DPIDR asked and 33 bits read, idle clocks
        for idle in [2usize, 8] {
            let mut bits: Vec<u8> = vec![];
            for _ in 0..3 {
                bits.extend([1; 51]);
                bits.extend(SWITCH);
                bits.extend([1; 51]);
                bits.extend(vec![0; idle]);
                bits.extend(DPIDR);
                bits.extend([1; 37]);
                bits.extend([0; 8]);
            }
            let (mut clk, mut dio, mut t, mut ld) = (vec![], vec![], 100i64, 1u8);
            for &x in &bits {
                if x != ld {
                    dio.push(t + 2);
                    ld = x;
                }
                clk.extend([t + 20, t + 40]);
                t += 40;
            }
            let v = View::new(
                1e6,
                t + 100,
                vec![Channel::new("SWCLK", 0, &clk), Channel::new("SWDIO", 1, &dio)],
            )
            .unwrap();
            let c = crate::analyze(&v, &Value::Null);
            assert_eq!(
                (c[0].protocol.as_str(), c[0].verdict.as_str()),
                ("swd", "confirmed"),
                "{c:?}"
            );
            let lay: Value = serde_json::from_str(c[0].layers.get()).unwrap();
            let p = lay["packets"].as_array().unwrap();
            assert!(p.len() == 3 && p.iter().all(|p| p["answered"] == false), "{lay}");
        }
    }

    #[test]
    fn reads_a_read_and_a_write() {
        // bits change after SWCLK's fall, read at its rise; 20 ticks a half period
        let mut bits: Vec<u8> = vec![];
        for (apndp, rnw, a, data) in [(0u8, 1u8, 0u8, 0x2BA0_1477u32), (1, 0, 1, 0x1234_5678)] {
            let par = (apndp + rnw + (a & 1) + ((a >> 1) & 1)) & 1;
            bits.extend([1, apndp, rnw, a & 1, (a >> 1) & 1, par, 0, 1]);
            bits.push(1); // turnaround
            bits.extend([1, 0, 0]); // ACK OK
            if rnw == 0 {
                bits.push(1);
            }
            bits.extend((0..32).map(|i| ((data >> i) & 1) as u8));
            bits.push((data.count_ones() & 1) as u8);
            if rnw == 1 {
                bits.push(1);
            }
            bits.extend([0; 8]);
        }
        let (mut clk, mut dio, mut t, mut ld) = (vec![], vec![], 100i64, 0u8);
        for &x in &bits {
            if x != ld {
                dio.push(t + 2);
                ld = x;
            }
            clk.push(t + 20);
            clk.push(t + 40);
            t += 40;
        }
        let v = View::new(
            1e6,
            t + 100,
            vec![Channel::new("SWCLK", 0, &clk), Channel::new("SWDIO", 0, &dio)],
        )
        .unwrap();
        let c = candidates(&v)
            .into_iter()
            .find(|c| c.roles["swclk"] == "SWCLK")
            .expect("an SWD reading");
        let lay: Value = serde_json::from_str(c.layers.get()).unwrap();
        assert_eq!(lay["packets"][0]["data"], json!(0x2BA0_1477u32));
        assert_eq!(lay["packets"][1]["apndp"], json!("AP"));
        assert_eq!(lay["packets"][1]["data"], json!(0x1234_5678u32));
    }
}
