//! A WireSkein file's markers (wireskein-format §5.2; Python's `_fileformat.markers`, `set_markers`, `put`): read,
//! and written in place of the earlier ones, the file's other entries carried over as they are.

use crate::j::J;
use crate::wsk::{CAPTURE, FORMAT, IDENT};
use std::io::{Read, Write};
use std::path::Path;

pub const MARKERS: &str = "markers/markers.json";
pub const MARKERS_FORMAT: &str = "wireskein-markers/1";
/// A run's verdicts on this capture (wireskein-format §5.8): each section's span with its worst status and its
/// checks, written by `wireskein verify --mark`; optional, a viewer shows them on the time axis.
pub const VERDICTS: &str = "verify/verdicts.json";
pub const VERDICTS_FORMAT: &str = "wireskein-verdicts/1";
/// A viewer's channel layout kept with the recording (wireskein-format §5.5): optional, readers that do not know it
/// ignore it.
pub const VIEW_LAYOUT: &str = "view/layout.json";
pub const VIEW_LAYOUT_FORMAT: &str = "wireskein-view-layout/1";
/// The hints a viewer steered the analysis with (wireskein-format §5.6): optional, as the layout.
pub const VIEW_HINTS: &str = "view/hints.json";
pub const VIEW_HINTS_FORMAT: &str = "wireskein-view-hints/1";
/// The measurements a viewer shows of each line and the pass / fail limits set on them (wireskein-format §5.7):
/// optional, as the layout.
pub const VIEW_MEASURES: &str = "view/measures.json";
pub const VIEW_MEASURES_FORMAT: &str = "wireskein-view-measures/1";
/// The range of each part a viewer analyzes alone (wireskein-format §5.9): optional, as the layout.
pub const VIEW_ANALYSIS: &str = "view/analysis.json";
pub const VIEW_ANALYSIS_FORMAT: &str = "wireskein-view-analysis/1";
/// The callouts a viewer put over the waves (wireskein-format §5.10): optional, written with the markers.
pub const VIEW_CALLOUTS: &str = "view/callouts.json";
pub const VIEW_CALLOUTS_FORMAT: &str = "wireskein-view-callouts/1";
/// The mask a viewer tests the persistence's sweeps against (wireskein-format §5.11): optional, written with the
/// markers.
pub const VIEW_MASK: &str = "view/mask.json";
pub const VIEW_MASK_FORMAT: &str = "wireskein-view-mask/1";

fn open(path: &Path) -> Result<zip::ZipArchive<std::fs::File>, String> {
    let f = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    zip::ZipArchive::new(f).map_err(|e| format!("{}: not a zip: {e}", path.display()))
}

fn read<R: Read + std::io::Seek>(z: &mut zip::ZipArchive<R>, name: &str) -> Result<Option<Vec<u8>>, String> {
    let Ok(mut f) = z.by_name(name) else { return Ok(None) };
    let mut out = vec![];
    f.read_to_end(&mut out).map_err(|e| format!("{name}: {e}"))?;
    Ok(Some(out))
}

/// The header of a WireSkein file of this version (an error for anything else).
fn header<R: Read + std::io::Seek>(z: &mut zip::ZipArchive<R>, path: &Path) -> Result<J, String> {
    let id = read(z, IDENT)?.ok_or_else(|| format!("{}: not a WireSkein file (no {IDENT})", path.display()))?;
    let id = J::parse(&String::from_utf8_lossy(&id))?;
    if id.get("format").s() != Some(FORMAT) {
        return Err(format!(
            "{}: format {}; this version of wireskein reads {FORMAT:?} only",
            path.display(),
            id.get("format").repr()
        ));
    }
    let head = read(z, CAPTURE)?.ok_or_else(|| format!("{}: holds no capture", path.display()))?;
    J::parse(&String::from_utf8_lossy(&head))
}

/// capture.json of a WireSkein file of this version, its keys in the file's order (Python's
/// `_fileformat.read_header`, without its checks of `complete` and `layout`).
pub fn read_header(path: &Path) -> Result<J, String> {
    header(&mut open(path)?, path)
}

/// The entries whose names start with `prefix`, in the zip's order (Python's `attachments` with "attach/").
pub fn entries(path: &Path, prefix: &str) -> Result<Vec<(String, Vec<u8>)>, String> {
    entries_where(path, |n| n.starts_with(prefix))
}

