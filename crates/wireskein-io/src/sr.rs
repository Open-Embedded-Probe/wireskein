//! A sigrok session (`.sr`, Python's `_engine/srio.py`): one rate for every channel, the logic samples in chunks
//! (`logic-1-1`, `logic-1-2`, ...) of `unitsize` bytes a sample, read a block at a time and kept as each line's
//! changes. `wireskein/sr-extra.json` (written by WireSkein) gives back the exact tick, each channel's step and
//! phase, the capture's id and meta. Analog channels (`analog-1-K-N`, float32 volts at the tick rate) are read as
//! Python's `read_sr` reads them: written by WireSkein, a raw channel's values from `wireskein/analog-K.raw`, a volts
//! channel's own samples at its own rate; else every tick's value. They are also named among the channels not read
//! as logic.

use crate::sound::{pair, whole};
use crate::{Analog, Capture, Kind, Line, Part, limit_denominator};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::io::{Cursor, Read};

pub const EXTRA: &str = "wireskein/sr-extra.json";

/// What the capture lost, as WireSkein left it in another format's file (`extra`: its own data there): the capture is
/// a failed one still (wireskein-format §3.4).
pub(crate) fn lost_of(extra: &Value) -> Vec<Value> {
    let kept = extra["lost"].as_array().or_else(|| extra["meta"]["lost"].as_array());
    let mut lost: Vec<Value> = kept.into_iter().flatten().filter(|x| x.is_object()).cloned().collect();
    for x in &mut lost {
        // (one part is all there is in it)
        x["after_part"] = json!(x["after_part"].as_i64().unwrap_or(-1).clamp(-1, 0));
        if !x["reason"].is_string() {
            x["reason"] = json!("lost");
        }
    }
    if lost.is_empty() && extra["meta"]["complete"] == json!(false) {
        lost.push(json!({"after_part": -1, "stopped": false, "reason": "of a capture that lost data"}));
    }
    lost
}
const BLOCK: usize = 1 << 20; // samples read at a time

/// The metadata's sections (each line stands alone: sigrok 0.2 indented a probe's trigger on a line of its own).
pub(crate) fn metadata(text: &str) -> BTreeMap<String, BTreeMap<String, String>> {
    let mut out: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut sect = String::new();
    for line in text.lines() {
        let t = line.trim();
        if t.starts_with('[') && t.ends_with(']') {
            sect = t[1..t.len() - 1].to_string();
            out.entry(sect.clone()).or_default();
        } else if let Some((k, v)) = t.split_once('=') {
            out.entry(sect.clone())
                .or_default()
                .insert(k.trim().to_lowercase(), v.trim().to_string());
        }
    }
    out
}

pub(crate) fn rate_of(text: &str) -> Result<f64, String> {
    let t = text.trim().to_lowercase();
    let (num, unit) = t.split_at(t.find(|c: char| !(c.is_ascii_digit() || c == '.')).unwrap_or(t.len()));
    let mult = match unit.trim() {
        "hz" => 1.0,
        "khz" => 1e3,
        "mhz" => 1e6,
        "ghz" => 1e9,
        _ => return Err(format!("unknown samplerate {text:?}")),
    };
    (num.parse::<f64>().ok())
        .map(|x| x * mult)
        .filter(|&r| r > 0.0 && r <= 1e15)
        .ok_or_else(|| format!("unknown samplerate {text:?}"))
}

/// A sigrok session read.
pub fn read(bytes: &[u8]) -> Result<Capture, String> {
    read_from(Cursor::new(bytes))
}

/// The bytes a sample of its logic lines takes in a session (`unitsize`: line k of the device at bit k), as its
/// metadata says; none said: one.
pub fn unit_bytes<R: Read + std::io::Seek>(r: R) -> Result<usize, String> {
    let mut z = zip::ZipArchive::new(r).map_err(|e| e.to_string())?;
    let mut text = String::new();
    z.by_name("metadata")
        .map_err(|e| e.to_string())?
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    let md = metadata(&text);
    md.get("device 1").map_or(Ok(1), unitsize_of)
}

/// The bytes a sample of the logic lines takes, by the device's `unitsize`.
pub(crate) fn unitsize_of(dev: &BTreeMap<String, String>) -> Result<usize, String> {
    let said = dev.get("unitsize").map_or("1", |v| v.trim());
    (said.parse().ok())
        .filter(|n| (1..=8).contains(n))
        .ok_or_else(|| format!("a .sr sample of {said} bytes: up to 8 (64 channels) read"))
}

/// The channels the device says it has (none said: every bit of a sample).
pub(crate) fn total_of(dev: &BTreeMap<String, String>, unitsize: usize) -> Result<usize, String> {
    dev.get("total probes").map_or(Ok(unitsize * 8), |v| {
        v.trim().parse().map_err(|_| format!("a .sr of {v:?} probes"))
    })
}

