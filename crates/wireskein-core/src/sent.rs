//! SENT (SAE J2716; Python's `_engine/sent.py`): the time between falling edges carries the values. A message: a
//! sync of 56 clock ticks (the tick, 3 to 90 us, from it), a status nibble, 1 to 6 data nibbles and a CRC nibble,
//! each 12 + its value ticks. CRC4 x^4 + x^3 + x^2 + 1, seed 5, over the data nibbles; the 2010 recommendation runs a
//! zero nibble in after them (both accepted, the kind kept).

use crate::Candidate;
use crate::kernels::{debounce, median, shortest_first};
use crate::pulse::{best_of_views, candidate, evidence, level_after, obj};
use crate::view::{Channel, View};
use serde_json::{Map, Value, json};

const SYNC_TICKS: f64 = 56.0;
const TICK_S: (f64, f64) = (2.5e-6, 100e-6);
const NIBBLE: (f64, f64) = (11.5, 27.5); // 12 to 27 ticks: the top end left out, 27.5 rounds to 28, no nibble
const TICK_TOL: f64 = 0.05; // a message's tick within this share of the median: the same sensor's
const MIN: usize = 6; // messages checking, at least
const GOOD: f64 = 0.8; // messages of one tick and length whose CRC holds, this share of all at least
const PAUSE: (f64, f64) = (11.5, 768.5); // a pause pulse's ticks (12 to 768) between a message and the next one's sync

fn table() -> [u8; 16] {
    let mut t = [0u8; 16];
    for (i, x) in t.iter_mut().enumerate() {
        let mut v = (i as u32) << 4;
        for b in [7, 6, 5, 4] {
            if v & (1 << b) != 0 {
                v ^= 0x1D << (b - 4);
            }
        }
        *x = (v & 0xF) as u8;
    }
    t
}

pub fn crc4(data: &[u8], recommended: bool) -> u8 {
    let t = table();
    let mut c = 5u8;
    for &x in data {
        c = t[c as usize] ^ x;
    }
    if recommended { t[c as usize] } else { c }
}

struct Msg {
    tick_s: f64,
    data_len: usize,
    ok: bool,
    row: Map<String, Value>,
    /// its sync's and its end's falling edges (their indices), and whether a pause pulse follows it
    i: usize,
    j: usize,
    pause: bool,
}

/// The share of the line's falling edges the messages `msgs` explain (Python's `sent.explained`): each message's (its
/// sync's start to its CRC's end) and the end of the pause pulse after it (12 to 768 ticks, or the next message's
/// sync). A sensor sends on and on, every falling edge a message's; a line of other pulses (a UART's characters) holds
/// a message here and there, where some 56 ticks happen, its other edges none.
fn explained(msgs: &[&Msg], n_falls: usize) -> f64 {
    if n_falls < 1 {
        return 0.0;
    }
    let (mut covered, mut last) = (0i64, -1i64);
    for m in msgs {
        let (i, j) = (m.i as i64, m.j as i64);
        covered += j - i.max(last + 1) + 1;
        last = j;
        if m.pause {
            covered += 1;
            last = j + 1;
        }
    }
    // (the message the recording began in, and the one it ended in, are cut: their edges no message's)
    let most = (msgs.iter()).map(|m| (m.j - m.i) as i64 + 2).max().unwrap_or(0);
    let head = msgs.first().map_or(0, |m| m.i as i64);
    let tail = n_falls as i64 - 1 - last;
    let cut: i64 = [head, tail].iter().filter(|&&x| x > 0 && x < most).sum();
    (covered as f64 / (n_falls as i64 - cut).max(1) as f64).min(1.0)
}