/// The entries of the names `wanted`, in the zip's order; the others (a long recording's lines) are not read.
pub fn entries_where(path: &Path, wanted: impl Fn(&str) -> bool) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut z = open(path)?;
    let names: Vec<String> = crate::zip_names(&z).into_iter().filter(|n| wanted(n)).collect();
    let mut order: Vec<(usize, String)> = names
        .into_iter()
        .filter_map(|n| z.index_for_name(&n).map(|i| (i, n)))
        .collect();
    order.sort();
    let mut out = vec![];
    for (_, n) in order {
        if let Some(d) = read(&mut z, &n)? {
            out.push((n, d));
        }
    }
    Ok(out)
}

/// The entries a capture carries into another file (Python's `_fileformat.extras` of a WireSkein file: every entry
/// but the capture itself; of a .sr, its attachments, notes and the entries its extra lists), in the zip's order;
/// none for a VCD.
pub fn extras(path: &Path) -> Result<Vec<(String, Vec<u8>)>, String> {
    match crate::sniff_path(path) {
        Some(crate::Kind::WireSkein) => {
            let head = header(&mut open(path)?, path)?;
            let own: Vec<String> = head
                .get("parts")
                .list()
                .iter()
                .flat_map(|p| p.get("channels").list().iter().filter_map(|c| c.get("file").s()))
                .map(String::from)
                .collect();
            entries_where(path, |n| {
                n != IDENT && n != CAPTURE && !own.iter().any(|o| o == n) && !n.ends_with('/')
            })
        }
        Some(crate::Kind::Sr) => {
            let mut z = open(path)?;
            let listed: Vec<String> = match read(&mut z, crate::sr::EXTRA)? {
                Some(d) => {
                    let x = J::parse(&String::from_utf8_lossy(&d)).unwrap_or_default();
                    if x.get("format").s() == Some("wireskein-sr-extra/1") {
                        x.get("extras")
                            .list()
                            .iter()
                            .filter_map(|v| v.s().map(String::from))
                            .collect()
                    } else {
                        vec![]
                    }
                }
                None => vec![],
            };
            entries_where(path, |n| {
                n.starts_with("attach/") || n.starts_with("notes/") || listed.iter().any(|x| x == n)
            })
        }
        _ => Ok(vec![]),
    }
}

/// A WireSkein file's extras as `extras` gives them, of its bytes held in memory (a recording opened from bytes: the
/// web's); none for another kind.
pub fn extras_bytes(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    if crate::sniff(bytes) != Some(crate::Kind::WireSkein) {
        return Ok(vec![]);
    }
    let head = J::parse(&String::from_utf8_lossy(&crate::wsk::entry(bytes, CAPTURE)?))?;
    let own: Vec<String> = head
        .get("parts")
        .list()
        .iter()
        .flat_map(|p| p.get("channels").list().iter().filter_map(|c| c.get("file").s()))
        .map(String::from)
        .collect();
    let mut out = vec![];
    for n in crate::wsk::names(bytes)? {
        if n != IDENT && n != CAPTURE && !own.contains(&n) && !n.ends_with('/') {
            let d = crate::wsk::entry(bytes, &n)?;
            out.push((n, d));
        }
    }
    Ok(out)
}

/// The markers of a WireSkein file ([{"t", "end"?, "label", "note"?, ...}], their keys in the file's order).
pub fn markers(path: &Path) -> Result<Vec<J>, String> {
    let mut z = open(path)?;
    let Some(data) = read(&mut z, MARKERS)? else {
        return Ok(vec![]);
    };
    let doc = J::parse(&String::from_utf8_lossy(&data))?;
    if doc.get("format").s() != Some(MARKERS_FORMAT) {
        return Err(format!(
            "{}: markers format {}, this version reads {MARKERS_FORMAT:?}",
            path.display(),
            doc.get("format").repr()
        ));
    }
    let out = doc.get("markers").list().to_vec();
    let n = header(&mut z, path)?.get("parts").list().len() as i64;
    let bad: Vec<String> = out
        .iter()
        .filter(|m| !(0..n).contains(&m.get("part").i().unwrap_or(0)))
        .take(3)
        .map(|m| m.repr())
        .collect();
    if !bad.is_empty() {
        return Err(format!(
            "{}: markers of a part the file does not have (of {n}): [{}]",
            path.display(),
            bad.join(", ")
        ));
    }
    Ok(out)
}

