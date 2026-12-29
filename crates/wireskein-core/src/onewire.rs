//! 1-Wire (Python's `pulsecode.onewire` and `analyzers/pulse.OneWirePlugin`): one line idle high, every pulse low. A
//! low of `reset_detect` or more is a reset, the next low inside the presence window after it a device's presence
//! pulse, every other low a slot (1 when shorter than `split`), LSB first. An Overdrive Skip / Match ROM at standard
//! speed puts the rest at overdrive, until a reset of standard length. The evidence: resets answered by presence
//! pulses, whole bytes after them, slots at the master's pace, bytes of more than one value.

use crate::Candidate;
use crate::kernels::{median, runs};
use crate::pulse::{best_of_line_views, candidate, hex, obj};
use crate::pulsecode::{degenerate, few, pulses, q, ticks_k, to_bytes, views};
use crate::view::{Channel, View};
use serde_json::{Map, Value, json};

struct Speed {
    name: &'static str,
    wait_max: f64,
    presence_max: f64,
    slot_min: f64,
    low_0_max: f64,
    low_1_min: f64,
    split: f64,
    reset_detect: f64,
}

const STANDARD: Speed = Speed {
    name: "standard",
    wait_max: 60e-6,
    presence_max: 240e-6,
    slot_min: 61e-6,
    low_0_max: 120e-6,
    low_1_min: 1e-6,
    split: 15e-6,
    reset_detect: 288e-6,
};
const OVERDRIVE: Speed = Speed {
    name: "overdrive",
    wait_max: 6e-6,
    presence_max: 24e-6,
    slot_min: 7e-6,
    low_0_max: 16e-6,
    low_1_min: 1e-6,
    split: 2e-6,
    reset_detect: 48e-6,
};
/// The commands a master opens with after a reset: Read, Match, Skip and Search ROM, Alarm Search, Resume, the two at
/// overdrive speed, and the DS1990's own Read ROM.
const RESET_S: f64 = 400e-6; // a reset of a line said to be 1-Wire, at least (480 us by the book)
const ROM: [u8; 9] = [0x33, 0x55, 0xCC, 0xF0, 0xEC, 0xA5, 0x3C, 0x69, 0x0F];
const OVERDRIVE_ROM: [u8; 2] = [0x3C, 0x69]; // Overdrive Skip ROM, Overdrive Match ROM
const OVERDRIVE_LOOK: usize = 8; // lows after such a command whose pace tells the switch
const PRESENCE: f64 = 2.0; // presence pulses seen: this many count as every reset answered
const UNOPENED: f64 = 0.7; // one reset alone and no command a master opens with after it: the score's part left
const ALONE: f64 = 0.75; // no presence pulse at all, but a command a master opens with after each reset: as many answered
const PACE: f64 = 0.25; // a slot period within this of the median keeps the master's pace

struct Reset {
    t: i64,
    e: i64,
    reset: i64,
    presence: bool,
    speed: Option<&'static str>,
    overdrive_after: bool,
    bits: Vec<u8>,
}

struct Read {
    resets: Vec<Reset>,
    low_0: Vec<f64>,
    low_1: Vec<f64>,
    slot: Vec<f64>,
}

fn sp(over: bool) -> &'static Speed {
    if over { &OVERDRIVE } else { &STANDARD }
}