fn messages(ch: &Channel, rate: f64) -> Vec<Msg> {
    let e = ch.edges;
    if e.len() < 20 {
        return vec![];
    }
    let lv = level_after(ch);
    let f: Vec<i64> = e.iter().zip(&lv).filter(|&(_, &l)| l == 0).map(|(&x, _)| x).collect();
    let d: Vec<f64> = f.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
    if d.len() < 4 {
        return vec![];
    }
    let in_tick = |t: f64| t >= TICK_S.0 * rate && t <= TICK_S.1 * rate;
    let in_nib = |r: f64| (NIBBLE.0..NIBBLE.1).contains(&r);
    // where a sync may be: 56 ticks of SENT's range followed by three nibbles
    let syncs: Vec<usize> = (0..d.len() - 3)
        .filter(|&i| {
            let t = d[i] / SYNC_TICKS;
            in_tick(t) && (1..4).all(|k| in_nib(d[i + k] / t))
        })
        .collect();
    let mut out = vec![];
    let Some(&first) = syncs.first() else {
        return out;
    };
    let mut i = first;
    while i + 3 < d.len() {
        let tick = d[i] / SYNC_TICKS;
        if !(in_tick(tick) && (1..4).all(|k| in_nib(d[i + k] / tick))) {
            let k = syncs.partition_point(|&s| s < i + 1);
            if k >= syncs.len() {
                break;
            }
            i = syncs[k];
            continue;
        }
        let (mut j, mut nib) = (i + 1, vec![]);
        while j < d.len() && in_nib(d[j] / tick) && nib.len() < 9 {
            nib.push(((d[j] / tick).round_ties_even() as i64 - 12) as u8);
            j += 1;
        }
        if nib.len() < 3 {
            i = j;
            continue;
        }
        let (status, data, crc) = (nib[0], &nib[1..nib.len() - 1], nib[nib.len() - 1]);
        let kind = if crc4(data, true) == crc {
            Some("2010")
        } else if crc4(data, false) == crc {
            Some("legacy")
        } else {
            None
        };
        let mut row = obj(vec![
            ("s", json!(f[i])),
            ("e", json!(f[j])),
            ("tick_s", json!(tick / rate)),
            ("status", json!(status)),
            ("data", json!(data)),
            ("crc", json!(crc)),
            ("ok", json!(kind.is_some())),
        ]);
        if let Some(k) = kind {
            row.insert("crc_kind".into(), json!(k));
        }
        out.push(Msg {
            tick_s: tick / rate,
            data_len: data.len(),
            ok: kind.is_some(),
            row,
            i,
            j,
            pause: j < d.len() && (PAUSE.0..=PAUSE.1).contains(&(d[j] / tick)),
        });
        i = j;
    }
    out
}

/// The most common value (the least of those tied, as Python's max over a set of small ints).
fn mode(x: &[usize]) -> usize {
    let mut best = (0usize, 0usize);
    let mut v = x.to_vec();
    v.sort_unstable();
    v.dedup();
    for u in v {
        let c = x.iter().filter(|&&y| y == u).count();
        if c > best.1 {
            best = (u, c);
        }
    }
    best.0
}

/// The line's changes as noise to a reading of `msgs` leaves them (Python's `sent.cleanings`). What is noise to it is
/// a run shorter than one tick, the unit of the messages themselves (a sender's shortest run is 4 ticks low, 7 high).
/// Two ways it shows, a cleaning each: pulses on a quiet stretch (crosstalk, a spike), taken out the shortest first
/// with their own two edges; and bounces after a real edge, a cluster of changes each within a tick of the one before,
/// whose first change is the edge. None where no run is that short.
fn cleanings(ch: &Channel, msgs: &[Msg], rate: f64) -> Vec<Vec<i64>> {
    let k = (median(&msgs.iter().map(|m| m.tick_s).collect::<Vec<_>>()) * rate) as i64;
    let e = ch.edges;
    if k < 2 || e.len() < 2 || !e.windows(2).any(|w| w[1] - w[0] < k) {
        return vec![];
    }
    vec![shortest_first(e, k), debounce(e, k)]
}

/// (score, the good messages' indices, explained) of messages read on a line.
type Reading = (f64, Vec<usize>, f64);

/// The reading of the messages read on a line, or None where too few are good.
/// (`least`: so many good).
fn reading(ch: &Channel, msgs: &[Msg], least: usize) -> Option<Reading> {
    if msgs.len() < least.min(3) {
        return None;
    }
    // a sensor's messages share its tick and its count of data nibbles: those that do are its
    let tick = median(&msgs.iter().map(|m| m.tick_s).collect::<Vec<_>>());
    let md = mode(&msgs.iter().map(|m| m.data_len).collect::<Vec<_>>());
    let good: Vec<usize> = (0..msgs.len())
        .filter(|&i| {
            let m = &msgs[i];
            (m.tick_s / tick - 1.0).abs() < TICK_TOL && m.data_len == md && m.ok
        })
        .collect();
    if good.len() < least || (good.len() as f64) < GOOD * msgs.len() as f64 {
        return None;
    }
    // each message's CRC (4) and its sync of 56 ticks with nibbles in range (2); times the share of the line's falling
    // edges its good messages explain, as a UART's characters the line's changes (Python's). A message noise cuts
    // counts once, there: its edges explained by no good message (times the share of good messages too, it counted
    // twice: a sensor's line with a bounce now and then fell from confirmed to likely)
    let falls = level_after(ch).iter().filter(|&&l| l == 0).count();
    let cover = explained(&good.iter().map(|&i| &msgs[i]).collect::<Vec<_>>(), falls);
    Some((evidence(6.0 * good.len() as f64) * cover, good, cover))
}