/// `json.dumps(v, indent=1, ensure_ascii=False)`.
pub fn dumps_indent(v: &J) -> String {
    fn go(v: &J, depth: usize, out: &mut String) {
        let pad = |d: usize| format!("\n{}", " ".repeat(d));
        match v {
            J::List(a) if !a.is_empty() => {
                out.push('[');
                for (k, x) in a.iter().enumerate() {
                    if k > 0 {
                        out.push(',');
                    }
                    out.push_str(&pad(depth + 1));
                    go(x, depth + 1, out);
                }
                out.push_str(&pad(depth));
                out.push(']');
            }
            J::Dict(a) if !a.is_empty() => {
                out.push('{');
                for (k, (key, x)) in a.iter().enumerate() {
                    if k > 0 {
                        out.push(',');
                    }
                    out.push_str(&pad(depth + 1));
                    out.push_str(&J::from(key.as_str()).dumps());
                    out.push_str(": ");
                    go(x, depth + 1, out);
                }
                out.push_str(&pad(depth));
                out.push('}');
            }
            x => x.write_json(out),
        }
    }
    let mut s = String::new();
    go(v, 0, &mut s);
    s
}

/// Store one entry (not the capture itself) in place of an older one, the others carried over as they are.
pub fn put(path: &Path, entry: &str, data: &[u8]) -> Result<(), String> {
    put_all(path, &[(entry, data)])
}