fn decode(ch: &Channel, rate: f64, speed_over: bool) -> Read {
    let (st, w) = pulses(ch, 0);
    let mut r = Read {
        resets: vec![],
        low_0: vec![],
        low_1: vec![],
        slot: vec![],
    };
    let std_reset = STANDARD.reset_detect * rate;
    let mut mode = speed_over;
    let mut last: Option<(i64, i64)> = None;
    // the lows after the i-th at overdrive's pace (or of overdrive's widths with both bits among them)
    let paced_overdrive = |i: usize| -> bool {
        let (mut gaps, mut lows) = (vec![], vec![]);
        for j in i + 1..st.len().min(i + 1 + OVERDRIVE_LOOK) {
            if w[j] as f64 >= std_reset {
                break;
            }
            gaps.push((st[j] - st[j - 1]) as f64);
            lows.push(w[j] as f64 / rate);
        }
        if gaps.is_empty() {
            return false;
        }
        if median(&gaps) < STANDARD.slot_min * rate {
            return true;
        }
        lows.iter().all(|&l| l <= OVERDRIVE.low_0_max)
            && lows.iter().any(|&l| l < OVERDRIVE.split)
            && lows.iter().any(|&l| l >= OVERDRIVE.split)
    };
    for i in 0..st.len() {
        let (s, x) = (st[i], w[i]);
        let mut p = sp(mode);
        if x as f64 >= p.reset_detect * rate {
            if x as f64 >= std_reset {
                mode = speed_over;
                p = sp(mode);
            }
            r.resets.push(Reset {
                t: s,
                e: s + x,
                reset: x,
                presence: false,
                speed: (mode != speed_over).then_some(p.name),
                overdrive_after: false,
                bits: vec![],
            });
            last = None;
            continue;
        }
        let Some(cur) = r.resets.last_mut() else {
            continue;
        };
        let rel = cur.t + cur.reset;
        if !cur.presence
            && cur.bits.is_empty()
            && (s - rel) as f64 <= 2.0 * p.wait_max * rate
            && x as f64 >= p.split * rate
        {
            cur.presence = true;
            cur.e = s + x;
            continue;
        }
        let one = (x as f64) < p.split * rate;
        cur.bits.push(one as u8);
        // (to the least time its slot takes)
        cur.e = s + x.max((p.slot_min * rate) as i64);
        if mode == speed_over {
            if one {
                r.low_1.push(x as f64);
            } else {
                r.low_0.push(x as f64);
            }
            if let Some((ls, _)) = last
                && ((s - ls) as f64) < 4.0 * p.slot_min * rate
            {
                r.slot.push((s - ls) as f64);
            }
        }
        last = Some((s, x));
        if !mode && cur.bits.len() == 8 && OVERDRIVE_ROM.contains(&to_bytes(&cur.bits, true).0[0]) && paced_overdrive(i)
        {
            mode = true;
            last = None;
            cur.overdrive_after = true;
        }
    }
    r
}

pub const CHECKED: usize = 2; // resets with a CRC that holds, at least, for the lows' lengths to say nothing ...
pub const CHECKED_VALUES: usize = 5; // ... each with bytes of so many values

/// A view's reading at one speed: (score, its reading), or None.
fn score_of(r: &Read, n: i64, rate: f64) -> Option<f64> {
    let mut rs = r.resets.as_slice();
    // (what goes with the last reset cut by the recording's end)
    if let [before @ .., last] = rs
        && !before.is_empty()
        && (n - last.e) as f64 <= 4.0 * STANDARD.slot_min * rate
        && !(last.presence && !last.bits.is_empty() && last.bits.len().is_multiple_of(8))
    {
        rs = before;
    }
    // slots of both kinds (a clock's lows are all alike), whole bytes after most resets
    if rs.is_empty() || r.low_0.is_empty() || r.low_1.is_empty() {
        return None;
    }
    let n_pres = rs.iter().filter(|z| z.presence).count() as f64;
    let opens = |z: &Reset| z.bits.len() >= 8 && ROM.contains(&to_bytes(&z.bits, true).0[0]);
    let opened = rs.iter().all(opens);
    let mut pres = (n_pres / rs.len() as f64).max(n_pres / PRESENCE).min(1.0);
    if n_pres == 0.0 && opened && rs.len() >= 2 {
        pres = ALONE;
    }
    let whole = rs
        .iter()
        .filter(|z| z.bits.len() % 8 == 0 && !z.bits.is_empty())
        .count() as f64
        / rs.len() as f64;
    if whole < 0.5 {
        return None;
    }
    let bits: usize = rs.iter().map(|z| z.bits.len()).sum();
    let paced = paced(&r.slot);
    // a run of one value inside a reset (a blank page read) is one value there
    let mut data = vec![];
    for z in rs {
        let (b, _) = to_bytes(&z.bits, true);
        for (k, &v) in b.iter().enumerate() {
            if k == 0 || b[k - 1] != v {
                data.push(v);
            }
        }
    }
    // every reset followed by one of the commands a master opens with (9 of 256), a device there: a conversion started,
    // a scratchpad read, are twice as much
    // (a motor's PWM: lows of every length, not of a code's few: a 1's, a 0's of the master, of the device)
    let lows = [r.low_0.as_slice(), &r.low_1].concat();
    // (unless its checks hold: a bus of several devices has lows of as many lengths, each device's zeros its own)
    let alike = if checked(rs) {
        1.0
    } else {
        few(lows, 3, 1.4, (1e-6 * rate).max(2.0))
    };
    let told = if n_pres > 0.0 && opened { 2.0 } else { 1.0 };
    // (one reset alone, and what follows is no command a master opens with: a motor's PWM may read so)
    let guess = rs.len() == 1 && !opened;
    Some(
        (0.6 + 0.4 * pres)
            * whole
            * q(told * bits as f64 / 8.0, 2.0)
            * q(told * rs.len() as f64, 1.0)
            * ((paced - 0.5) / 0.3).clamp(0.0, 1.0)
            * degenerate(&data)
            * ((alike - 0.7) / 0.15).clamp(0.0, 1.0)
            * if guess { UNOPENED } else { 1.0 },
    )
}

