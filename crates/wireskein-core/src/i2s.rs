//! I2S and its kin (Python's `_engine/i2s.py`): left- / right-justified, and TDM (a frame sync once a frame of three
//! slots or more). A bit clock, a word select changing once a slot and a serial data line, both keeping to the clock
//! and read on its rise. The word's place in its slot is told by the padding (bits the same in every slot at its end
//! or start); a word filling its slot tells nothing, and I2S is taken (`format_assumed`).

use crate::Candidate;
use crate::clocked::{Group, keep_best};
use crate::view::{Channel, View};
use serde_json::{Map, Value, json};

pub const SLOT_MIN: usize = 8;
pub const LINES_MAX: usize = 8;
pub const WORD_MAX: usize = 32;
pub const SLOT_MAX: usize = 64;
pub const REGULAR: f64 = 0.9;
pub const SLOTS: f64 = 8.0;
pub const BURSTS: usize = 4;
pub const SLOTS_USUAL: [usize; 5] = [16, 18, 20, 24, 32];
pub const ODD_SLOT: f64 = 0.6;
pub const MIN_WORD: usize = 8;
pub const TDM_SLOTS: [usize; 4] = [32, 24, 16, 8];
pub const TDM_FRAME_MAX: usize = 1024;
pub const TDM_SLOTS_MAX: usize = 32; // slots a TDM frame holds at most (TDM32 of 8-bit slots; Python's)
pub const TDM_DISTINCT: usize = 4;
pub const TDM_WORD_BITS: [usize; 6] = [8, 12, 16, 20, 24, 32];

/// Where a row of bits changes, and the lengths of its runs between changes.
fn runs(ws: &[u8]) -> (Vec<usize>, Vec<usize>) {
    let ch: Vec<usize> = (1..ws.len()).filter(|&i| ws[i] != ws[i - 1]).collect();
    let r = ch.windows(2).map(|w| w[1] - w[0]).collect();
    (ch, r)
}

/// The most common value and its share (the smallest of those tied).
fn mode(v: &[usize]) -> (usize, f64) {
    let mut c = std::collections::BTreeMap::new();
    for &x in v {
        *c.entry(x).or_insert(0usize) += 1;
    }
    let top = c.values().max().copied().unwrap_or(0);
    let x = c.iter().find(|&(_, &n)| n == top).map(|(&x, _)| x).unwrap_or(0);
    (x, top as f64 / v.len().max(1) as f64)
}

/// The Kullback-Leibler divergence of a share a from a chance q (nats a trial).
fn kl(a: f64, q: f64) -> f64 {
    let x = if a > 0.0 { a * (a / q).ln() } else { 0.0 };
    x + if a < 1.0 {
        (1.0 - a) * ((1.0 - a) / (1.0 - q)).ln()
    } else {
        0.0
    }
}

pub const PAD_NOISE: f64 = 0.25; // a padding bit holds its value in all rows but this share at most (a data bit: half)

/// The padding at one end (Python's `_pad_end`), its positions from that end (`held` of n rows holding each one's
/// commonest value): the run of those held - in all rows but PAD_NOISE at most, and above a data bit's chance of a
/// half by more than ln n of evidence (n * KL against 1/2) - and the evidence of the run, its positions' summed.
fn pad_end(held: impl Iterator<Item = usize>, n: usize) -> (usize, f64) {
    let (mut p, mut ev) = (0usize, 0.0f64);
    let lim = (n as f64).ln();
    for k in held {
        let a = k as f64 / n as f64;
        let e = n as f64 * kl(a, 0.5);
        if a < 1.0 - PAD_NOISE || e <= lim {
            break;
        }
        p += 1;
        ev += e;
    }
    (p, ev)
}

/// (padding at the rows' end, at their start, the evidence of the longer); rows of `w` bits (Python's `_padding_ev`):
/// at each end the positions each holding its commonest value in nearly every row (`pad_end`). A noise flipping one
/// now and then is no end of the padding (rust plan notes §70). Rows all alike: the whole row at both ends.
fn padding_ev(rows: &[&[u8]], w: usize) -> (usize, usize, f64) {
    let n = rows.len();
    if n <= 1 {
        return (0, 0, 0.0);
    }
    let held: Vec<usize> = (0..w)
        .map(|j| {
            let ones = rows.iter().filter(|r| r[j] == 1).count();
            ones.max(n - ones)
        })
        .collect();
    if held.iter().all(|&k| k == n) {
        return (w, w, 0.0);
    }
    let (tail, et) = pad_end(held.iter().rev().copied(), n);
    let (head, eh) = pad_end(held.iter().copied(), n);
    (tail, head, et.max(eh))
}