/// Store entries (none the capture itself) in place of older ones, the others carried over as they are: one
/// rewrite of the file for all of them.
pub fn put_all(path: &Path, entries: &[(&str, &[u8])]) -> Result<(), String> {
    let mut z = open(path)?;
    for (entry, _) in entries {
        check_entry(&mut z, path, entry)?;
    }
    let tmp = path.with_file_name(format!(
        "{}.tmp",
        path.file_name().map(|s| s.to_string_lossy()).unwrap_or_default()
    ));
    {
        let f = std::fs::File::create(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
        copy_with(&mut z, entries, f)?;
    }
    std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
}

/// `put` of a file held in memory (the web: a recording opened from bytes): the new file's bytes. `name` is the
/// file's name in messages.
pub fn put_bytes(bytes: &[u8], name: &str, entry: &str, data: &[u8]) -> Result<Vec<u8>, String> {
    put_all_bytes(bytes, name, &[(entry, data)])
}

/// `put_all` of a file held in memory: the new file's bytes.
pub fn put_all_bytes(bytes: &[u8], name: &str, entries: &[(&str, &[u8])]) -> Result<Vec<u8>, String> {
    let mut z = open_bytes(bytes, name)?;
    for (entry, _) in entries {
        check_entry(&mut z, Path::new(name), entry)?;
    }
    let more: usize = entries.iter().map(|e| e.1.len()).sum();
    let mut out = std::io::Cursor::new(Vec::with_capacity(bytes.len() + more + 1024));
    copy_with(&mut z, entries, &mut out)?;
    Ok(out.into_inner())
}

/// The number of parts a WireSkein file held in memory has (for `markers_entry`).
pub fn n_parts_bytes(bytes: &[u8], name: &str) -> Result<i64, String> {
    Ok(header(&mut open_bytes(bytes, name)?, Path::new(name))?
        .get("parts")
        .list()
        .len() as i64)
}

/// The number of parts a WireSkein file on a disk has (for `markers_entry`).
pub fn n_parts(path: &Path) -> Result<i64, String> {
    Ok(header(&mut open(path)?, path)?.get("parts").list().len() as i64)
}

/// The layout a viewer kept with a recording (`view/layout.json`'s `layout`), when the entry is there and of a
/// format this version reads; an entry of another format is left alone (None), as an unknown entry is.
pub fn view_layout_of(data: &[u8]) -> Option<J> {
    let doc = J::parse(&String::from_utf8_lossy(data)).ok()?;
    (doc.get("format").s() == Some(VIEW_LAYOUT_FORMAT)).then(|| doc.get("layout").clone())
}

/// The hints a viewer kept with a recording (`view/hints.json`'s `hints`: an analyze hints object), when the entry is
/// there and of a format this version reads; else None (an entry of another format is left alone).
pub fn view_hints_of(data: &[u8]) -> Option<J> {
    let doc = J::parse(&String::from_utf8_lossy(data)).ok()?;
    (doc.get("format").s() == Some(VIEW_HINTS_FORMAT) && matches!(doc.get("hints"), J::Dict(_)))
        .then(|| doc.get("hints").clone())
}

/// `view/hints.json` holding the hints a viewer steered the analysis with (an analyze hints object, `--hint`'s).
pub fn view_hints_entry(hints: &J) -> String {
    let doc = J::Dict(vec![
        ("format".into(), J::from(VIEW_HINTS_FORMAT)),
        ("hints".into(), hints.clone()),
    ]);
    dumps_indent(&doc)
}

/// The measurements' setup a viewer kept with a recording (`view/measures.json`'s `measures`: `{"lines": {NAME:
/// {"show": [...], "limits": {QUANTITY: {"min", "max"}}}}}`), when the entry is there and of a format this version
/// reads; else None.
pub fn view_measures_of(data: &[u8]) -> Option<J> {
    let doc = J::parse(&String::from_utf8_lossy(data)).ok()?;
    (doc.get("format").s() == Some(VIEW_MEASURES_FORMAT) && matches!(doc.get("measures"), J::Dict(_)))
        .then(|| doc.get("measures").clone())
}

/// `view/measures.json` holding the measurements' setup of a viewer.
pub fn view_measures_entry(measures: &J) -> String {
    let doc = J::Dict(vec![
        ("format".into(), J::from(VIEW_MEASURES_FORMAT)),
        ("measures".into(), measures.clone()),
    ]);
    dumps_indent(&doc)
}

/// The ranges a viewer analyzes alone kept with a recording (`view/analysis.json`'s `ranges`: `[{"part", "t",
/// "end"}]`), when the entry is there and of a format this version reads; else None.
pub fn view_analysis_of(data: &[u8]) -> Option<J> {
    let doc = J::parse(&String::from_utf8_lossy(data)).ok()?;
    (doc.get("format").s() == Some(VIEW_ANALYSIS_FORMAT) && matches!(doc.get("ranges"), J::List(_)))
        .then(|| doc.get("ranges").clone())
}

/// `view/analysis.json` holding the ranges a viewer analyzes alone (`[{"part", "t", "end"}]`).
pub fn view_analysis_entry(ranges: &J) -> String {
    let doc = J::Dict(vec![
        ("format".into(), J::from(VIEW_ANALYSIS_FORMAT)),
        ("ranges".into(), ranges.clone()),
    ]);
    dumps_indent(&doc)
}

/// The callouts kept with a recording (`view/callouts.json`'s `callouts`), when the entry is there and of a format
/// this version reads; else None.
pub fn view_callouts_of(data: &[u8]) -> Option<Vec<J>> {
    let doc = J::parse(&String::from_utf8_lossy(data)).ok()?;
    (doc.get("format").s() == Some(VIEW_CALLOUTS_FORMAT) && matches!(doc.get("callouts"), J::List(_)))
        .then(|| doc.get("callouts").list().to_vec())
}

/// `view/callouts.json` holding a viewer's callouts (`[{"t", "line", "text", "dx", "dy", ...}]`).
pub fn view_callouts_entry(callouts: Vec<J>) -> String {
    let doc = J::Dict(vec![
        ("format".into(), J::from(VIEW_CALLOUTS_FORMAT)),
        ("callouts".into(), J::List(callouts)),
    ]);
    dumps_indent(&doc)
}

/// The mask kept with a recording (`view/mask.json`'s `mask`: `{"line", "band", "y_tol", "x_tol", "kept",
/// "polygons"}`), when the entry is there and of a format this version reads; else None.
pub fn view_mask_of(data: &[u8]) -> Option<J> {
    let doc = J::parse(&String::from_utf8_lossy(data)).ok()?;
    (doc.get("format").s() == Some(VIEW_MASK_FORMAT) && matches!(doc.get("mask"), J::Dict(_)))
        .then(|| doc.get("mask").clone())
}

/// `view/mask.json` holding a viewer's mask.
pub fn view_mask_entry(mask: &J) -> String {
    let doc = J::Dict(vec![
        ("format".into(), J::from(VIEW_MASK_FORMAT)),
        ("mask".into(), mask.clone()),
    ]);
    dumps_indent(&doc)
}

/// `view/layout.json` holding a viewer's layout (any JSON object; the viewer's own).
pub fn view_layout_entry(layout: &J) -> String {
    let doc = J::Dict(vec![
        ("format".into(), J::from(VIEW_LAYOUT_FORMAT)),
        ("layout".into(), layout.clone()),
    ]);
    dumps_indent(&doc)
}

fn open_bytes<'a>(bytes: &'a [u8], name: &str) -> Result<zip::ZipArchive<std::io::Cursor<&'a [u8]>>, String> {
    zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| format!("{name}: not a zip: {e}"))
}

/// An entry a file may be given in place of an older one: a plain name, not the capture itself.
fn check_entry<R: Read + std::io::Seek>(z: &mut zip::ZipArchive<R>, path: &Path, entry: &str) -> Result<(), String> {
    if entry.is_empty() || entry.starts_with('/') || entry.split('/').any(|x| x == "..") || entry.ends_with('/') {
        return Err(format!("bad entry name {entry:?}"));
    }
    let head = header(z, path)?;
    let own: Vec<&str> = head
        .get("parts")
        .list()
        .iter()
        .flat_map(|p| p.get("channels").list().iter().filter_map(|c| c.get("file").s()))
        .collect();
    if entry == IDENT || entry == CAPTURE || own.contains(&entry) {
        return Err(format!("{entry} is part of the capture itself"));
    }
    Ok(())
}