/// Resets whose bytes hold the CRC of a ROM or of a scratchpad, `CHECKED` of them at least and none wrong; one of a few
/// values alone says nothing (all zeros have a CRC of zero).
fn checked(rs: &[Reset]) -> bool {
    let mut held = 0;
    for z in rs {
        let data = to_bytes(&z.bits, true).0;
        match said(&data, z.presence).get("checksum_ok") {
            Some(Value::Bool(false)) => return false,
            Some(_) if data.iter().collect::<std::collections::BTreeSet<_>>().len() >= CHECKED_VALUES => held += 1,
            _ => {}
        }
    }
    held >= CHECKED
}

fn paced(slot: &[f64]) -> f64 {
    if slot.is_empty() {
        return 0.0;
    }
    let m = median(slot);
    slot.iter().filter(|&&p| (p / m - 1.0).abs() <= PACE).count() as f64 / slot.len() as f64
}

/// `asked`: the line is said to be one, and a reset alone is read too, whether a device answered it or none.
fn read_line(ch: &Channel, n: i64, rate: f64, outer: i64, asked: bool) -> Option<Candidate> {
    // a bus idle high: high most of the time, though a capture triggered on a reset's fall starts low
    if ch.initial != 1 {
        let (_, length, level) = runs(ch, n);
        let high: i64 = length
            .iter()
            .zip(&level)
            .filter(|&(_, &l)| l == 1)
            .map(|(&x, _)| x)
            .sum();
        if (high as f64) < 0.5 * n as f64 {
            return None;
        }
    }
    let low_min = STANDARD.low_1_min.min(OVERDRIVE.low_1_min) * rate;
    let mut best: Option<(f64, bool, Read, i64)> = None;
    let k0 = ticks_k(STANDARD.low_1_min, rate);
    let mut vs = views(ch.edges, k0, true);
    // and with wider pulses out, k doubling up to half the line's own short lows (its write-1 slots: under `split`)
    // - a noise narrower than that, read at a few samples a slot, takes a write-1 low apart (10 ticks into 2 and 7
    // at 1 MS/s through bounces: pulse-1019's shape, rust plan notes §70); the best reading of them kept
    let (_, lw) = pulses(ch, 0);
    let short: Vec<f64> = lw
        .iter()
        .map(|&x| x as f64)
        .filter(|&x| x < STANDARD.split * rate)
        .collect();
    if !short.is_empty() {
        let half = median(&short) / 2.0;
        let mut k = 2 * k0;
        while k as f64 <= half {
            let d = crate::kernels::deglitch(ch.edges, k);
            if !vs.iter().any(|(v, _)| *v == d) {
                vs.push((d, k));
            }
            k *= 2;
        }
    }
    for (v, dg) in vs {
        let c = Channel::new(ch.name, ch.initial, &v);
        // a view whose lows are mostly shorter than any 1-Wire low is none (an LED string's bits)
        let (_, lw) = pulses(&c, 0);
        if lw.is_empty() || median(&lw.iter().map(|&x| x as f64).collect::<Vec<_>>()) < low_min {
            continue;
        }
        for over in [false, true] {
            let r = decode(&c, rate, over);
            if let Some(s) = score_of(&r, n, rate)
                && s >= 0.2
                && best.as_ref().is_none_or(|b| s > b.0)
            {
                best = Some((s, over, r, dg));
            } else if asked && !over && best.is_none() && r.resets.iter().any(|z| z.reset as f64 >= RESET_S * rate) {
                best = Some((0.0, over, r, dg));
            }
        }
    }
    let (score, over, r, dg) = best?;
    // the recording ended before a device's presence pulse could be over (whether one is there is not known), or within
    // a byte
    let last = r.resets.len().wrapping_sub(1);
    let ended = |i: usize, z: &Reset, s: f64| i == last && ((n - z.e) as f64) < s * rate;
    let rows: Vec<Map<String, Value>> = r
        .resets
        .iter()
        .enumerate()
        .map(|(i, z)| {
            let p = if z.overdrive_after || z.speed.is_some() {
                &OVERDRIVE
            } else {
                sp(over)
            };
            let unheard = !z.presence && z.bits.is_empty() && ended(i, z, 2.0 * p.wait_max + p.presence_max);
            let cut = unheard || (!z.bits.len().is_multiple_of(8) && ended(i, z, 4.0 * p.slot_min));
            let data = to_bytes(&z.bits, true).0;
            let mut m = obj(vec![
                ("s", json!(z.t)),
                ("e", json!(z.e)),
                ("reset_ticks", json!(z.reset)),
                ("data", json!(hex(&data))),
            ]);
            if !unheard {
                m.insert("presence".into(), json!(z.presence));
            }
            if cut {
                m.insert("complete".into(), json!(false));
            }
            if let Some(s) = z.speed {
                m.insert("speed".into(), json!(s));
            }
            if z.overdrive_after {
                m.insert("overdrive_after_bits".into(), json!(8));
            }
            m.extend(said(&data, z.presence || unheard));
            m
        })
        .collect();
    let ev = obj(vec![
        ("resets", json!(r.resets.len())),
        ("presence", json!(r.resets.iter().filter(|z| z.presence).count())),
        ("bits", json!(r.resets.iter().map(|z| z.bits.len()).sum::<usize>())),
        ("paced", json!((paced(&r.slot) * 1e3).round() / 1e3)),
    ]);
    Some(candidate(
        "onewire",
        &[("dq", ch.name)],
        score,
        obj(vec![("speed", json!(sp(over).name))]),
        ev,
        "resets",
        &rows,
        if outer != 0 { outer } else { dg },
    ))
}