/// (padding at the rows' end, at their start): `padding_ev`.
fn padding(rows: &[&[u8]], w: usize) -> (usize, usize) {
    let (t, h, _) = padding_ev(rows, w);
    (t, h)
}

fn word(bits: &[u8]) -> i64 {
    let n = bits.len();
    let v = bits.iter().fold(0i64, |a, &b| (a << 1) | b as i64);
    if n > 0 && v >= 1 << (n - 1) { v - (1 << n) } else { v }
}

/// 1 unless the words are nearly all steps (at most one change of bit inside) of two values or more: down to 0.05
/// as their share goes from 0.9 to 1.
fn square_words(vals: &[i64], bits: usize) -> f64 {
    if vals.len() < 8 || bits <= 1 {
        return 1.0;
    }
    let mask: i64 = if bits >= 63 { -1 } else { (1i64 << bits) - 1 };
    let mut steps = std::collections::BTreeSet::new();
    let mut n_step = 0usize;
    for &x in vals {
        let v = x & mask;
        let c = ((v ^ (v >> 1)) & (mask >> 1)).count_ones();
        if c <= 1 {
            n_step += 1;
            steps.insert(v);
        }
    }
    if steps.len() < 2 {
        return 1.0;
    }
    let share = n_step as f64 / vals.len() as f64;
    if share <= 0.9 {
        1.0
    } else {
        (1.0 - (share - 0.9) / 0.1).max(0.05)
    }
}

struct Read {
    frames: Vec<Value>,
    vals: Vec<i64>,
    regular: f64,
    slots: usize,
    bits: usize,
    params: Map<String, Value>,
    // (its slot (I2S) or its frame sync (TDM) a usual shape: `read`'s `usual`)
    usual: bool,
}

/// The commonest length between a sync's changes (`at`: their places among the sampling edges `t`) and the share of
/// them that length in time: within a bit of it in the clock's edges, and within half a bit of its time (Python's
/// `i2s._regular`). A bit clock rebuilt through bounces gains or loses an edge now and then (WS's runs 31 to 34 edges
/// where 32 were sent: rust plan notes §74, audio-31 + bounce:0.1), the sync's own changes keep their time: each change
/// at the line's first change (`edges`, the line's own) after the sampling edge before it, where it has one. `whole`:
/// a run of whole lengths in time and edges (each within a bit of it and half a bit of its time) is as regular - a
/// TDM frame sync's pulse of a bit, merged into its line by a bounce's view, leaves two frames between its neighbours
/// (rust plan notes §75: audio-346 + bounce:0.1). (slot, that share, the share of exactly the slot's edges: how
/// cleanly the clock reads the slots, the reading's score)
fn regular(t: &[i64], at: &[usize], edges: &[i64], whole: bool) -> (usize, f64, f64) {
    let lens: Vec<usize> = at.windows(2).map(|w| w[1] - w[0]).collect();
    let (slot, exact) = mode(&lens);
    let when: Vec<i64> = at
        .iter()
        .map(|&i| {
            let prev = t[i.saturating_sub(1)];
            let j = edges.partition_point(|&e| e <= prev);
            match edges.get(j) {
                Some(&e) if e <= t[i] => e,
                _ => t[i],
            }
        })
        .collect();
    let dur: Vec<f64> = when.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
    let same: Vec<f64> = lens
        .iter()
        .zip(&dur)
        .filter(|&(&l, _)| l == slot)
        .map(|(_, &d)| d)
        .collect();
    let span = crate::kernels::median(&same);
    let ok = lens
        .iter()
        .zip(&dur)
        .filter(|&(&l, &d)| {
            let m = if whole && span > 0.0 {
                (d / span).round().max(1.0) as usize
            } else {
                1
            };
            l.abs_diff(m * slot) <= m && (d - m as f64 * span).abs() <= m as f64 * span / slot.max(1) as f64 / 2.0
        })
        .count();
    (slot, ok as f64 / lens.len().max(1) as f64, exact)
}