/// The entries of `z` but those of `entries` copied to `w` as they are, then each of `entries` with its data.
fn copy_with<R: Read + std::io::Seek, W: Write + std::io::Seek>(
    z: &mut zip::ZipArchive<R>,
    entries: &[(&str, &[u8])],
    w: W,
) -> Result<(), String> {
    let mut w = zip::ZipWriter::new(w);
    for i in 0..z.len() {
        let f = z.by_index_raw(i).map_err(|e| e.to_string())?;
        if f.name().is_ok_and(|n| entries.iter().any(|e| e.0 == n)) {
            continue;
        }
        w.raw_copy_file(f).map_err(|e| e.to_string())?;
    }
    let o = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (entry, data) in entries {
        w.start_file(*entry, o).map_err(|e| e.to_string())?;
        w.write_all(data).map_err(|e| e.to_string())?;
    }
    w.finish().map_err(|e| e.to_string())?;
    Ok(())
}

/// Replace the markers (Python's `set_markers`): each needs a number "t" and a text "label"; "end" a number; "part"
/// a part of the file (in a file of several parts always written, 0 when not given); keys of no value left out.
pub fn set_markers(path: &Path, items: &[J]) -> Result<(), String> {
    let n = {
        let mut z = open(path)?;
        header(&mut z, path)?.get("parts").list().len() as i64
    };
    put(path, MARKERS, markers_entry(n, items)?.as_bytes())
}

/// `set_markers` of a file held in memory (the web: a recording opened from bytes): the new file's bytes. `name`
/// is the file's name in messages.
pub fn set_markers_bytes(bytes: &[u8], name: &str, items: &[J]) -> Result<Vec<u8>, String> {
    let n = header(&mut open_bytes(bytes, name)?, Path::new(name))?
        .get("parts")
        .list()
        .len() as i64;
    put_bytes(bytes, name, MARKERS, markers_entry(n, items)?.as_bytes())
}

/// markers.json of `items` for a file of `n` parts, checked and cleaned as `set_markers` says (to write with
/// other entries in one rewrite: `put_all`).
pub fn markers_entry(n: i64, items: &[J]) -> Result<String, String> {
    let num = |v: &J| matches!(v, J::Int(_) | J::Float(_));
    let mut clean = vec![];
    for m in items {
        if !num(m.get("t")) || m.get("label").s().is_none() {
            return Err(format!("a marker needs a number t and a text label: {}", m.repr()));
        }
        if !m.get("end").is_null() && !num(m.get("end")) {
            return Err(format!("marker end must be a number: {}", m.repr()));
        }
        let part = m.get("part");
        if !part.is_null() && !matches!(part, J::Int(k) if (0..n).contains(k)) {
            return Err(format!(
                "marker part must be a part of the file (0 .. {}): {}",
                n - 1,
                m.repr()
            ));
        }
        let mut d: Vec<(String, J)> = m.items().iter().filter(|(_, v)| !v.is_null()).cloned().collect();
        if n > 1 {
            let k = part.i().unwrap_or(0);
            match d.iter_mut().find(|(a, _)| a == "part") {
                Some(x) => x.1 = J::Int(k),
                None => d.push(("part".into(), J::Int(k))),
            }
        }
        clean.push(J::Dict(d));
    }
    let doc = J::Dict(vec![
        ("format".into(), J::from(MARKERS_FORMAT)),
        ("markers".into(), J::List(clean)),
    ]);
    Ok(dumps_indent(&doc))
}

/// Put markers of one's own ("by": a tool's name) in place of that one's earlier ones; others' markers stay.
pub fn add_markers(path: &Path, items: &[J], by: &str) -> Result<(), String> {
    if by.is_empty() || by == "viewer" {
        return Err(format!("by names the tool that places them (not {by:?})"));
    }
    let mut all: Vec<J> = markers(path)?
        .into_iter()
        .filter(|m| m.get("by").s() != Some(by))
        .collect();
    for m in items {
        let mut d = m.items().to_vec();
        d.retain(|(k, _)| k != "by");
        d.push(("by".into(), J::from(by)));
        all.push(J::Dict(d));
    }
    set_markers(path, &all)
}

pub const ANNOTATIONS: &str = "decode/annotations.json";
pub const ANNOTATIONS_FORMAT: &str = "wireskein-annotations/1";
pub const ALIGNMENT: &str = "attach/alignment.json";
pub const ALIGNMENT_FORMAT: &str = "wireskein-alignment/1";

fn num(v: &J) -> Option<f64> {
    match v {
        J::Int(i) => Some(*i as f64),
        J::Float(f) => Some(*f),
        _ => None,
    }
}