/// The 1-Wire readings of a part: each line, the best of its views and speeds.
pub fn candidates(view: &View) -> Vec<Candidate> {
    view.channels
        .iter()
        .filter(|ch| ch.edges.len() >= 4)
        .filter_map(|ch| best_of_line_views(ch, |c, k| read_line(c, view.n_samples, view.rate, k, false)))
        .collect()
}

/// A line the hints give as 1-Wire, a reset enough.
pub fn fixed(view: &View, ch: &Channel) -> Option<Candidate> {
    best_of_line_views(ch, |c, k| read_line(c, view.n_samples, view.rate, k, true))
}

/// Families of devices known by their ROM's first byte.
fn family(code: u8) -> Option<&'static str> {
    Some(match code {
        0x01 => "DS1990A",
        0x10 => "DS18S20",
        0x22 => "DS1822",
        0x28 => "DS18B20",
        0x3B => "DS1825",
        0x42 => "DS28EA00",
        _ => return None,
    })
}
const THERMOMETERS: [u8; 5] = [0x10, 0x22, 0x28, 0x3B, 0x42];

/// The 1-Wire CRC (x^8 + x^5 + x^4 + 1, the lowest bit first): 0 over bytes and their CRC.
fn crc8(b: &[u8]) -> u8 {
    b.iter().fold(0, |c, x| {
        (0..8).fold(c ^ x, |c, _| if c & 1 != 0 { c >> 1 ^ 0x8C } else { c >> 1 })
    })
}

