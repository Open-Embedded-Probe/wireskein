//! MDIO (IEEE 802.3 clause 22 and 45 management frames, Python's `decl/mdio.toml`): MDC a clock in bursts, MDIO
//! sampled at its rises; each frame 32 ones (the preamble), a start (01, or 00 for clause 45), an operation, the
//! PHY (port) address, the register (device), the turnaround, 16 bits of data, MSB first. The preamble and the start
//! are 34 bits a line of other data rarely shows: the frames found are the evidence.

use crate::Candidate;
use crate::kernels::{median, shortest_first};
use crate::sync::{bursts, edges_to};
use crate::view::{Channel, View};
use serde_json::{Map, Value, json};

pub const DATA_KEEPS: f64 = 0.5; // MDIO keeps to MDC this well at least ...
const WHOLE_SURE: usize = 4; // ... but where MDC's bursts are a frame each, this many at least
pub const STEP_CHANGES: u64 = 2; // a frame's bits changing this often at most: a step, no fields
pub const WHOLE: f64 = 0.9; // bursts that are a frame from first clock to last, this share: no periodic line's
pub const SCALE: f64 = 2.0; // frames counted as 1 - exp(-n / SCALE): each holds 34 fixed bits

fn bits_msb(b: &[u8]) -> u32 {
    b.iter().fold(0u32, |a, &x| (a << 1) | x as u32)
}

/// The frames in one burst's bits: (index of the frame's first bit, the frame as a JSON object).
fn frames_in(bits: &[u8], ticks: &[i64]) -> Vec<Value> {
    let mut out = vec![];
    let mut i = 0usize;
    while i + 64 <= bits.len() {
        if bits[i..i + 32].iter().all(|&b| b == 1) {
            // the preamble may be longer than 32 ones: the start is the first 0 after it
            let mut j = i + 32;
            while j < bits.len() && bits[j] == 1 {
                j += 1;
            }
            // the start's first bit is the first 0 after the ones (ST = 01 or 00)
            let st0 = j;
            if st0 + 32 > bits.len() {
                break;
            }
            let f = &bits[st0..st0 + 32];
            let st = bits_msb(&f[0..2]);
            let op = bits_msb(&f[2..4]);
            let phy = bits_msb(&f[4..9]);
            let reg = bits_msb(&f[9..14]);
            let (ta1, ta2) = (f[14], f[15]);
            let data = bits_msb(&f[16..32]);
            // after a frame the line is released (the next preamble's ones, or the burst's end): a frame of another
            // bus that starts alike (an SD command's 01 after an idle line) goes on with its own bits
            let after = &bits[st0 + 32..(st0 + 40).min(bits.len())];
            let released = after.iter().all(|&b| b == 1);
            let ok22 = st == 1 && (op == 1 || op == 2) && ta2 == 0 && released;
            // a read no PHY answers: the turnaround and the data all the pull-up's ones
            let nobody = st == 1 && op == 2 && ta1 == 1 && ta2 == 1 && data == 0xFFFF && released;
            // (clause 45's turnaround is taken as 10, as Python's `decl/mdio.toml`: its start, 00 after the ones, is
            // what a select line's fall gives, a CS read by a free-running clock, whose bits stay 0 through it)
            let ok45 = st == 0 && ta1 == 1 && ta2 == 0 && released;
            if ok22 || ok45 || nobody {
                let name = if st == 1 {
                    ["?", "W", "R", "?"][op as usize]
                } else {
                    ["ADDR", "W", "RINC", "R"][op as usize]
                };
                let mut m = Map::new();
                m.insert("s".into(), json!(ticks[i]));
                m.insert("e".into(), json!(ticks[st0 + 31]));
                m.insert("clause".into(), json!(if st == 1 { 22 } else { 45 }));
                m.insert("op".into(), json!(name));
                m.insert("phy".into(), json!(phy));
                m.insert(if st == 1 { "reg" } else { "dev" }.into(), json!(reg));
                m.insert("data".into(), json!(data));
                if nobody {
                    m.insert("answered".into(), json!(false));
                }
                m.insert("_changes".into(), json!(f.windows(2).filter(|w| w[0] != w[1]).count()));
                out.push(Value::Object(m));
                i = st0 + 32;
                continue;
            }
            i = j.max(i + 1);
            continue;
        }
        i += 1;
    }
    out
}

