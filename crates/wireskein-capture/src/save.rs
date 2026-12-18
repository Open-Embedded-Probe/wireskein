//! A capture written out: as WireSkein's capture (wireskein-io, for its writers: `to_capture`, `save`) and as one
//! JSON document with its lines' data (for Python: `to_doc`).

use crate::error::{Error, Result};
use crate::packed;
use crate::parts::{self as pt, Acquired, Chan, Data, Loss, Part};
use crate::ratio;
use crate::spool::{Format, SegmentInfo, Spool};
use serde_json::{Map, Value, json};
use std::path::Path;

/// Python's `format(x, "g")`.
pub fn fmt_g(x: f64) -> String {
    wireskein_io::pyfmt::g(x, 6)
}

/// A part's length: the probe's (its samples) when a line runs at a coarser step, else its channels' latest end
/// (an analog line's at `tick`).
fn part_ticks(p: &Part, tick: ratio::Ratio) -> i64 {
    let end = p
        .channels
        .iter()
        .map(|c| match c {
            Chan::Analog(a) => a.end_at(tick),
            c => c.end() as i64,
        })
        .max()
        .unwrap_or(0);
    if p.channels.iter().any(|c| !c.is_analog() && c.step() > 1) {
        if let Some(s) = p.samples {
            return s as i64;
        }
        let whole = p
            .channels
            .iter()
            .filter(|c| matches!(c, Chan::Bits { step: 1, .. }))
            .map(|c| c.end() as i64)
            .max();
        return whole.unwrap_or(end);
    }
    end
}

/// A capture as WireSkein's (wireskein-io, for its writers): each part's lines as their changes, a change_latch line
/// as its events; `extra_meta` (source, requested_rate, ...) before the capture's own.
pub fn to_capture(a: &Acquired, extra_meta: &Map<String, Value>) -> Result<wireskein_io::Capture> {
    capture_of(a, extra_meta, false)
}

/// The same, a stream's files on disk (its lines' bits in `temp_dir`) each removed as soon as its line's changes are
/// made: the room the bits took gives way to the record as it is put together, so a stream's files and its record
/// are not held side by side (§85). For a caller that is done with the files (it removes `temp_dir` after).
pub fn to_capture_spending(a: &Acquired, extra_meta: &Map<String, Value>) -> Result<wireskein_io::Capture> {
    capture_of(a, extra_meta, true)
}