/// A message the recording's end cuts: its pulses ran out there, fewer than the line's messages have (`data_len`), the
/// next no longer than a nibble so far. Its nibbles are data as far as read, its CRC not seen: no error of the line's.
fn cut_last(ch: &Channel, n: i64, rate: f64, msgs: &mut [Msg], data_len: usize) {
    let falls = ch.edges.iter().zip(level_after(ch)).filter(|x| x.1 == 0);
    let (count, last) = falls.fold((0, 0), |a, x| (a.0 + 1, *x.0));
    let Some(m) = msgs.last_mut() else { return };
    if m.j + 1 != count || m.data_len >= data_len || (n - last) as f64 >= NIBBLE.1 * m.tick_s * rate {
        return;
    }
    m.ok = false;
    if let (Some(Value::Array(d)), Some(crc)) = (m.row.get("data").cloned(), m.row.remove("crc")) {
        m.row.insert("data".into(), d.into_iter().chain([crc]).collect());
    }
    m.row.remove("ok");
    m.row.remove("crc_kind");
    m.row.insert("complete".into(), json!(false));
}

fn read(ch: &Channel, n: i64, rate: f64, k: i64, least: usize) -> Option<Candidate> {
    let first = messages(ch, rate);
    if first.is_empty() {
        return None;
    }
    // the line as captured and as each cleaning at the reading's own unit leaves it, read again there: a message noise
    // cut reads whole, and the noise's own falling edges are no edges of the line's for `explained` (a sensor's line
    // beside a neighbour's crosstalk, or bouncing now and then, was held to likely by them: rust plan notes §68). The
    // best reading kept (the first of those tied)
    let lines = cleanings(ch, &first, rate);
    let mut best: Option<(Reading, Vec<Msg>)> = reading(ch, &first, least).map(|r| (r, first));
    for e in &lines {
        let msgs = messages(&Channel::new(ch.name, ch.initial, e), rate);
        if let Some(r) = reading(&Channel::new(ch.name, ch.initial, e), &msgs, least)
            && best.as_ref().is_none_or(|b| r.0 > b.0.0)
        {
            best = Some((r, msgs));
        }
    }
    let ((score, good, cover), mut msgs) = best?;
    let good: Vec<&Msg> = good.iter().map(|&i| &msgs[i]).collect();
    let params = obj(vec![
        (
            "tick_s",
            json!(median(&good.iter().map(|m| m.tick_s).collect::<Vec<_>>())),
        ),
        (
            "data_nibbles",
            json!(mode(&good.iter().map(|m| m.data_len).collect::<Vec<_>>())),
        ),
    ]);
    let usual = mode(&good.iter().map(|m| m.data_len).collect::<Vec<_>>());
    let ev = obj(vec![
        ("messages", json!(msgs.len())),
        ("ok", json!(good.len())),
        ("explained", json!(cover)),
    ]);
    cut_last(ch, n, rate, &mut msgs, usual);
    let rows: Vec<Map<String, Value>> = msgs.into_iter().map(|m| m.row).collect();
    Some(candidate(
        "sent",
        &[("data", ch.name)],
        score,
        params,
        ev,
        "messages",
        &rows,
        k,
    ))
}

/// The SENT readings of a part: each line, the best of its views.
pub fn candidates(view: &View) -> Vec<Candidate> {
    if view.rate < 1e6 {
        return vec![];
    }
    view.channels
        .iter()
        .filter(|ch| ch.edges.len() >= 20)
        .filter_map(|ch| best_of_views(ch, |c, k| read(c, view.n_samples, view.rate, k, MIN)))
        .collect()
}