/// `v - s0`, an int staying an int.
fn minus(v: &J, s0: i64) -> J {
    match v {
        J::Int(i) => J::Int(i - s0),
        J::Float(f) => J::Float(f - s0 as f64),
        x => x.clone(),
    }
}

/// `max(v, s0) - s0` (`lo`) or `min(v, s1) - s0`, an int staying an int (Python's max / min of the two).
fn clip(v: &J, s0: i64, s1: i64, lo: bool) -> J {
    let x = num(v).unwrap_or(0.0);
    if lo && x < s0 as f64 {
        J::Int(0)
    } else if !lo && x > s1 as f64 {
        J::Int(s1 - s0)
    } else {
        minus(v, s0)
    }
}

/// The markers of one part cut to a window (`cut_extras`).
fn cut_markers(doc: &J, key: &str, part: i64, s0: i64, s1: i64) -> Vec<J> {
    let inside = |v: &J| num(v).is_some_and(|x| s0 as f64 <= x && x <= s1 as f64);
    let mut kept = vec![];
    for m in doc.get(key).list() {
        if m.get("part").i().unwrap_or(0) != part || num(m.get("t")).is_none() {
            continue;
        }
        let (t, end) = (m.get("t"), m.get("end"));
        let mut m = m.clone();
        match (num(t), num(end)) {
            (Some(a), Some(b)) if a != b => {
                let (lo, hi) = if a <= b { (t, end) } else { (end, t) };
                if !(a.min(b) < s1 as f64 && a.max(b) > s0 as f64) {
                    continue;
                }
                m.set("t", clip(lo, s0, s1, true));
                m.set("end", clip(hi, s0, s1, false));
            }
            (_, b) => {
                if !inside(t) {
                    continue;
                }
                m.set("t", minus(t, s0));
                if b.is_some() {
                    m.set("end", minus(end, s0));
                }
            }
        }
        if m.has("part") {
            m.set("part", J::Int(0));
        }
        kept.push(m);
    }
    kept
}

/// The annotation rows of one part cut to a window (`cut_extras`).
fn cut_rows(doc: &J, part: i64, s0: i64, s1: i64, channels: Option<&[String]>) -> Vec<J> {
    let inside = |v: &J| num(v).is_some_and(|x| s0 as f64 <= x && x <= s1 as f64);
    let mut rows = vec![];
    for r in doc.get("rows").list() {
        if r.get("part").i().unwrap_or(0) != part {
            continue;
        }
        let mut items = vec![];
        for it in r.get("items").list() {
            let (s, e) = (it.get("s"), it.get("e"));
            if inside(s) && (e.is_null() || inside(e)) {
                let mut it = it.clone();
                it.set("s", minus(s, s0));
                if !e.is_null() {
                    it.set("e", minus(e, s0));
                }
                items.push(it);
            }
        }
        let mut r = r.clone();
        r.set("items", J::List(items));
        if r.has("part") {
            r.set("part", J::Int(0));
        }
        if let (Some(have), Some(near)) = (channels, r.get("near").s())
            && !have.iter().any(|c| c == near)
        {
            r.set("near", J::Null);
        }
        rows.push(r);
    }
    rows
}

/// An alignment's offsets moved to tick s0 of its file (`cut_extras`): a + b t in the source's ticks with
/// t = t' + s0 gives a' = a + (b - 1) s0 for the file's own ticks (`channels`), a + b s0 for another file's (`files`).
fn shift_alignment(doc: &mut J, s0: i64) {
    for (key, back) in [("channels", 1), ("files", 0)] {
        if let Some(J::Dict(cs)) = doc.get_mut(key) {
            for (_, c) in cs.iter_mut() {
                let v = match (c.get("offset_ticks"), c.get("scale")) {
                    (J::Int(a), J::Int(b)) => J::Int(a + (b - back) * s0),
                    (a, b) => match (num(a), num(b)) {
                        (Some(a), Some(b)) => J::Float(a + (b - back as f64) * s0 as f64),
                        _ => continue,
                    },
                };
                c.set("offset_ticks", v);
            }
        }
    }
}