/// A ROM in words, noted in `more`.
fn rom(b: &[u8], more: &mut Map<String, Value>) -> String {
    let ok = crc8(b) == 0 && b.iter().any(|&x| x != 0);
    more.insert("rom".into(), json!(hex(b)));
    more.insert("checksum_ok".into(), json!(ok));
    match family(b[0]).filter(|_| ok) {
        Some(name) => format!("{name} {}", hex(b)),
        None => hex(b),
    }
}

/// The ROM a search went to: of each three slots (a bit, its inverse, the way taken) the third.
fn found(b: &[u8]) -> [u8; 8] {
    let mut out = [0; 8];
    for k in 0..64 {
        let at = 3 * k + 2;
        out[k / 8] |= (b[at / 8] >> (at % 8) & 1) << (k % 8);
    }
    out
}

/// A thermometer's nine bytes in words, its temperature noted in `more`.
fn scratchpad(b: &[u8], more: &mut Map<String, Value>) -> String {
    let as_is = || format!("read scratchpad: {}", crate::serial::spaced(b));
    if b.iter().all(|&x| x == 0xFF) {
        return "read scratchpad: no answer".into();
    }
    let ok = crc8(b) == 0 && b.iter().any(|&x| x != 0);
    if !ok || more.get("checksum_ok").is_none() {
        more.insert("checksum_ok".into(), json!(ok));
    }
    if !ok {
        return as_is();
    }
    let raw = i16::from_le_bytes([b[0], b[1]]);
    let t = if b[4] & 0x9F == 0x1F {
        // (the bits its resolution leaves unset)
        (raw & -1 << (3 - (b[4] >> 5))) as f64 / 16.0
    } else if b[4] == 0xFF && b[5] == 0xFF {
        raw as f64 / 2.0
    } else {
        return as_is();
    };
    more.insert(
        "values".into(),
        json!([{"name": "temperature", "value": t, "unit": "\u{b0}C"}]),
    );
    format!("read scratchpad: {t} \u{b0}C")
}