fn read_i2s(t: &[i64], ws: &[u8], sd: &[u8], ws_edges: &[i64]) -> Option<Read> {
    let (ch, r) = runs(ws);
    if r.len() < 4 {
        return None;
    }
    let (slot, timed, regular) = regular(t, &ch, ws_edges, false);
    if !(SLOT_MIN..=SLOT_MAX).contains(&slot) || timed < REGULAR {
        return None;
    }
    let mut starts: Vec<usize> = (0..r.len()).filter(|&k| r[k] == slot).map(|k| ch[k]).collect();
    if ws.len() - ch[ch.len() - 1] >= slot {
        starts.push(ch[ch.len() - 1]);
    }
    let rows = |off: usize| -> (Vec<usize>, Vec<&[u8]>) {
        let s: Vec<usize> = starts
            .iter()
            .map(|&x| x + off)
            .filter(|&x| x + slot <= sd.len())
            .collect();
        let rr = s.iter().map(|&x| &sd[x..x + slot]).collect();
        (s, rr)
    };
    let (s1, r1) = rows(1);
    let (s0, r0) = rows(0);
    let (tail1, head1) = padding(&r1, slot);
    let (tail0, head0) = padding(&r0, slot);
    let (fmt, s_, r_, bits) = if head1 > 0 && head1 >= tail1 && head1 >= tail0 {
        ("right", s0, r0, slot as isize - head0 as isize)
    } else if tail0 > tail1 {
        ("left", s0, r0, slot as isize - tail0 as isize)
    } else {
        ("i2s", s1, r1, slot as isize - tail1 as isize)
    };
    let bits = bits.max(1) as usize;
    if bits > WORD_MAX {
        return None;
    }
    let assumed = tail0 == tail1 && tail1 == head1 && head1 == 0;
    let left_level = if fmt == "i2s" { 0 } else { 1 };
    let mut frames: Vec<Map<String, Value>> = vec![];
    let mut vals = vec![];
    let mut open = false;
    for (&st, row) in s_.iter().zip(&r_) {
        let w = if fmt == "right" {
            word(&row[slot - bits..])
        } else {
            word(&row[..bits])
        };
        vals.push(w);
        let lv = ws[(st + bits / 2).min(ws.len() - 1)];
        // (to the edge its next slot begins at)
        let e = json!(t[(st + slot).min(t.len() - 1)]);
        if lv == left_level {
            let mut m = Map::new();
            m.insert("s".into(), json!(t[st]));
            m.insert("e".into(), e);
            m.insert("left".into(), json!(w));
            frames.push(m);
            open = true;
        } else if open && !frames.last().unwrap().contains_key("right") {
            let m = frames.last_mut().unwrap();
            m.insert("e".into(), e);
            m.insert("right".into(), json!(w));
        }
    }
    let mut params = Map::new();
    params.insert("format".into(), json!(fmt));
    params.insert("slot_bits".into(), json!(slot));
    params.insert("word_bits".into(), json!(bits));
    if assumed {
        params.insert("format_assumed".into(), json!(true));
    }
    Some(Read {
        frames: frames.into_iter().map(Value::Object).collect(),
        vals,
        regular,
        slots: s_.len(),
        bits,
        params,
        usual: SLOTS_USUAL.contains(&slot),
    })
}

fn median_usize(v: &[usize]) -> f64 {
    crate::kernels::median(&v.iter().map(|&x| x as f64).collect::<Vec<_>>())
}