/// Clause 45's register addresses followed: ADDR sets a device's (port and device) address, a write or a read is at
/// it (`addr`), a read-and-increment steps it after reading.
fn follow_addresses(frames: &mut [Value]) {
    let mut at: std::collections::HashMap<(i64, i64), i64> = Default::default();
    for f in frames.iter_mut() {
        if f["clause"] != json!(45) {
            continue;
        }
        let key = (f["phy"].as_i64().unwrap_or(0), f["dev"].as_i64().unwrap_or(0));
        let op = f["op"].as_str().unwrap_or("").to_string();
        if op == "ADDR" {
            at.insert(key, f["data"].as_i64().unwrap_or(0));
        } else if let Some(a) = at.get_mut(&key) {
            f["addr"] = json!(*a);
            if op == "RINC" {
                *a = (*a + 1) & 0xFFFF;
            }
        }
    }
}

/// The MDIO reading of (mdc, mdio), or None.
fn read(view: &View, mdc: &Channel, mdio: &Channel) -> Option<Candidate> {
    let d: Vec<f64> = mdc.edges.windows(2).map(|w| (w[1] - w[0]) as f64).collect();
    if d.len() < 64 {
        return None;
    }
    let half = median(&d);
    let k = ((0.3 * half) as i64).max(2);
    // (short runs out, the shortest first: a pulse taken out with its own two changes. Dropping each change within k
    // of the one before took a crosstalk pulse inside MDC's high with the high's first part, the rise moved to the
    // pulse's end, past the PHY's next bit: a read's turnaround read 11, the frame lost - protomix-264 + xtalk:0.3)
    let ce = shortest_first(mdc.edges, k);
    let de = shortest_first(mdio.edges, k);
    // (MDIO changes once a bit at most, MDC twice: counted as the lines settle, a neighbour's crosstalk on MDIO -
    // a thousand pulses beside S/PDIF, protomix-342 + xtalk:0.3 - no change of it)
    if de.len() > ce.len() {
        return None;
    }
    let cc = Channel::new(mdc.name, mdc.initial, &ce);
    let dc = Channel::new(mdio.name, mdio.initial, &de);
    // MDIO keeps to MDC as its data: a line mostly idling high meets the preamble's ones by itself
    let keeps = crate::sync::keeping(&de, &cc);
    let rises = edges_to(&cc, 1);
    let mut frames = vec![];
    let mut windows = 0usize;
    let mut whole = 0usize;
    // (MDIO's zeros, and those of them the frames hold: the line at rest is ones)
    let (mut zeros, mut told) = (0usize, 0usize);
    for (a, b) in bursts(&ce) {
        let lo = rises.partition_point(|&x| x < a);
        let hi = rises.partition_point(|&x| x <= b);
        if hi - lo < 64 {
            continue;
        }
        windows += 1;
        let t = &rises[lo..hi];
        let bits: Vec<u8> = t.iter().map(|&x| dc.level_at(x)).collect();
        let got = frames_in(&bits, t);
        // (a burst of less than two frames the recording begins or ends in is a frame cut)
        let cut = (a as f64) < 4.0 * half || ((view.n_samples - b) as f64) < 4.0 * half;
        if got.is_empty() && cut && bits.len() < 128 {
            windows -= 1;
            continue;
        }
        whole += (got.len() == 1 && bits.len() == 64) as usize;
        zeros += bits.iter().filter(|&&b| b == 0).count();
        for f in &got {
            let at = |k: &str| t.partition_point(|&x| Some(x) < f[k].as_i64());
            told += bits[at("s")..=at("e")].iter().filter(|&&b| b == 0).count();
        }
        frames.extend(got);
    }
    // (but where each burst of MDC is a frame, whole, the frames say it: the controller puts its bits out as MDC falls and
    // the PHY as it rises, a sample or two after, so that no one phase holds most of the changes - a LAN8720 at six
    // samples a period)
    let sure = whole >= WHOLE_SURE && whole as f64 >= WHOLE * windows as f64;
    if frames.is_empty() || keeps < DATA_KEEPS && !sure {
        return None;
    }
    follow_addresses(&mut frames);
    // (a clock that runs on is one window: what else the line says there no frame explains - another clock, stopped now
    // and then, met a frame's ones, start and turnaround once in a hundred thousand bits)
    let explained = told as f64 / zeros.max(1) as f64;
    let fit = (frames.len() as f64 / windows.max(1) as f64).min(explained);
    // (where MDC runs for a frame and stops, each burst's 64 clocks tell of it too: a frame's evidence counts twice)
    let each = if whole == windows { 2.0 } else { 1.0 };
    let quantity = 1.0 - (-each * frames.len() as f64 / SCALE).exp();
    // (a read nobody answers is told from another by what it asks)
    let datas: Vec<i64> = frames
        .iter()
        .filter_map(|f| match f["answered"] == json!(false) {
            true => Some(-1 - (f["phy"].as_i64()? << 5) - f["reg"].as_i64()?),
            false => f["data"].as_i64(),
        })
        .collect();
    // the same again and again is a periodic line's, but where the clock runs for a frame and stops: a link's status
    // polled, the same each time
    let degenerate = if whole >= 2 && whole as f64 >= WHOLE * windows as f64 {
        1.0
    } else {
        let mut c = std::collections::HashMap::new();
        for &v in &datas {
            *c.entry(v).or_insert(0usize) += 1;
        }
        let top = c.values().max().copied().unwrap_or(0) as f64 / datas.len().max(1) as f64;
        if datas.len() < 4 || top <= 0.5 {
            1.0
        } else {
            (1.0 - (top - 0.5) / 0.5).max(0.05)
        }
    };
    // a frame whose 32 bits after the preamble change at most twice is a run of zeros (or a step) after a run of ones:
    // a square wave's halves (an I2S word select's slots of 32 clocks), no frame's fields; nearly all such frames, no
    // MDIO (as I2S's square words)
    let steps = frames
        .iter_mut()
        .filter_map(|f| f.as_object_mut()?.remove("_changes")?.as_u64())
        .filter(|&c| c <= STEP_CHANGES)
        .count() as f64
        / frames.len() as f64;
    let square = if frames.len() < 4 || steps <= 0.9 {
        1.0
    } else {
        (1.0 - (steps - 0.9) / 0.1).max(0.05)
    };
    let score = fit * quantity * (0.5 + 0.5 * degenerate) * square;
    let mut evidence = Map::new();
    evidence.insert("square_frames".into(), json!(steps));
    evidence.insert("frames".into(), json!(frames.len()));
    evidence.insert("bursts".into(), json!(windows));
    evidence.insert("explained".into(), json!(explained));
    evidence.insert("degenerate".into(), json!(degenerate));
    evidence.insert("keeps_to_mdc".into(), json!(keeps));
    let mut params = Map::new();
    params.insert("clock_hz".into(), json!(view.rate / (2.0 * half)));
    let layers = crate::claim::raw(serde_json::to_string(&json!({ "frames": frames })).unwrap());
    Some(Candidate {
        protocol: "mdio".into(),
        roles: [
            ("mdc".to_string(), mdc.name.to_string()),
            ("mdio".to_string(), mdio.name.to_string()),
        ]
        .into(),
        score,
        alt: None,
        params,
        evidence,
        layers,
    })
}