fn capture_of(a: &Acquired, extra_meta: &Map<String, Value>, spend: bool) -> Result<wireskein_io::Capture> {
    let mut meta = extra_meta.clone();
    for (k, v) in &a.meta {
        meta.insert(k.clone(), v.clone());
    }
    let mut parts = vec![];
    let tick = ratio::Ratio::from(a.tick_hz);
    for (k, p) in a.all_parts().iter().enumerate() {
        let mut lines = vec![];
        let mut events = vec![];
        let mut analog = vec![];
        for c in &p.channels {
            let acq: Map<String, Value> = match c {
                Chan::Bits { pin, .. } | Chan::Reduced { pin, .. } => {
                    [("pin".to_string(), json!(pin))].into_iter().collect()
                }
                Chan::Analog(x) => x.acquisition.clone(),
            };
            match c {
                Chan::Analog(x) => {
                    let w = (x.width / 8).max(1) as usize;
                    let values = x
                        .data
                        .chunks_exact(w)
                        .map(|b| {
                            let mut v = 0u64;
                            for (j, byte) in b.iter().enumerate() {
                                v |= (*byte as u64) << (8 * j);
                            }
                            v as f64
                        })
                        .collect();
                    analog.push(wireskein_io::Analog {
                        name: x.name.clone(),
                        encoding: "analog".into(),
                        rate_hz: x.rate.pair(),
                        t0_ticks: x.t0.pair(),
                        width: x.width as i64,
                        value_bits: x.value_bits.map(|b| b as i64),
                        zero: x.zero.map(|z| z as f64),
                        scale_nv: x.scale_nv.map(|s| s as f64),
                        unit: "V".into(),
                        values,
                        acquisition: acq,
                    });
                }
                Chan::Bits {
                    name, data, n, step, ..
                } => {
                    let (initial, edges) = match data {
                        // a stream's line on disk read a piece at a time: its bits are not held whole beside the
                        // record (6 s of 200 MS/s are 150 MB a line, §85)
                        Data::File(p) => {
                            let got = file_edges(p, *n as usize, *step as i64, EDGES_PIECE);
                            if spend {
                                let _ = std::fs::remove_file(p);
                            }
                            got?
                        }
                        Data::Mem(bits) => wireskein_io::packed_edges(bits, *n as usize, *step as i64, 0),
                    };
                    lines.push(wireskein_io::Line {
                        name: name.clone(),
                        initial,
                        edges,
                        step: *step as i64,
                        phase: 0,
                        reduction: None,
                        acquisition: acq,
                    });
                }
                Chan::Reduced {
                    name,
                    kind,
                    data,
                    n,
                    step,
                    start_level,
                    ..
                } if *kind == pt::CHANGE_LATCH => {
                    let (mut ks, mut levels, mut counts) = (vec![], vec![], vec![]);
                    let mut before = *start_level;
                    for j in 0..*n as usize {
                        let (lv, ch) = (packed::bit(data, 2 * j), packed::bit(data, 2 * j + 1));
                        if ch == 1 {
                            ks.push(j as i64);
                            levels.push(lv);
                            counts.push(if lv != before { 1 } else { 2 });
                        } else if lv != before {
                            return Err(Error::Protocol(format!(
                                "{name}: interval {j} ends at {lv} after {before} with its change bit 0"
                            )));
                        }
                        before = lv;
                    }
                    events.push(wireskein_io::Events {
                        name: name.clone(),
                        step: *step as i64,
                        phase: 0,
                        n: *n as i64,
                        start_level: *start_level,
                        quanta: ks,
                        levels,
                        counts,
                        reduction: Some("change_latch".into()),
                        acquisition: acq,
                    });
                }
                Chan::Reduced {
                    name,
                    kind,
                    data,
                    n,
                    step,
                    ..
                } => {
                    let (initial, edges) = wireskein_io::packed_edges(data, *n as usize, *step as i64, 0);
                    lines.push(wireskein_io::Line {
                        name: name.clone(),
                        initial,
                        edges,
                        step: *step as i64,
                        phase: 0,
                        reduction: Some(pt::carriage_name(*kind).into()),
                        acquisition: acq,
                    });
                }
            }
        }
        parts.push(wireskein_io::Part {
            part: k,
            parts: None,
            ticks: part_ticks(p, tick),
            tick0: p.tick0,
            meta: p.meta.clone(),
            lines,
            events,
            analog,
            skipped: vec![],
        });
    }
    let lost: Vec<Value> = a.lost.iter().map(Loss::to_json).collect();
    Ok(wireskein_io::Capture {
        kind: wireskein_io::Kind::WireSkein,
        tick_hz: wireskein_io::fraction(a.tick_hz.0 as i64, a.tick_hz.1 as i64),
        id: None,
        complete: lost.is_empty(),
        lost,
        layout: a.layout.clone(),
        n_parts: parts.len(),
        meta,
        parts,
    })
}

/// The bytes of a line's bits on disk read at a time to make its changes (`file_edges`).
const EDGES_PIECE: usize = 1 << 20;

/// A line's bits in a file (as `packed`: sample i at bit i % 8 of byte i / 8) as `wireskein_io::packed_edges` makes
/// them into its level at sample 0 and its changes, read `piece` bytes at a time; bytes past the file's end read as 0
/// (as `packed_edges` reads them past its slice).
fn file_edges(p: &Path, n: usize, step: i64, piece: usize) -> Result<(u8, Vec<i64>)> {
    use std::io::Read;
    let io = |e: std::io::Error| Error::Io(format!("{}: {e}", p.display()));
    let mut f = std::fs::File::open(p).map_err(io)?;
    let mut buf = vec![0u8; piece.max(1)];
    let (mut initial, mut level, mut out) = (0u8, 0u8, vec![]);
    let mut at = 0usize;
    while at < n {
        let k = (n - at).min(buf.len() * 8);
        let want = k.div_ceil(8);
        let mut got = 0;
        while got < want {
            let r = f.read(&mut buf[got..want]).map_err(io)?;
            if r == 0 {
                break;
            }
            got += r;
        }
        buf[got..want].fill(0);
        let (first, edges) = wireskein_io::packed_edges(&buf[..want], k, step, at as i64 * step);
        if at == 0 {
            initial = first;
        } else if first != level {
            out.push(at as i64 * step);
        }
        level = first ^ (edges.len() % 2) as u8;
        out.extend(edges);
        at += k;
    }
    Ok((initial, out))
}