fn read_tdm(t: &[i64], fs: &[u8], sd: &[u8], fs_edges: &[i64]) -> Option<Read> {
    let (ch, r) = runs(fs);
    if r.len() < 4 {
        return None;
    }
    let lv: Vec<u8> = ch[..ch.len() - 1].iter().map(|&i| fs[i]).collect();
    let hi: Vec<usize> = (0..r.len()).filter(|&k| lv[k] == 1).map(|k| r[k]).collect();
    let lo: Vec<usize> = (0..r.len()).filter(|&k| lv[k] == 0).map(|k| r[k]).collect();
    if hi.is_empty() || lo.is_empty() {
        return None;
    }
    let (mh, ml) = (median_usize(&hi), median_usize(&lo));
    let active = if mh <= ml { 1 } else { 0 };
    let starts: Vec<usize> = ch.iter().copied().filter(|&i| fs[i] == active).collect();
    if starts.len() < 3 {
        return None;
    }
    let (frame, timed, regular) = regular(t, &starts, fs_edges, true);
    let two_equal = mh == ml && mh <= SLOT_MAX as f64;
    if two_equal || timed < REGULAR || !(3 * SLOT_MIN..=TDM_FRAME_MAX).contains(&frame) {
        return None;
    }
    let at = |off: usize| -> Vec<usize> {
        starts
            .iter()
            .map(|&x| x + off)
            .filter(|&x| x + frame <= sd.len())
            .collect()
    };
    let cells = |s: &[usize], slot: usize| -> Vec<&[u8]> {
        s.iter()
            .flat_map(|&x| (0..frame / slot).map(move |k| x + k * slot))
            .map(|x| &sd[x..x + slot])
            .collect()
    };
    // (the padding of more evidence first: Python's read_tdm; slots all alike by the length; then the offset whose
    // padding is at the end; then the narrower slot)
    type Key = (f64, usize, bool, bool, isize);
    let mut best: Option<(Key, usize, usize, usize, usize)> = None;
    for off in [1usize, 0] {
        let s = at(off);
        if s.len() < 2 {
            continue;
        }
        for slot in TDM_SLOTS {
            if !frame.is_multiple_of(slot) || frame / slot < 3 {
                continue;
            }
            let (tail, head, ev) = padding_ev(&cells(&s, slot), slot);
            let pad = tail.max(head);
            let key = (ev, pad.min(slot - 1), tail >= head, off == 1, -(slot as isize));
            if best
                .as_ref()
                .is_none_or(|b| key.partial_cmp(&b.0) == Some(std::cmp::Ordering::Greater))
            {
                best = Some((key, off, slot, tail, head));
            }
        }
    }
    let (key, mut off, mut slot, mut tail, mut head) = best?;
    let few = {
        let s = at(off);
        let set: std::collections::BTreeSet<&[u8]> = cells(&s, slot).into_iter().collect();
        set.len() < TDM_DISTINCT
    };
    let assumed = key.1 == 0 || few;
    if assumed {
        if frame.is_multiple_of(32) && frame / 32 >= 3 {
            slot = 32;
        }
        off = 1;
        tail = 0;
        head = 0;
    }
    let s = at(off);
    let n_slots = frame / slot;
    let right = head > tail;
    let pad = if right { head } else { tail };
    let bits = TDM_WORD_BITS
        .iter()
        .copied()
        .filter(|&b| b + pad >= slot)
        .chain([slot])
        .min()
        .unwrap();
    let mut frames = vec![];
    let mut vals = vec![];
    for &x in &s {
        let words: Vec<i64> = (0..n_slots)
            .map(|k| {
                let c = &sd[x + k * slot..x + (k + 1) * slot];
                if right {
                    word(&c[slot - bits..])
                } else {
                    word(&c[..bits])
                }
            })
            .collect();
        vals.extend(&words);
        frames.push(json!({ "s": t[x], "e": t[(x + n_slots * slot).min(t.len() - 1)], "slots": words }));
    }
    // FS active for a bit (DSP mode A / B), a slot or half the frame (the usual shapes; a bit either way of a slot's or
    // the half's length): a pulse train of another duty, a PWM whose period by chance is near a whole number of bits,
    // frames nothing (audio-302: a PWM at 280.006 bits a period, active 18 bits, read as 35 slots of 8 bits beside the
    // real FS of 8 slots of 32; Python's read_tdm usual_fs, rust plan notes §77); and a frame of TDM_SLOTS_MAX slots
    // at most (a clock divided, 1000 bits a period, read as 125 slots of 8 bits beside the real FS: divclk-29 +
    // xtalk:0.3, rust plan notes §81)
    let width = mh.min(ml);
    let usual = (width <= 2.0 || (width - slot as f64).abs() <= 1.0 || (width - frame as f64 / 2.0).abs() <= 1.0)
        && n_slots <= TDM_SLOTS_MAX;
    let mut params = Map::new();
    params.insert("format".into(), json!("tdm"));
    params.insert("slot_bits".into(), json!(slot));
    params.insert("word_bits".into(), json!(bits));
    params.insert("slots_per_frame".into(), json!(n_slots));
    params.insert("offset".into(), json!(off));
    params.insert("fs_active".into(), json!(active));
    if right {
        params.insert("justify".into(), json!("right"));
    }
    if assumed {
        params.insert("format_assumed".into(), json!(true));
    }
    Some(Read {
        frames,
        vals,
        regular,
        slots: s.len() * n_slots,
        bits,
        params,
        usual,
    })
}