/// The MDIO readings of a part: each line of 64 changes or more as MDC, each other line as MDIO (changing no more
/// often than MDC as the two settle: `read`).
pub fn candidates(view: &View) -> Vec<Candidate> {
    let mut out = vec![];
    let act: Vec<&Channel> = view.channels.iter().filter(|c| c.edges.len() >= 2).collect();
    for c in &act {
        if c.edges.len() < 64 {
            continue;
        }
        for d in &act {
            if d.name != c.name {
                out.extend(read(view, c, d));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Frames of 64 bits, MDC at 20 ticks a bit and stopped between them, MDIO at rest high.
    fn sent(frames: &[[u32; 5]]) -> Vec<crate::Claim> {
        let (mut mdc, mut mdio, mut t, mut ld) = (vec![], vec![], 100i64, 1u8);
        for &[op, phy, reg, ta, data] in frames {
            let mut b = vec![1u8; 32];
            for (v, n) in [(1, 2), (op, 2), (phy, 5), (reg, 5), (ta, 2), (data, 16)] {
                b.extend((0..n).rev().map(|k| ((v >> k) & 1) as u8));
            }
            for x in b.into_iter().chain([1]).enumerate() {
                if x.1 != ld {
                    mdio.push(t);
                    ld = x.1;
                }
                if x.0 < 64 {
                    mdc.extend([t + 10, t + 20]);
                }
                t += 20;
            }
            t += 500;
        }
        let v = View::new(
            1e6,
            t + 100,
            vec![Channel::new("MDC", 0, &mdc), Channel::new("MDIO", 1, &mdio)],
        )
        .unwrap();
        crate::analyze(&v, &Value::Null)
    }

    #[test]
    fn reads_no_phy_answers() {
        // a scan of the addresses, and one register asked again and again: the pull-up's ones for the turnaround and
        // the data (read as SPI, likely, before)
        let scan: Vec<[u32; 5]> = (0..8).map(|p| [2, p, 2, 3, 0xFFFF]).collect();
        for frames in [&scan[..], &[[2, 0, 1, 3, 0xFFFF]; 8]] {
            let c = sent(frames);
            assert_eq!(
                (c[0].protocol.as_str(), c[0].verdict.as_str()),
                ("mdio", "confirmed"),
                "{c:?}"
            );
            let lay: Value = serde_json::from_str(c[0].layers.get()).unwrap();
            let f = lay["frames"].as_array().unwrap();
            assert!(
                f.len() == frames.len() && f.iter().all(|f| f["answered"] == false),
                "{lay}"
            );
        }
    }

    #[test]
    fn a_status_polled_is_no_periodic_line() {
        // a link's status read again and again, the same each time (confirmed as SPI before)
        let c = sent(&[[2, 1, 1, 2, 0x782D]; 20]);
        assert_eq!(
            (c[0].protocol.as_str(), c[0].verdict.as_str()),
            ("mdio", "confirmed"),
            "{c:?}"
        );
    }

    #[test]
    fn reads_clause_22() {
        // two frames: write phy 1 reg 0 data 0x1140, read phy 1 reg 2 data 0x0141; MDC period 20, MDIO set on falls
        let mut bits: Vec<Vec<u8>> = vec![];
        for (op, phy, reg, data) in [(1u32, 1u32, 0u32, 0x1140u32), (2, 1, 2, 0x0141)] {
            let mut b = vec![1u8; 32];
            b.extend([0, 1]);
            b.extend((0..2).rev().map(|k| ((op >> k) & 1) as u8));
            b.extend((0..5).rev().map(|k| ((phy >> k) & 1) as u8));
            b.extend((0..5).rev().map(|k| ((reg >> k) & 1) as u8));
            b.extend([1, 0]);
            b.extend((0..16).rev().map(|k| ((data >> k) & 1) as u8));
            bits.push(b);
        }
        let (mut mdc, mut mdio, mut t, mut ld) = (vec![], vec![], 100i64, 1u8);
        for b in &bits {
            for &x in b {
                if x != ld {
                    mdio.push(t);
                    ld = x;
                }
                t += 10;
                mdc.push(t);
                t += 10;
                mdc.push(t);
            }
            t += 500;
        }
        if ld != 1 {
            mdio.push(t);
        }
        let v = View::new(
            1e6,
            t + 100,
            vec![Channel::new("MDC", 0, &mdc), Channel::new("MDIO", 1, &mdio)],
        )
        .unwrap();
        let c = candidates(&v)
            .into_iter()
            .find(|c| c.roles["mdc"] == "MDC")
            .expect("an MDIO reading");
        let lay: Value = serde_json::from_str(c.layers.get()).unwrap();
        assert_eq!(lay["frames"][0]["op"], json!("W"));
        assert_eq!(lay["frames"][1]["data"], json!(0x0141));
        assert!(c.score > 0.6, "{:?}", c.evidence);
    }
}