/// A line the hints give as SENT, one message enough.
pub fn fixed(view: &View, ch: &Channel) -> Option<Candidate> {
    best_of_views(ch, |c, k| read(c, view.n_samples, view.rate, k, 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_with_their_crc() {
        let rate = 10e6;
        let tick = 30.0; // 3 us
        let (mut e, mut t) = (vec![], 1000.0f64);
        let mut pulse = |ticks: f64, e: &mut Vec<i64>| {
            e.push(t.round() as i64); // falling
            e.push((t + 5.0 * tick).round() as i64); // rising
            t += ticks * tick;
        };
        let mut sent = vec![];
        for m in 0..10u8 {
            let data = [m & 0xF, 3, 0xA, (m * 7) & 0xF];
            let crc = crc4(&data, true);
            sent.push(data);
            pulse(56.0, &mut e);
            for x in std::iter::once(0u8).chain(data).chain(std::iter::once(crc)) {
                pulse(12.0 + x as f64, &mut e);
            }
        }
        pulse(56.0, &mut e);
        let n = t as i64 + 1000;
        let v = View::new(rate, n, vec![Channel::new("S", 1, &e)]).unwrap();
        let c = candidates(&v);
        assert_eq!(c.len(), 1);
        assert_eq!(c[0].params["data_nibbles"], 4);
        // (every falling edge a message's: the line explained whole)
        assert_eq!(c[0].evidence["explained"], 1.0);
        let lay: Value = serde_json::from_str(c[0].layers.get()).unwrap();
        let ms = lay["messages"].as_array().unwrap();
        assert_eq!(ms.len(), 10);
        assert_eq!(ms[3]["data"], json!(sent[3]));
        assert_eq!(ms[3]["crc_kind"], "2010");
    }

    /// A sensor's line with a neighbour's crosstalk (trains of one-sample pulses in a sync's high) or with bounces
    /// after its falling edges: the noise is no edge of the line's (runs shorter than a tick), its messages read whole
    /// on the line cleaned at that unit.
    #[test]
    fn noise_shorter_than_a_tick_is_not_the_lines() {
        let (rate, tick) = (10e6, 30.0);
        let (mut e, mut t, mut syncs) = (vec![], 1000.0f64, vec![]);
        for m in 0..10u8 {
            let data = [m & 0xF, 3, 0xA, (m * 7) & 0xF];
            let crc = crc4(&data, true);
            syncs.push(t.round() as i64);
            for x in [56u8]
                .into_iter()
                .chain([12, 12 + (m & 0xF), 15, 22, 12 + ((m * 7) & 0xF), 12 + crc])
            {
                e.push(t.round() as i64);
                e.push((t + 5.0 * tick).round() as i64);
                t += x as f64 * tick;
            }
        }
        e.push(t.round() as i64);
        e.push((t + 5.0 * tick).round() as i64);
        let clean = e.clone();
        let mut xtalk = e.clone();
        for &s in &syncs[2..5] {
            xtalk.extend((s + 160..s + 1600).step_by(7).flat_map(|p| [p, p + 1]));
        }
        xtalk.sort_unstable();
        let mut bounce = e.clone();
        for &f in clean.iter().step_by(2).skip(3).step_by(4) {
            bounce.extend([f + 2, f + 4]);
        }
        bounce.sort_unstable();
        for noisy in [&xtalk, &bounce] {
            let c = read(&Channel::new("S", 1, noisy), t as i64 + 1000, rate, 0, MIN).unwrap();
            assert_eq!(c.evidence["explained"], 1.0);
            assert_eq!(c.evidence["ok"], 10);
        }
    }

    #[test]
    fn a_pulse_of_27_5_ticks_is_no_nibble() {
        // a sync of 224 samples (a tick of 4 samples) then pulses of 110 samples: 27.5 ticks, rounded to 28, a nibble
        // of 16 once (the CRC's table read out of its 16)
        let mut e = vec![];
        let mut t = 1000i64;
        for _ in 0..12 {
            for d in [224, 110, 110, 110, 110, 110] {
                e.push(t);
                e.push(t + 10);
                t += d;
            }
        }
        e.push(t);
        e.push(t + 10);
        let v = View::new(1e6, t + 1000, vec![Channel::new("S", 1, &e)]).unwrap();
        let _ = candidates(&v);
        assert!(messages(&Channel::new("S", 1, &e), 1e6).iter().all(|m| m.data_len <= 6));
    }
}