pub const OTHER_CLOCK: f64 = 0.1; // a share off for each line whose changes meet another clock's edges, not this one's
pub const COINCIDE_TICKS: i64 = 1;

/// The share of a line's changes within COINCIDE_TICKS of one of a clock's (Python's survey `coincide`).
fn coincide(line: &[i64], clock: &[i64]) -> f64 {
    if line.is_empty() || clock.is_empty() {
        return 0.0;
    }
    let near = line
        .iter()
        .filter(|&&x| {
            let j = clock.partition_point(|&y| y < x - COINCIDE_TICKS);
            j < clock.len() && clock[j] <= x + COINCIDE_TICKS
        })
        .count();
    near as f64 / line.len() as f64
}

/// 1, less OTHER_CLOCK for each line meeting another line's edges (another clock's) more than this clock's by over
/// a half (`i2s._own_clock`: two audio buses whose bit clocks are 1 : 2 each read the other's WS in step).
fn own_clock(view: &View, clock: &str, lines: &[&str]) -> f64 {
    let Some(ck) = view.channel(clock) else {
        return 1.0;
    };
    let mut f = 1.0;
    for &l in lines {
        let Some(lc) = view.channel(l) else { continue };
        let mine = coincide(lc.edges, ck.edges);
        let other = view
            .channels
            .iter()
            .filter(|c| c.name != clock && c.name != l && c.edges.len() >= 16)
            .map(|c| coincide(lc.edges, c.edges))
            .fold(0.0, f64::max);
        if other - mine > 0.5 {
            f *= 1.0 - OTHER_CLOCK;
        }
    }
    f
}

/// 1, or where the bit clock stops (`stops`: the ticks it goes on at) inside over half the frames, the others' share.
fn runs_through(stops: &[f64], frames: &[Value], unit: f64) -> f64 {
    let cut = frames
        .iter()
        .filter(|f| {
            let at = |k: &str| f[k].as_f64().unwrap_or(0.0);
            let (s, e) = (at("s") + 2.5 * unit, at("e") - 2.5 * unit);
            stops.partition_point(|&x| x < e) > stops.partition_point(|&x| x <= s)
        })
        .count();
    let share = cut as f64 / frames.len().max(1) as f64;
    if share > 0.5 { 1.0 - share } else { 1.0 }
}

/// The best I2S (or TDM) reading of a group: each data line as WS beside each other as SD.
fn read(g: &Group, view: &View) -> Option<Candidate> {
    let lines = &g.lines[..g.lines.len().min(LINES_MAX)];
    if lines.len() < 2 {
        return None;
    }
    let bits: Vec<Vec<u8>> = lines.iter().map(|l| g.bits(l, true)).collect();
    let t = &g.rises;
    let clock = Channel::new(g.clock, g.initial, &g.edges);
    let unit = crate::kernels::median(&t.windows(2).map(|w| (w[1] - w[0]) as f64).collect::<Vec<_>>());
    let stops: Vec<f64> = crate::sync::bursts(t).iter().map(|b| b.0 as f64).collect();
    let nb = stops.len();
    let mut best: Option<Candidate> = None;
    for wi in 0..lines.len() {
        for si in 0..lines.len() {
            if si == wi {
                continue;
            }
            let we = &lines[wi].edges;
            let Some(r) = read_i2s(t, &bits[wi], &bits[si], we).or_else(|| read_tdm(t, &bits[wi], &bits[si], we))
            else {
                continue;
            };
            if r.bits < MIN_WORD {
                continue;
            }
            // (an SD busier than the clock's data as captured - a faster line, a counter's lower bit whose pulses the
            // clock's view took out, what is left of it read as random bits - no data of it: sync::busier_line, rust
            // plan notes §79)
            if view
                .channel(lines[si].name)
                .is_some_and(|raw| crate::sync::busier_line(raw.edges, &clock))
            {
                continue;
            }
            let pair = lines[si].keeps;
            let q = 1.0 - 0.5f64.powf(r.slots as f64 / SLOTS);
            let tv = square_words(&r.vals, r.bits);
            // and an SD whose runs are of one length for each level is the bit clock divided (a counter's bit: SD the
            // clock / 2 reads 0x5555 in every slot), no audio; a word held the same of other bits (a test pattern) is
            // (kernels::divided, rust plan notes §79)
            let dv = crate::kernels::divided(&lines[si].edges, unit, Some(lines[si].raw));
            let runs_on = if nb <= BURSTS.max(r.frames.len()) {
                1.0
            } else {
                r.frames.len() as f64 / nb as f64
            };
            // and a TDM's stops at its frame sync if anywhere: stopped inside most frames, it is an SPI's, its transfers
            // all of one length, the "sync" a line of its data (an SD card's R1 on MISO; Python's `_runs_through`)
            let runs_on = if r.params.get("format").is_some_and(|f| f == "tdm") {
                runs_on * runs_through(&stops, &r.frames, unit)
            } else {
                runs_on
            };
            let usual = if r.usual { 1.0 } else { ODD_SLOT };
            let own = own_clock(view, g.clock, &[lines[wi].name, lines[si].name]);
            let score = r.regular * q * (0.5 + 0.5 * pair) * tv * dv * runs_on * usual * own;
            if best.as_ref().is_some_and(|b| b.score >= score) {
                continue;
            }
            let mut params = r.params;
            params.insert("sample_edge".into(), json!("rise"));
            params.insert("clean".into(), json!(crate::clocked::CLEANS[g.how]));
            let mut evidence = Map::new();
            evidence.insert("regular".into(), json!(r.regular));
            evidence.insert("slots".into(), json!(r.slots));
            evidence.insert("bits".into(), json!(r.bits));
            evidence.insert("pair".into(), json!(pair));
            evidence.insert("square_words".into(), json!(tv));
            evidence.insert("divided".into(), json!(dv));
            evidence.insert("runs_on".into(), json!(runs_on));
            evidence.insert("usual_slot".into(), json!(usual));
            evidence.insert("own_clock".into(), json!(own));
            let layers = crate::claim::raw(serde_json::to_string(&json!({ "frames": r.frames })).unwrap());
            best = Some(Candidate {
                protocol: "i2s".into(),
                roles: [
                    ("sck".to_string(), g.clock.to_string()),
                    ("ws".to_string(), lines[wi].name.to_string()),
                    ("sd".to_string(), lines[si].name.to_string()),
                ]
                .into(),
                score,
                alt: None,
                params,
                evidence,
                layers,
            });
        }
    }
    best
}

