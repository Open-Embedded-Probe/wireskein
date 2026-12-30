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

/// A rate as text: "10 MS/s", "115.2 kS/s".
pub fn fmt_rate(hz: f64) -> String {
    let (v, u) = match hz {
        _ if hz >= 1e9 => (hz / 1e9, "GS/s"),
        _ if hz >= 1e6 => (hz / 1e6, "MS/s"),
        _ if hz >= 1e3 => (hz / 1e3, "kS/s"),
        _ => (hz, "S/s"),
    };
    let s = format!("{v:.3}");
    format!("{} {u}", s.trim_end_matches('0').trim_end_matches('.'))
}

/// How many channels, in words: "1 logic channel", "8 logic + 1 analog channels".
pub fn channels_said(logic: usize, analog: usize) -> String {
    let said = match (logic, analog) {
        (n, 0) => format!("{n} logic"),
        (0, a) => format!("{a} analog"),
        (n, a) => format!("{n} logic + {a} analog"),
    };
    format!("{said} channel{}", if logic + analog != 1 { "s" } else { "" })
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
    capture_of(a, extra_meta, Lines::Keep)
}

/// The same, a stream's files on disk (its lines' bits in `temp_dir`) each removed as soon as its line's changes are
/// made: the room the bits took gives way to the record as it is put together, so a stream's files and its record
/// are not held side by side (§85). For a caller that is done with the files (it removes `temp_dir` after).
pub fn to_capture_spending(a: &Acquired, extra_meta: &Map<String, Value>) -> Result<wireskein_io::Capture> {
    capture_of(a, extra_meta, Lines::Spend)
}

/// A capture written to `out` as `wireskein_io::write::write` writes `to_capture_spending`'s, `extras` its entries
/// carried as they are: a WireSkein file put together on disk - a stream's lines on disk made into their entries a
/// piece at a time as the file is written, each file removed once read through (`write_wireskein_disk`), so the
/// memory it takes does not grow with the stream and the files and the record do not take their room side by side
/// (rust plan notes §86); a .sr, .vcd or .csv of the lines' changes in memory. For a caller that is done with the
/// files (it removes `temp_dir` after).
pub fn write_spending(
    a: &Acquired,
    out: &Path,
    extra_meta: &Map<String, Value>,
    extras: &[(String, Vec<u8>)],
) -> Result<()> {
    write_spending_as(a, out, extra_meta, extras, None)
}

/// The same with the capture's id (a test's: the same file twice).
pub(crate) fn write_spending_as(
    a: &Acquired,
    out: &Path,
    extra_meta: &Map<String, Value>,
    extras: &[(String, Vec<u8>)],
    id: Option<&str>,
) -> Result<()> {
    let werr = |e: String| Error::Io(format!("{}: {e}", out.display()));
    if !wireskein_io::write::writes_wireskein(out) {
        let mut cap = to_capture_spending(a, extra_meta)?;
        cap.id = id.map(String::from);
        return wireskein_io::write::write(out, &cap, extras).map_err(werr);
    }
    let mut disk = wireskein_io::write::OnDisk::new();
    let mut cap = capture_of(a, extra_meta, Lines::Disk(&mut disk))?;
    cap.id = id.map(String::from);
    wireskein_io::write::write_wireskein_disk(out, &cap, extras, &disk).map_err(werr)
}

/// What `capture_of` does with a line's bits on disk.
enum Lines<'a> {
    /// made into its changes, its files kept
    Keep,
    /// made into its changes, its files removed
    Spend,
    /// left on disk (the line's changes empty), named here by part and name for `write_wireskein_disk`, which
    /// removes them as it writes them
    Disk(&'a mut wireskein_io::write::OnDisk),
}