/// A capture as one JSON document and its channels' data (for Python: the doc's channels name their data by index
/// into the list, or by a file's path).
pub fn to_doc(a: &Acquired) -> (Value, Vec<Vec<u8>>) {
    let mut datas = vec![];
    let mut parts = vec![];
    for p in a.all_parts() {
        let chans: Vec<Value> = p
            .channels
            .iter()
            .map(|c| match c {
                Chan::Bits {
                    name,
                    data,
                    n,
                    step,
                    pin,
                } => {
                    let (index, path) = match data {
                        Data::Mem(b) => {
                            datas.push(b.clone());
                            (json!(datas.len() - 1), Value::Null)
                        }
                        Data::File(p) => (Value::Null, json!(p.to_string_lossy())),
                    };
                    json!({"kind": "bits", "name": name, "n": n, "step": step, "pin": pin, "data": index,
                           "path": path})
                }
                Chan::Reduced {
                    name,
                    kind,
                    data,
                    n,
                    step,
                    start_level,
                    pin,
                } => {
                    datas.push(data.clone());
                    json!({"kind": "reduced", "reduction": pt::carriage_name(*kind), "name": name, "n": n,
                           "step": step, "pin": pin, "start_level": start_level, "data": datas.len() - 1})
                }
                Chan::Analog(x) => {
                    datas.push(x.data.clone());
                    json!({"kind": "analog", "name": x.name, "n": x.n, "rate": [x.rate.num as i64, x.rate.den as i64],
                           "t0": [x.t0.num as i64, x.t0.den as i64], "width": x.width, "value_bits": x.value_bits,
                           "zero": x.zero, "scale_nv": x.scale_nv, "acquisition": x.acquisition,
                           "data": datas.len() - 1})
                }
            })
            .collect();
        parts.push(json!({"tick0": p.tick0, "meta": p.meta, "samples": p.samples, "channels": chans}));
    }
    let doc = json!({
        "tick_hz": [a.tick_hz.0, a.tick_hz.1],
        "meta": a.meta,
        "one_part": a.parts.is_none(),
        "samples": a.samples,
        "layout": a.layout,
        "lost": a.lost.iter().map(Loss::to_json).collect::<Vec<_>>(),
        "temp_dir": a.temp_dir.as_ref().map(|p| p.to_string_lossy().to_string()),
        "parts": parts,
    });
    (doc, datas)
}

/// A stream's pushes put together as `capture_at` does (for a test that gives the frames itself): the format,
/// whether a loss stops it, the pushes (position, data, segment_info) in the order they came, and an error stop's
/// write position. -> (parts, losses)
pub fn assemble_pushes(
    names: Vec<String>,
    ids: Vec<u16>,
    rate: (u64, u64),
    format: Format,
    stop_on_loss: bool,
    pushes: &[(u64, Vec<u8>, Option<SegmentInfo>)],
    write_pos: Option<u64>,
) -> Result<(Vec<Part>, Vec<Loss>)> {
    let mut s = Spool::new(names, ids, rate, format, stop_on_loss, None);
    for (pos, data, info) in pushes {
        if let Some(i) = info {
            s.segment(*i);
        }
        s.run(*pos, data)?;
        s.work(false, None)?;
    }
    s.finish(write_pos)?;
    Ok(s.take())
}

/// A capture saved to `out` (a WireSkein file, or .sr / .vcd by its suffix), `extra_meta` (source, requested_rate,
/// ...) before its own; a stream's files on disk (`temp_dir`) removed once written, whether or not it was.
pub fn save(a: &Acquired, out: &Path, extra_meta: &Map<String, Value>) -> Result<()> {
    let written = to_capture_spending(a, extra_meta).and_then(|cap| {
        wireskein_io::write::write(out, &cap, &[]).map_err(|e| Error::Io(format!("{}: {e}", out.display())))
    });
    if let Some(d) = &a.temp_dir {
        let _ = std::fs::remove_dir_all(d);
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A line's bits read from its file a piece at a time make the same changes as read whole, whatever the piece
    /// (one byte, odd sizes, longer than the line) and the samples (not whole bytes, a file shorter than them).
    #[test]
    fn a_file_read_in_pieces_makes_the_changes_of_it_whole() {
        let dir = std::env::temp_dir().join(format!("wsk-file-edges-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("l.bits");
        // runs of every length, a byte of all ones and all zeros among them
        let mut bits = vec![];
        let mut x = 7u64;
        for _ in 0..600 {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            bits.push(match x >> 61 {
                0 => 0x00,
                1 => 0xFF,
                _ => (x >> 33) as u8,
            });
        }
        std::fs::write(&p, &bits).unwrap();
        for n in [1usize, 8, 9, 4797, 4800, 5000] {
            for step in [1i64, 3] {
                let whole = wireskein_io::packed_edges(&bits, n, step, 0);
                for piece in [1usize, 3, 7, 64, 599, 4096] {
                    assert_eq!(
                        file_edges(&p, n, step, piece).unwrap(),
                        whole,
                        "n {n} step {step} piece {piece}"
                    );
                }
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