/// What the bytes after a reset say (Python's `onewire_said.said`): the command that picks a device, the device's own
/// command, a thermometer's (a DS18B20 and its kind) temperature. `text`, and `rom`, `checksum_ok` and `values` where
/// it has them.
fn said(data: &[u8], presence: bool) -> Map<String, Value> {
    let mut more = Map::new();
    let Some((&pick, mut rest)) = data.split_first() else {
        if !presence {
            more.insert("text".into(), json!("no device"));
        }
        return more;
    };
    let mut of = None;
    let mut text: String = match pick {
        0xCC | 0x3C => "skip ROM".into(),
        0x55 | 0x69 if rest.len() >= 8 => {
            let (r, after) = rest.split_at(8);
            (of, rest) = (Some(r[0]), after);
            format!("match ROM {}", rom(r, &mut more))
        }
        0x33 if rest.len() >= 8 => {
            let (r, after) = rest.split_at(8);
            rest = after;
            format!("read ROM: {}", rom(r, &mut more))
        }
        0xF0 | 0xEC => {
            let t = if pick == 0xF0 { "search ROM" } else { "search alarms" };
            match rest.split_at_checked(24) {
                Some((b, after)) => {
                    rest = after;
                    format!("{t}: {}", rom(&found(b), &mut more))
                }
                None => {
                    rest = &[];
                    t.into()
                }
            }
        }
        0xA5 => "resume".into(),
        _ => {
            more.insert("text".into(), json!(crate::serial::spaced(data)));
            return more;
        }
    };
    if let Some((&does, args)) = rest.split_first() {
        let known = of.is_none_or(|f| THERMOMETERS.contains(&f));
        text += ", ";
        text += &match does {
            0xBE if known && args.len() >= 9 => scratchpad(&args[..9], &mut more),
            0xB4 if known && !args.is_empty() => {
                let own = args[0] & 1 != 0;
                format!("read power supply: {}", if own { "its own" } else { "the data line" })
            }
            0x4E if known && args.len() >= 2 => format!("write scratchpad: {}", crate::serial::spaced(args)),
            0x44 if known => "convert temperature".into(),
            0x48 if known => "copy scratchpad".into(),
            0xB8 if known => "recall settings".into(),
            _ => crate::serial::spaced(rest),
        };
    }
    if !presence {
        text += ", no device";
    }
    more.insert("text".into(), json!(text));
    more
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_master_no_device_answers() {
        // a conversion started and the scratchpad read, twice, on a line with no sensor: all it reads is ones
        let (mut e, mut t) = (vec![], 1000i64);
        for bytes in [&[0xCCu8, 0x44][..], &[0xCC, 0xBE, 0xFF, 0xFF]].repeat(2) {
            e.extend([t, t + 480]);
            t += 960;
            for k in 0..8 * bytes.len() {
                e.extend([t, t + if bytes[k / 8] >> (k % 8) & 1 == 1 { 6 } else { 60 }]);
                t += 70;
            }
            t += 5000;
        }
        let v = View::new(1e6, t, vec![Channel::new("DQ", 1, &e)]).unwrap();
        let c = crate::analyze(&v, &Value::Null);
        assert_eq!(
            (c[0].protocol.as_str(), c[0].verdict.as_str()),
            ("onewire", "confirmed"),
            "{c:?}"
        );
    }

    #[test]
    fn resets_presence_and_bytes() {
        let rate = 1e6; // a tick a microsecond
        let (mut e, mut t) = (vec![], 100i64);
        let txs: [&[u8]; 3] = [&[0xCC, 0x44], &[0xCC, 0xBE, 0x50, 0x05], &[0x33, 0x28, 0xFF, 0x4C]];
        for tx in txs {
            e.extend([t, t + 500]); // reset
            t += 500 + 30;
            e.extend([t, t + 120]); // presence
            t += 470;
            for &b in tx {
                for k in 0..8 {
                    let low = if (b >> k) & 1 == 1 { 6 } else { 60 };
                    e.extend([t, t + low]);
                    t += 70;
                }
            }
            t += 1000;
        }
        let v = View::new(rate, t, vec![Channel::new("Q", 1, &e)]).unwrap();
        let c = candidates(&v);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].params["speed"], "standard");
        let lay: Value = serde_json::from_str(c[0].layers.get()).unwrap();
        let rs = lay["resets"].as_array().unwrap();
        assert_eq!(rs.len(), 3);
        assert_eq!(rs[1]["data"], "ccbe5005");
        assert!(rs.iter().all(|z| z["presence"] == json!(true)));
        assert!(c[0].score > 0.8, "{}", c[0].score);
    }

    #[test]
    fn a_thermometers_bytes_in_words() {
        let of = |b: &str| {
            let b: Vec<u8> = (0..b.len())
                .step_by(2)
                .map(|k| u8::from_str_radix(&b[k..k + 2], 16).unwrap())
                .collect();
            let m = said(&b, true);
            (m["text"].as_str().unwrap().to_string(), m.get("checksum_ok").cloned())
        };
        assert_eq!(of("cc44"), ("skip ROM, convert temperature".into(), None));
        let ok = Some(json!(true));
        assert_eq!(
            of("ccbe91014b467fff0c1070"),
            ("skip ROM, read scratchpad: 25.0625 \u{b0}C".into(), ok.clone())
        );
        assert_eq!(of("ccbe50054b467fff0c101c").0, "skip ROM, read scratchpad: 85 \u{b0}C");
        assert_eq!(
            of("ccbe91014b467fff0c1071"),
            (
                "skip ROM, read scratchpad: 91 01 4b 46 7f ff 0c 10 71".into(),
                Some(json!(false))
            )
        );
        assert_eq!(of("ccbeffffffffffffffffff").0, "skip ROM, read scratchpad: no answer");
        assert_eq!(of("3328ff641e8d1603bd").0, "read ROM: DS18B20 28ff641e8d1603bd");
    }
}