pub fn candidates_of(gs: &[Group], view: &View) -> Vec<Candidate> {
    let mut best = Default::default();
    for g in gs {
        if let Some(c) = read(g, view) {
            keep_best(&mut best, c);
        }
    }
    best.into_values().collect()
}

/// The I2S readings of a part.
pub fn candidates(view: &View) -> Vec<Candidate> {
    candidates_of(&crate::clocked::groups(view), view)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::view::Channel;

    #[test]
    fn reads_i2s_and_tdm() {
        // I2S: 32-bit slots of 16-bit words, WS a bit before the MSB, left at WS low
        let frames: Vec<(i64, i64)> = (0..20).map(|k| (k * 997 % 30000 - 15000, -(k * 331 % 20000))).collect();
        let (mut ws, mut sd) = (vec![], vec![]);
        for &(l, r) in &frames {
            for (c, v) in [(0u8, l), (1, r)] {
                let v = (v & 0xFFFF) as u64;
                for j in 0..32 {
                    ws.push(c);
                    sd.push(if j < 16 { ((v >> (15 - j)) & 1) as u8 } else { 0 });
                }
            }
        }
        let ws: Vec<u8> = ws[1..].iter().copied().chain([1]).collect();
        let (clk, l, n) = crate::jtag::tests::lines_of(&[&ws, &sd]);
        let v = View::new(
            1e6,
            n,
            vec![
                Channel::new("BCLK", 0, &clk),
                Channel::new("WS", ws[0], &l[0]),
                Channel::new("SD", sd[0], &l[1]),
            ],
        )
        .unwrap();
        let c = candidates(&v)
            .into_iter()
            .max_by(|a, b| a.score.partial_cmp(&b.score).unwrap())
            .expect("an I2S reading");
        assert_eq!(c.roles["ws"], "WS");
        assert_eq!(c.params["format"], json!("i2s"));
        assert_eq!(c.params["word_bits"], json!(16));
        let lay: Value = serde_json::from_str(c.layers.get()).unwrap();
        // (the first frame has no change of WS before it)
        assert_eq!(lay["frames"][2]["left"], json!(frames[3].0), "{lay}");
        assert_eq!(lay["frames"][2]["right"], json!(frames[3].1));
        assert!(c.score > 0.6, "{:?}", c.evidence);

        // TDM: 4 slots of 32 bits, 24-bit words, FS a bit wide a bit before the frame
        let rows: Vec<Vec<i64>> = (0..12)
            .map(|k| {
                (0..4)
                    .map(|s| (k * 7919 + s * 104729) % 8_000_000 - 4_000_000)
                    .collect()
            })
            .collect();
        let (mut fs, mut sd) = (vec![], vec![]);
        for row in &rows {
            for (s, &x) in row.iter().enumerate() {
                let v = (x & 0xFF_FFFF) as u64;
                for j in 0..32 {
                    fs.push((s == 0 && j == 0) as u8);
                    sd.push(if j < 24 { ((v >> (23 - j)) & 1) as u8 } else { 0 });
                }
            }
        }
        let fs: Vec<u8> = fs[1..].iter().copied().chain([0]).collect();
        let r = read_tdm(&(0..fs.len() as i64).collect::<Vec<_>>(), &fs, &sd, &[]).expect("a TDM reading");
        assert_eq!(r.params["slots_per_frame"], json!(4));
        assert_eq!(r.params["word_bits"], json!(24));
        assert_eq!(r.frames[2]["slots"][1], json!(rows[3][1])); // (the first frame has no FS before it)
        assert!(r.usual);
    }

    #[test]
    fn a_frame_sync_of_another_duty_is_no_usual_one() {
        // a pulse train 136 sampling edges a period, 20 of them active: a PWM read as TDM frames of 17 slots of 8
        // bits, active neither a bit, a slot nor half a frame (audio-302, rust plan notes §77); a slot wide, it is
        let t: Vec<i64> = (0..136 * 12).collect();
        let sd: Vec<u8> = (0..t.len()).map(|k| ((k * 7 + k / 5) % 3 == 0) as u8).collect();
        for (width, usual) in [(20usize, false), (8, true), (1, true), (68, true)] {
            let fs: Vec<u8> = (0..t.len()).map(|k| (k % 136 < width) as u8).collect();
            let edges: Vec<i64> = (1..fs.len())
                .filter(|&k| fs[k] != fs[k - 1])
                .map(|k| k as i64)
                .collect();
            let r = read_tdm(&t, &fs, &sd, &edges).expect("a TDM reading");
            assert_eq!(r.params["slot_bits"], json!(8), "{width}");
            assert_eq!(r.usual, usual, "{width}");
        }
    }

    #[test]
    fn a_frame_of_more_slots_than_tdm_has_is_no_usual_one() {
        // a clock divided, 1000 sampling edges a period, half of it active: TDM frames of 125 slots of 8 bits beside
        // the real frame sync (divclk-29 + xtalk, rust plan notes §81; Python's TDM_SLOTS_MAX); 256 edges, 32 slots
        // of 8 at most
        for (period, usual) in [(1000usize, false), (256, true)] {
            let t: Vec<i64> = (0..period * 6).map(|k| k as i64).collect();
            let sd: Vec<u8> = (0..t.len()).map(|k| ((k * 7 + k / 5) % 3 == 0) as u8).collect();
            let fs: Vec<u8> = (0..t.len()).map(|k| (k % period < period / 2) as u8).collect();
            let edges: Vec<i64> = (1..fs.len())
                .filter(|&k| fs[k] != fs[k - 1])
                .map(|k| k as i64)
                .collect();
            let r = read_tdm(&t, &fs, &sd, &edges).expect("a TDM reading");
            assert!(
                r.params["slots_per_frame"].as_u64().unwrap() <= 32 || period == 1000,
                "{period}"
            );
            assert_eq!(r.usual, usual, "{period} {:?}", r.params);
        }
    }

    #[test]
    fn a_frame_sync_lost_leaves_whole_frames() {
        // a frame sync every 64 sampling edges (10 ticks apart), one of its pulses lost to a bounce: two frames between
        // its neighbours, as regular as a frame for TDM's sync, not for I2S's WS
        let t: Vec<i64> = (0..2000).map(|k| 10 * k).collect();
        let mut at: Vec<usize> = (0..20).map(|k| 64 * k).collect();
        at.remove(7);
        let (frame, timed, exact) = regular(&t, &at, &[], true);
        assert_eq!(frame, 64);
        assert_eq!(timed, 1.0);
        assert!(exact < 1.0);
        let (_, timed, _) = regular(&t, &at, &[], false);
        assert!(timed < 1.0);
    }
}