/// What WireSkein wrote into a session beside sigrok's own (`EXTRA`; none, or another version's: null).
pub(crate) fn extra_of<R: Read + std::io::Seek>(z: &mut zip::ZipArchive<R>) -> Result<Value, String> {
    let Ok(mut f) = z.by_name(EXTRA) else {
        return Ok(Value::Null);
    };
    let mut s = String::new();
    f.read_to_string(&mut s).map_err(|e| e.to_string())?;
    let extra: Value = serde_json::from_str(&s).map_err(|e| format!("{EXTRA}: {e}"))?;
    Ok(match extra["format"] == json!("wireskein-sr-extra/1") {
        true => extra,
        false => Value::Null,
    })
}

/// The samples of `data` (`unitsize` bytes each, the lowest first) with their index, those alone that differ from the
/// one before when `changed` (`last`: the sample before the first, None at the start; the last one after). Samples all
/// as the one before them are passed over 64 at a time, then 8.
pub(crate) fn each_sample(
    data: &[u8],
    unitsize: usize,
    changed: bool,
    last: &mut Option<u64>,
    mut at: impl FnMut(usize, u64),
) {
    let n = data.len() / unitsize;
    let still = |i: usize, many: usize| {
        i > 0 && i + many <= n && {
            let (a, long) = (i * unitsize, many * unitsize);
            data[a..a + long] == data[a - unitsize..a - unitsize + long]
        }
    };
    let mut i = 0;
    while i < n {
        let over = [64, 8].into_iter().find(|&k| still(i, k));
        if let Some(many) = over.filter(|_| changed && i.is_multiple_of(8)) {
            i += many;
            continue;
        }
        let s = &data[i * unitsize..(i + 1) * unitsize];
        let v = s.iter().rev().fold(0u64, |a, &x| (a << 8) | x as u64);
        if !changed || *last != Some(v) {
            *last = Some(v);
            at(i, v);
        }
        i += 1;
    }
}