/// The entries carried into a file of one part made of ticks [s0, s1] of the source's part `part` (Python's
/// `_fileformat.cut_extras`, wireskein-format §5.4: `convert --part K`, `--from` / `--to`): the markers, verdicts,
/// annotation rows and ranges analyzed (`view/analysis.json`) of that part only, their ticks from s0 and their part
/// 0; a point (a marker's t, an item without e)
/// kept from s0 to s1, both ends in; a marker's or verdict's span cut to the window when it shares some of it, an
/// annotation item kept only
/// when it lies wholly inside; a row's `near` naming a channel not written (`channels`) made null;
/// attach/alignment.json's offsets moved to the new tick 0. Notes, other attachments, entries of a format this
/// version does not know and unknown entries go as they are.
pub fn cut_extras(
    extras: &[(String, Vec<u8>)],
    part: i64,
    s0: i64,
    s1: i64,
    channels: Option<&[String]>,
) -> Result<Vec<(String, Vec<u8>)>, String> {
    let mut out = vec![];
    for (name, data) in extras {
        let parse = || J::parse(&String::from_utf8_lossy(data)).map_err(|e| format!("{name}: {e}"));
        let new = match name.as_str() {
            MARKERS => {
                let mut doc = parse()?;
                (doc.get("format").s() == Some(MARKERS_FORMAT)).then(|| {
                    let kept = cut_markers(&doc, "markers", part, s0, s1);
                    doc.set("markers", J::List(kept));
                    dumps_indent(&doc).into_bytes()
                })
            }
            VERDICTS => {
                let mut doc = parse()?;
                (doc.get("format").s() == Some(VERDICTS_FORMAT)).then(|| {
                    let kept = cut_markers(&doc, "verdicts", part, s0, s1);
                    doc.set("verdicts", J::List(kept));
                    dumps_indent(&doc).into_bytes()
                })
            }
            VIEW_ANALYSIS => {
                let mut doc = parse()?;
                (doc.get("format").s() == Some(VIEW_ANALYSIS_FORMAT)).then(|| {
                    let kept = cut_markers(&doc, "ranges", part, s0, s1);
                    doc.set("ranges", J::List(kept));
                    dumps_indent(&doc).into_bytes()
                })
            }
            VIEW_CALLOUTS => {
                let mut doc = parse()?;
                (doc.get("format").s() == Some(VIEW_CALLOUTS_FORMAT)).then(|| {
                    let mut kept = cut_markers(&doc, "callouts", part, s0, s1);
                    let off = |c: &J| {
                        c.get("line")
                            .s()
                            .is_some_and(|l| channels.is_some_and(|ch| !ch.iter().any(|x| x == l)))
                    };
                    for c in &mut kept {
                        // a tip on a line not written goes to the time axis
                        if off(c) {
                            c.set("line", J::Null);
                        }
                        // its other arrows cut as its first (those outside left out)
                        if c.has("more") {
                            let tips = J::Dict(vec![("callouts".into(), c.get("more").clone())]);
                            let mut more = cut_markers(&tips, "callouts", 0, s0, s1);
                            for m in &mut more {
                                if off(m) {
                                    m.set("line", J::Null);
                                }
                            }
                            c.set("more", J::List(more));
                        }
                    }
                    doc.set("callouts", J::List(kept));
                    dumps_indent(&doc).into_bytes()
                })
            }
            ANNOTATIONS => {
                let mut doc = parse()?;
                (doc.get("format").s() == Some(ANNOTATIONS_FORMAT)).then(|| {
                    let rows = cut_rows(&doc, part, s0, s1, channels);
                    doc.set("rows", J::List(rows));
                    doc.dumps().into_bytes()
                })
            }
            ALIGNMENT if s0 != 0 => {
                let mut doc = parse()?;
                (doc.get("format").s() == Some(ALIGNMENT_FORMAT)).then(|| {
                    shift_alignment(&mut doc, s0);
                    dumps_indent(&doc).into_bytes()
                })
            }
            _ => None,
        };
        out.push((name.clone(), new.unwrap_or_else(|| data.clone())));
    }
    Ok(out)
}

#[cfg(test)]
mod cut_tests {
    use super::*;

    fn doc(text: &str) -> J {
        J::parse(text).unwrap()
    }

    #[test]
    fn markers_of_the_part_cut_to_the_window() {
        let d = doc(r#"{"format":"wireskein-markers/1","markers":[
            {"t":5,"label":"other","part":0},
            {"t":15,"label":"in","part":1},
            {"t":5,"label":"before","part":1},
            {"t":8,"end":30,"label":"span","part":1},
            {"t":40.5,"end":60,"label":"after","part":1},
            {"t":20,"end":20,"label":"zero","part":1}]}"#);
        let got = cut_markers(&d, "markers", 1, 10, 40);
        let labels: Vec<_> = got.iter().map(|m| m.get("label").s().unwrap()).collect();
        assert_eq!(labels, ["in", "span", "zero"]);
        assert_eq!(got[0].dumps(), r#"{"t":5,"label":"in","part":0}"#);
        assert_eq!(got[1].dumps(), r#"{"t":0,"end":20,"label":"span","part":0}"#);
        assert_eq!(got[2].dumps(), r#"{"t":10,"end":10,"label":"zero","part":0}"#);
    }

    #[test]
    fn verdicts_cut_as_markers() {
        let text = r#"{"format":"wireskein-verdicts/1","by":"verify","verdicts":[
            {"t":0,"end":30,"part":1,"path":"a","status":"ng"},
            {"t":50,"end":60,"part":1,"path":"b","status":"ok"}]}"#;
        let got = cut_extras(&[(VERDICTS.into(), text.as_bytes().to_vec())], 1, 10, 40, None).unwrap();
        let d = doc(&String::from_utf8_lossy(&got[0].1));
        assert_eq!(
            d.get("verdicts").dumps(),
            r#"[{"t":0,"end":20,"part":0,"path":"a","status":"ng"}]"#
        );
    }