fn capture_of(a: &Acquired, extra_meta: &Map<String, Value>, mut how: Lines) -> Result<wireskein_io::Capture> {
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
                    let raw = |b: &[u8]| {
                        let mut v = 0u64;
                        for (j, byte) in b.iter().enumerate() {
                            v |= (*byte as u64) << (8 * j);
                        }
                        v as f64
                    };
                    let values = if x.float {
                        let four = x.data.as_chunks::<4>().0.iter();
                        four.map(|b| f64::from(f32::from_le_bytes(*b))).collect()
                    } else {
                        x.data.chunks_exact(w).map(raw).collect()
                    };
                    analog.push(wireskein_io::Analog {
                        name: x.name.clone(),
                        encoding: if x.float { "analog-f32" } else { "analog" }.into(),
                        rate_hz: x.rate.pair(),
                        t0_ticks: x.t0.pair(),
                        width: x.width as i64,
                        value_bits: x.value_bits.map(|b| b as i64),
                        zero: x.zero.map(|z| z as f64),
                        scale_nv: x.scale_nv.map(|s| s as f64),
                        unit: x.unit.into(),
                        values,
                        acquisition: acq,
                    });
                }
                Chan::Bits {
                    name, data, n, step, ..
                } => {
                    let (initial, edges) = match (data, &mut how) {
                        (Data::Mem(bits), _) => wireskein_io::packed_edges(bits, *n as usize, *step as i64, 0),
                        // left on disk for the writer
                        (d, Lines::Disk(disk)) => {
                            disk.insert(
                                (k, name.clone()),
                                wireskein_io::write::BitsOnDisk {
                                    files: d.files(),
                                    n: *n,
                                    spend: true,
                                },
                            );
                            (0, vec![])
                        }
                        // a stream's line on disk read a piece at a time: its bits are not held whole beside the
                        // record (6 s of 200 MS/s are 150 MB a line, §85)
                        (d, how) => {
                            let files = d.files();
                            let got = file_edges(&files, *n as usize, *step as i64, EDGES_PIECE);
                            if matches!(how, Lines::Spend) {
                                for p in &files {
                                    let _ = std::fs::remove_file(p);
                                }
                            }
                            got?
                        }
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
fn file_edges(files: &[std::path::PathBuf], n: usize, step: i64, piece: usize) -> Result<(u8, Vec<i64>)> {
    use std::io::Read;
    let io = |p: &Path, e: std::io::Error| Error::Io(format!("{}: {e}", p.display()));
    // the files end to end, one open at a time
    let (mut i, mut f) = (0usize, None::<std::fs::File>);
    let mut buf = vec![0u8; piece.max(1)];
    let (mut initial, mut level, mut out) = (0u8, 0u8, vec![]);
    let mut at = 0usize;
    while at < n {
        let k = (n - at).min(buf.len() * 8);
        let want = k.div_ceil(8);
        let mut got = 0;
        while got < want && i < files.len() {
            if f.is_none() {
                f = Some(std::fs::File::open(&files[i]).map_err(|e| io(&files[i], e))?);
            }
            let r = f
                .as_mut()
                .expect("open")
                .read(&mut buf[got..want])
                .map_err(|e| io(&files[i], e))?;
            if r == 0 {
                f = None;
                i += 1;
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
/// into the list, or by a file's path: a line in pieces joined first, `Acquired::join_pieces`).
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
                        Data::Pieces(ps) if ps.len() == 1 => (Value::Null, json!(ps[0].to_string_lossy())),
                        // pieces not joined (`Acquired::join_pieces`): read whole
                        d => {
                            datas.push(d.bytes().unwrap_or_default());
                            (json!(datas.len() - 1), Value::Null)
                        }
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
                           "zero": x.zero, "scale_nv": x.scale_nv, "unit": x.unit, "float": x.float,
                           "acquisition": x.acquisition,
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
    let written = write_spending(a, out, extra_meta, &[]);
    if let Some(d) = &a.temp_dir {
        let _ = std::fs::remove_dir_all(d);
    }
    written
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A line's bits read from its file a piece at a time make the same changes as read whole, whatever the piece
    /// (one byte, odd sizes, longer than the line), the samples (not whole bytes, a file shorter than them) and the
    /// files they are in (one, or pieces of 1, 5 and 77 bytes read end to end).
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
        // the same bits in files read end to end (a stream's line in its pieces, §86): files of 1, 5 and 77 bytes
        let cut = |c: usize| -> Vec<std::path::PathBuf> {
            bits.chunks(c)
                .enumerate()
                .map(|(i, b)| {
                    let q = dir.join(format!("l{c}.{i}.bits"));
                    std::fs::write(&q, b).unwrap();
                    q
                })
                .collect()
        };
        let sets = [vec![p.clone()], cut(1), cut(5), cut(77)];
        for n in [1usize, 8, 9, 4797, 4800, 5000] {
            for step in [1i64, 3] {
                let whole = wireskein_io::packed_edges(&bits, n, step, 0);
                for piece in [1usize, 3, 7, 64, 599, 4096] {
                    for files in &sets {
                        assert_eq!(
                            file_edges(files, n, step, piece).unwrap(),
                            whole,
                            "n {n} step {step} piece {piece} files {}",
                            files.len()
                        );
                    }
                }
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