/// A sigrok session read from a reader (a file on disk: its chunks decompressed as they are read).
pub fn read_from<R: Read + std::io::Seek>(r: R) -> Result<Capture, String> {
    let mut z = zip::ZipArchive::new(r).map_err(|e| e.to_string())?;
    let mut text = String::new();
    z.by_name("metadata")
        .map_err(|e| e.to_string())?
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    let md = metadata(&text);
    let dev = md.get("device 1").ok_or("no [device 1] in the metadata")?;
    let rate = rate_of(
        dev.get("samplerate")
            .ok_or("the .sr gives no samplerate (its metadata has none); analysis needs the sample rate")?,
    )?;
    let unitsize = unitsize_of(dev)?;
    let prefix = dev.get("capturefile").cloned().unwrap_or_else(|| "logic-1".into());
    let mut names: BTreeMap<usize, String> = dev
        .iter()
        .filter_map(|(k, v)| Some((k.strip_prefix("probe")?.parse::<usize>().ok()?, v.clone())))
        .collect();
    let mut analog: BTreeMap<usize, String> = dev
        .iter()
        .filter_map(|(k, v)| Some((k.strip_prefix("analog")?.parse::<usize>().ok()?, v.clone())))
        .collect();
    let mut chunks: Vec<(i64, String)> = crate::zip_names(&z)
        .into_iter()
        .filter(|n| *n == prefix || n.starts_with(&format!("{prefix}-")))
        .map(|n| {
            let k = if n == prefix {
                0
            } else {
                n.rsplit('-').next().and_then(|x| x.parse().ok()).unwrap_or(0)
            };
            (k, n.to_string())
        })
        .collect();
    chunks.sort();
    // (a scope's session: voltages and no logic lines, nor a word of how many)
    let total = if chunks.is_empty() && !analog.is_empty() && !dev.contains_key("total probes") {
        0
    } else {
        total_of(dev, unitsize)?
    };
    let extra = extra_of(&mut z)?;
    crate::own_names(names.values_mut().chain(analog.values_mut()), &extra);
    crate::distinct(names.values_mut().chain(analog.values_mut()));
    let bits: Vec<usize> = if names.is_empty() {
        (0..total.min(unitsize * 8)).collect()
    } else {
        names.keys().filter_map(|b| b.checked_sub(1)).collect()
    };
    let bits: Vec<usize> = bits.into_iter().filter(|&b| b < unitsize * 8).collect();
    let lname = |b: usize| names.get(&(b + 1)).cloned().unwrap_or_else(|| format!("bit{b}"));
    // each line read at its own step and phase (step 1 unless the extra says): its samples at phase + k * step
    let mut plan: Vec<(usize, String, i64, i64)> = vec![];
    for &b in &bits {
        let n = lname(b);
        let own = |k: &str| whole(&extra["channels"][&n][k], &format!("{n}: its {k}"));
        let (s, p) = (own("step")?.unwrap_or(1), own("phase")?.unwrap_or(0));
        crate::sound::grid(s, p).map_err(|e| format!("{n}: {e}"))?;
        plan.push((b, n, s, p));
    }
    let mut state: Vec<(Option<u8>, u8, Vec<i64>)> = vec![(None, 0, vec![]); plan.len()];
    let mut first_sample: Option<u64> = None;
    let every_tick = plan.iter().all(|&(_, _, step, phase)| step == 1 && phase == 0);
    let mut last: Option<u64> = None;
    let mut idx: i64 = 0;
    let mut buf = vec![0u8; BLOCK * unitsize];
    let mut carry: Vec<u8> = vec![];
    for (_, name) in &chunks {
        let mut f = z.by_name(name).map_err(|e| e.to_string())?;
        loop {
            let got = f.read(&mut buf).map_err(|e| e.to_string())?;
            if got == 0 {
                break;
            }
            carry.extend_from_slice(&buf[..got]);
            let whole = carry.len() / unitsize * unitsize;
            // (the samples as the one before passed over where every line is of one tick a sample: most of a capture)
            each_sample(&carry[..whole], unitsize, every_tick, &mut last, |i, v| {
                let idx = idx + i as i64;
                first_sample.get_or_insert(v);
                for (st, &(b, _, step, phase)) in state.iter_mut().zip(&plan) {
                    if idx < phase || (idx - phase) % step != 0 {
                        continue;
                    }
                    let lv = ((v >> b) & 1) as u8;
                    match st.0 {
                        None => {
                            st.0 = Some(lv);
                            st.1 = lv;
                        }
                        Some(_) if lv != st.1 => {
                            st.2.push(idx);
                            st.1 = lv;
                        }
                        _ => {}
                    }
                }
            });
            idx += (whole / unitsize) as i64;
            carry.drain(..whole);
        }
    }
    let n_ticks = idx;
    let mut lines = vec![];
    for (st, (b, name, step, phase)) in state.into_iter().zip(plan) {
        // a line of its own phase starts at the capture's first sample's level (as srio.read_sr)
        let initial = if phase > 0 {
            first_sample.map_or(0, |v| ((v >> b) & 1) as u8)
        } else {
            st.0.unwrap_or(0)
        };
        lines.push(Line {
            name: name.clone(),
            initial,
            edges: st.2,
            step,
            phase,
            reduction: None,
            acquisition: extra["channels"][&name]["acquisition"]
                .as_object()
                .cloned()
                .unwrap_or_default(),
        });
    }
    let own_tick = pair(&extra["tick_hz"], "tick_hz")?;
    let tick_hz = own_tick.unwrap_or_else(|| limit_denominator(rate));
    let mut meta: Map<String, Value> = extra["meta"].as_object().cloned().unwrap_or_default();
    meta.insert("unitsize".into(), json!(unitsize));
    let skipped: Vec<Value> = analog
        .values()
        .map(|n| json!({"name": n, "encoding": "analog-f32", "analog": true}))
        .collect();
    let mut traces = vec![];
    // the longest analog channel's ticks: a .sr has a value for each, however slow the channel's own samples are
    let mut longest = 0;
    // the tick a .sr's samples are at: the extra's, else its samplerate (as Python's Fraction(round(rate)))
    let sr_tick = own_tick.unwrap_or((rate.round_ties_even() as i64, 1));
    for (idx, name) in &analog {
        let mut parts: Vec<(i64, String)> = crate::zip_names(&z)
            .into_iter()
            .filter_map(|n| {
                let k = n.strip_prefix(&format!("analog-1-{idx}-"))?.parse::<i64>().ok()?;
                Some((k, n.to_string()))
            })
            .collect();
        parts.sort();
        let mut raw = vec![];
        for (_, n) in &parts {
            z.by_name(n)
                .map_err(|e| e.to_string())?
                .read_to_end(&mut raw)
                .map_err(|e| e.to_string())?;
        }
        if raw.len() % 4 != 0 {
            return Err(format!("{name}: {} bytes of samples of 4", raw.len()));
        }
        let vals: Vec<f64> = raw
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes(*b) as f64)
            .collect();
        longest = longest.max(vals.len() as i64);
        let info = &extra["analog"][name];
        let acquisition = info["acquisition"].as_object().cloned().unwrap_or_default();
        let terms = |k: &str| pair(&info[k], &format!("{name}: its {k}"))?.ok_or_else(|| format!("{name}: no {k}"));
        let file = info["file"]
            .as_str()
            .filter(|f| crate::zip_names(&z).iter().any(|n| n == f))
            .map(String::from);
        let trace = if let (Some(f), true) = (file, info.is_object()) {
            // written by WireSkein: the raw values come back
            let width = whole(&info["width"], &format!("{name}: its width"))?.unwrap_or(16);
            let mut data = vec![];
            z.by_name(&f)
                .map_err(|e| e.to_string())?
                .read_to_end(&mut data)
                .map_err(|e| e.to_string())?;
            let size = (width / 8) as usize;
            if ![1, 2, 4].contains(&size) || data.len() % size != 0 {
                return Err(format!("{name}: {} bytes of samples of {width} bits", data.len()));
            }
            let values = data
                .chunks_exact(size)
                .map(|b| match size {
                    1 => b[0] as f64,
                    2 => u16::from_le_bytes([b[0], b[1]]) as f64,
                    _ => u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f64,
                })
                .collect();
            Analog {
                name: name.clone(),
                encoding: "analog".into(),
                rate_hz: terms("rate_hz")?,
                t0_ticks: terms("t0_ticks")?,
                width,
                value_bits: info["value_bits"].as_i64(),
                zero: info["zero"].as_f64(),
                scale_nv: info["scale_nv"].as_f64(),
                unit: info["unit"].as_str().unwrap_or("V").into(),
                values,
                acquisition,
            }
        } else if info.is_object() {
            // volts written by WireSkein at its own rate: its samples picked from the ticks
            let rate_hz = terms("rate_hz")?;
            let t0_ticks = terms("t0_ticks")?;
            let per = ((sr_tick.0 as i128 * rate_hz.1 as i128) / (sr_tick.1 as i128 * rate_hz.0.max(1) as i128)).max(1)
                as usize;
            let t0 = t0_ticks.0.div_euclid(t0_ticks.1.max(1)).max(0) as usize;
            let n = info["n"].as_u64().unwrap_or(u64::MAX) as usize;
            Analog {
                name: name.clone(),
                encoding: "analog-f32".into(),
                rate_hz,
                t0_ticks,
                width: 16,
                value_bits: None,
                zero: None,
                scale_nv: None,
                unit: info["unit"].as_str().unwrap_or("V").into(),
                values: vals.iter().skip(t0).step_by(per).take(n).copied().collect(),
                acquisition,
            }
        } else {
            Analog {
                name: name.clone(),
                encoding: "analog-f32".into(),
                rate_hz: sr_tick,
                t0_ticks: (0, 1),
                width: 16,
                value_bits: None,
                zero: None,
                scale_nv: None,
                unit: "V".into(),
                values: vals,
                acquisition,
            }
        };
        traces.push(trace);
    }
    let lost = lost_of(&extra);
    // no logic: as long as the longest analog channel
    let n_ticks = if n_ticks > 0 { n_ticks } else { longest };
    crate::sound::sound(Capture {
        kind: Kind::Sr,
        tick_hz,
        id: extra["id"].as_str().map(String::from),
        complete: lost.is_empty(),
        lost,
        layout: "timeline".into(),
        n_parts: 1,
        meta: meta.clone(),
        parts: vec![Part {
            part: 0,
            parts: None,
            ticks: n_ticks,
            tick0: Some(0),
            meta,
            lines,
            events: vec![],
            analog: traces,
            skipped,
        }],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_samples_that_differ_are_told_however_they_are_cut() {
        // stretches of no pattern between ones that hold their sample
        let mut x = 99u64;
        let mut next = |of: u64| {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (x >> 33) % of
        };
        for unitsize in [1, 2, 3] {
            let mut samples: Vec<u64> = vec![];
            while samples.len() < 5000 {
                let v = next(1 << (8 * unitsize));
                let long = if next(3) == 0 { next(400) } else { next(12) };
                samples.extend(std::iter::repeat_n(v, 1 + long as usize));
            }
            let bytes: Vec<u8> = (samples.iter())
                .flat_map(|v| v.to_le_bytes()[..unitsize].to_vec())
                .collect();
            let mut want: Vec<(usize, u64)> = samples.iter().copied().enumerate().collect();
            let mut all = vec![];
            each_sample(&bytes, unitsize, false, &mut None, |i, v| all.push((i, v)));
            assert_eq!(all, want);
            want.dedup_by_key(|(_, v)| *v);
            for piece in [1, 7, 8, 100, 9000] {
                let (mut last, mut got) = (None, vec![]);
                for (k, d) in bytes.chunks(piece * unitsize).enumerate() {
                    each_sample(d, unitsize, true, &mut last, |i, v| got.push((k * piece + i, v)));
                }
                assert_eq!(got, want, "{unitsize} bytes a sample, {piece} at a time");
            }
        }
    }
}