    #[test]
    fn ranges_analyzed_cut_as_markers() {
        let text = r#"{"format":"wireskein-view-analysis/1","ranges":[
            {"part":0,"t":0,"end":30},{"part":1,"t":5,"end":30},{"part":2,"t":50,"end":60}]}"#;
        let got = cut_extras(&[(VIEW_ANALYSIS.into(), text.as_bytes().to_vec())], 1, 10, 40, None).unwrap();
        let d = doc(&String::from_utf8_lossy(&got[0].1));
        assert_eq!(d.get("ranges").dumps(), r#"[{"part":0,"t":0,"end":20}]"#);
        assert_eq!(view_analysis_of(&got[0].1).unwrap().dumps(), d.get("ranges").dumps());
    }

    #[test]
    fn callouts_cut_as_markers_their_lines_kept_if_written() {
        let text = r#"{"format":"wireskein-view-callouts/1","callouts":[
            {"part":1,"t":15,"line":"A","text":"a","more":[{"t":12,"line":"B"},{"t":50},{"t":5,"end":30,"line":"A"}]},
            {"part":1,"t":20,"line":"B","text":"b"},
            {"part":1,"t":5,"text":"before"},{"part":0,"t":15,"text":"other"}]}"#;
        let ch = ["A".to_string()];
        let got = cut_extras(
            &[(VIEW_CALLOUTS.into(), text.as_bytes().to_vec())],
            1,
            10,
            40,
            Some(&ch),
        )
        .unwrap();
        let c = view_callouts_of(&got[0].1).unwrap();
        assert_eq!(
            J::List(c).dumps(),
            r#"[{"part":0,"t":5,"line":"A","text":"a","more":[{"t":2,"line":null},{"t":0,"end":20,"line":"A"}]},{"part":0,"t":10,"line":null,"text":"b"}]"#
        );
    }

    #[test]
    fn annotation_items_wholly_inside() {
        let d = doc(r#"{"format":"wireskein-annotations/1","rows":[
            {"name":"a","near":"SDA","items":[{"s":5,"e":12,"text":"cut"},{"s":12,"e":20,"text":"in"},
                                              {"s":40,"text":"pt"}],"part":1},
            {"name":"b","items":[],"part":0}]}"#);
        let have = vec!["SCL".to_string()];
        let got = cut_rows(&d, 1, 10, 40, Some(&have));
        assert_eq!(got.len(), 1);
        assert_eq!(
            got[0].dumps(),
            r#"{"name":"a","near":null,"items":[{"s":2,"e":10,"text":"in"},{"s":30,"text":"pt"}],"part":0}"#
        );
    }

    #[test]
    fn alignment_to_the_new_tick_zero() {
        let mut d = doc(
            r#"{"format":"wireskein-alignment/1","channels":{"V":{"offset_ticks":1.5,"scale":2}},
                            "files":{"x.wireskein":{"offset_ticks":3,"scale":1}}}"#,
        );
        shift_alignment(&mut d, 10);
        assert_eq!(d.get("channels").get("V").get("offset_ticks"), &J::Float(11.5));
        assert_eq!(d.get("files").get("x.wireskein").get("offset_ticks"), &J::Int(13));
    }

    #[test]
    fn a_viewers_hints_written_and_read() {
        let h = doc(r#"{"reject":[{"protocol":"uart","lines":["A"]}],"groups":[["B","C"]]}"#);
        let e = view_hints_entry(&h);
        assert_eq!(view_hints_of(e.as_bytes()), Some(h));
        assert_eq!(
            view_hints_of(br#"{"format":"wireskein-view-hints/9","hints":{}}"#),
            None
        );
        assert_eq!(
            view_hints_of(br#"{"format":"wireskein-view-hints/1","hints":[]}"#),
            None
        );
    }
}
