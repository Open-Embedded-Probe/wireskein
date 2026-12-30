//! Where a recording's time falls on another's (wireskein-format §5.1.1): `attach/alignment.json`'s `files`, kept in
//! the recording that is laid onto the other, neither's samples touched. Found by a signal both have
//! (wireskein-analysis's `align`), by this computer's clock (`by_clock`: two devices taken at the same time), or set by
//! hand (`by_hand`).

use crate::j::J;
use crate::markers::{dumps_indent, entries, put, read_header};
use std::path::Path;

pub const FORMAT: &str = "wireskein-alignment/1";
/// The attachment's name (`attach/alignment.json`).
pub const NAME: &str = "alignment.json";

/// The alignments a recording holds; None: none.
pub fn load(path: &Path) -> Result<Option<J>, String> {
    let got = entries(path, &format!("attach/{NAME}"))?;
    let Some((_, d)) = got.into_iter().find(|(n, _)| *n == format!("attach/{NAME}")) else {
        return Ok(None);
    };
    if d.is_empty() {
        return Ok(None);
    }
    let doc = J::parse(&String::from_utf8_lossy(&d))?;
    if doc.get("format").s() != Some(FORMAT) {
        return Err(format!(
            "{}: alignment format {}, this version reads {}",
            path.display(),
            doc.get("format").repr(),
            J::from(FORMAT).repr()
        ));
    }
    Ok(Some(doc))
}

/// `doc` kept in the recording, in place of what it held (the alignments to other files stay where `doc` has none).
pub fn save(path: &Path, mut doc: J) -> Result<(), String> {
    if let Some(old) = load(path)?
        && old.get("files").truthy()
        && !doc.has("files")
    {
        doc.set("files", old.get("files").clone());
    }
    put(path, &format!("attach/{NAME}"), text(&doc).as_bytes())
}

/// The name a recording is known by in another's `files`.
pub fn name_of(path: &Path) -> String {
    let name = path.file_name().map(|s| s.to_string_lossy().to_string());
    name.unwrap_or_default()
}

/// The alignment of `path` to the recording `to` (`entry`: `offset_ticks`, `scale`, `method`, ...) kept in `path`.
pub fn save_between(path: &Path, to: &Path, entry: &J) -> Result<(), String> {
    let head = read_header(to)?;
    let Some(id) = head.get("id").s().filter(|i| !i.is_empty()) else {
        return Err(format!("{}: its capture has no id", to.display()));
    };
    save(path, with(load(path)?, &name_of(to), id, entry))
}

/// `doc` (None: a file that has none yet) with the alignment to the recording `name` (its capture's `id`) in it.
pub fn with(doc: Option<J>, name: &str, id: &str, entry: &J) -> J {
    let mut doc = doc.unwrap_or_else(|| {
        let mut d = J::dict();
        d.set("format", FORMAT);
        d.set("channels", J::dict());
        d
    });
    let mut x = J::dict();
    x.set("capture_id", id);
    for (k, v) in entry.items() {
        x.set(k, v.clone());
    }
    if !doc.has("files") {
        doc.set("files", J::dict());
    }
    if let Some(f) = doc.get_mut("files") {
        f.set(name, x);
    }
    doc
}

/// The attachment's text.
pub fn text(doc: &J) -> String {
    ascii(&dumps_indent(doc))
}

/// What tells the recordings captured together among files: a WireSkein file's name, its capture's id, and the
/// recordings it is aligned to (their names and ids).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Laid {
    pub name: String,
    pub id: String,
    pub to: Vec<(String, String)>,
}

/// A file's (None: not a WireSkein file, or one that cannot be read).
pub fn laid(path: &Path) -> Option<Laid> {
    let head = read_header(path).ok()?;
    let files = load(path).ok().flatten().unwrap_or_default();
    Some(laid_as(name_of(path), &head, &files))
}

/// The same of a file's bytes.
pub fn laid_bytes(name: &str, bytes: &[u8]) -> Option<Laid> {
    if crate::sniff(bytes) != Some(crate::Kind::WireSkein) {
        return None;
    }
    let parse = |entry: &str| {
        let d = crate::wsk::entry(bytes, entry).ok()?;
        J::parse(&String::from_utf8_lossy(&d)).ok()
    };
    let head = parse(crate::wsk::CAPTURE)?;
    let files = parse(crate::markers::ALIGNMENT).unwrap_or_default();
    Some(laid_as(name.into(), &head, &files))
}

fn laid_as(name: String, head: &J, files: &J) -> Laid {
    let ours = files.get("format").s() == Some(FORMAT);
    let to = files.get("files").items().iter().filter(|_| ours);
    Laid {
        name,
        id: head.get("id").s().unwrap_or_default().into(),
        to: to
            .filter_map(|(n, e)| Some((n.clone(), e.get("capture_id").s()?.into())))
            .collect(),
    }
}

/// Files opened together, by the captures they are: each group's first is the recording the others of it are aligned
/// to. In the order of their first files; one aligned to none of them is on its own.
pub fn sets(files: &[Option<Laid>]) -> Vec<Vec<usize>> {
    let mut under: Vec<Option<usize>> = vec![None; files.len()];
    for (i, f) in files.iter().enumerate() {
        let Some(f) = f else { continue };
        // (one that has others under it stays the first of them)
        if under.contains(&Some(i)) {
            continue;
        }
        under[i] = files.iter().enumerate().position(|(j, m)| {
            let named = |m: &Laid| !m.id.is_empty() && f.to.iter().any(|(n, id)| *n == m.name && *id == m.id);
            i != j && under[j].is_none() && m.as_ref().is_some_and(named)
        });
    }
    let mut out: Vec<(usize, Vec<usize>)> = vec![];
    for m in (0..files.len()).filter(|&i| under[i].is_none()) {
        let mut all: Vec<usize> = (0..files.len()).filter(|&i| under[i] == Some(m)).collect();
        let first = all.first().copied().unwrap_or(m).min(m);
        all.insert(0, m);
        out.push((first, all));
    }
    out.sort();
    out.into_iter().map(|g| g.1).collect()
}

/// The alignment of `path` to `to` it holds; None: none, or to another recording of that name.
pub fn between(path: &Path, to: &Path) -> Result<Option<J>, String> {
    let Some(doc) = load(path)? else { return Ok(None) };
    let e = doc.get("files").get(&name_of(to)).clone();
    let id = read_header(to)?.get("id").clone();
    Ok((e.truthy() && e.get("capture_id").s() == id.s()).then_some(e))
}

/// When tick 0 of a part was on this computer's clock: ns since 1970 and how far off that may be. By the time written
/// for a device without a clock (`start_unix_ns`), or a probe's own (`start_ns`) and the readings of both clocks beside
/// it (`probe.clock`, the nearer of the two). `meta`: the capture's; `part`: the part's own.
pub fn start_unix(meta: &J, part: &J) -> Option<(i64, Option<i64>)> {
    let own = |k: &str| part.get(k).i().or_else(|| meta.get(k).i());
    if let Some(ns) = own("start_unix_ns") {
        return Some((ns, own("start_unix_uncertainty_ns")));
    }
    let start = own("start_ns")?;
    let clock = meta.get("probe").get("clock");
    let reading = |k: &str| {
        let r = clock.get(k);
        Some((
            r.get("unix_ns").i()?,
            r.get("uptime_ns").i()?,
            r.get("uncertainty_ns").i(),
        ))
    };
    let (unix, up, off) =
        (["before", "after"].iter().filter_map(|k| reading(k))).min_by_key(|(_, up, _)| (start - up).unsigned_abs())?;
    let ppm = clock.get("rate_ppm").f().unwrap_or(0.0);
    let ns = unix + ((start - up) as f64 / (1.0 + ppm * 1e-6)).round() as i64;
    let off = match (off, own("start_uncertainty_ns")) {
        (None, None) => None,
        (a, b) => Some(a.unwrap_or(0) + b.unwrap_or(0)),
    };
    Some((ns, off))
}

/// What of a recording its alignment needs: its ticks a second and its first part's start on the computer's clock.
struct Head {
    rate: f64,
    start: Option<(i64, Option<i64>)>,
}

fn head(path: &Path) -> Result<Head, String> {
    let h = read_header(path)?;
    let parts = h.get("parts").list();
    if parts.len() > 1 {
        return Err(format!(
            "{}: in {} parts: one in a single part is laid onto another",
            path.display(),
            parts.len()
        ));
    }
    let t = h.get("tick_hz").list();
    let rate = match (t.first().and_then(J::f), t.get(1).and_then(J::f)) {
        (Some(n), Some(d)) if n > 0.0 && d > 0.0 => n / d,
        _ => return Err(format!("{}: no tick_hz", path.display())),
    };
    let nothing = J::dict();
    let part = parts.first().map_or(&nothing, |p| p.get("meta"));
    Ok(Head {
        rate,
        start: start_unix(h.get("meta"), part),
    })
}

fn entry(to: &Head, own: &Head, offset_s: f64, scale: Option<f64>, method: &str) -> J {
    let mut e = J::dict();
    e.set("offset_ticks", offset_s * to.rate);
    e.set("scale", scale.unwrap_or(to.rate / own.rate));
    e.set("method", method);
    e.set("offset_us", offset_s * 1e6);
    e
}

/// The alignment of `path` to `to` by the computer's clock, both taken by it (or by computers whose clocks agree).
pub fn by_clock(path: &Path, to: &Path) -> Result<J, String> {
    let (own, main) = (head(path)?, head(to)?);
    let none = |p: &Path| format!("{}: when it was taken is not in it", p.display());
    let (a, da) = main.start.ok_or_else(|| none(to))?;
    let (b, db) = own.start.ok_or_else(|| none(path))?;
    let mut e = entry(&main, &own, (b - a) as f64 * 1e-9, None, "clock");
    if let (Some(x), Some(y)) = (da, db) {
        e.set("uncertainty_us", (x + y) as f64 * 1e-3);
    }
    Ok(e)
}

/// Where a hand puts `path` on `to`'s time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Hand {
    /// its tick 0 at this time of the other's, seconds
    At(f64),
    /// so much later than it is now (earlier: below 0): from the alignment it holds, else the clock's, else both
    /// starts together
    By(f64),
}

/// The alignment of `path` to `to` set by hand; the ratio of the two clocks as it was.
pub fn by_hand(path: &Path, to: &Path, hand: Hand) -> Result<J, String> {
    let (own, main) = (head(path)?, head(to)?);
    let now = between(path, to)?;
    let scale = now.as_ref().and_then(|e| e.get("scale").f());
    let at = match hand {
        Hand::At(s) => s,
        Hand::By(s) => {
            let from = now
                .as_ref()
                .and_then(|e| e.get("offset_ticks").f())
                .map(|t| t / main.rate);
            let clock = || by_clock(path, to).ok()?.get("offset_us").f().map(|us| us * 1e-6);
            from.or_else(clock).unwrap_or(0.0) + s
        }
    };
    if !at.is_finite() {
        return Err("a time is needed".into());
    }
    Ok(entry(&main, &own, at, scale, "manual"))
}

/// What an alignment by the clock or by hand comes to, a line of a command's.
pub fn said(path: &Path, to: &Path, e: &J) -> String {
    let us = |k: &str| e.get(k).f().unwrap_or(f64::NAN);
    let by = match e.get("method").s() {
        Some("clock") => match e.get("uncertainty_us").f() {
            Some(u) => format!("by this computer's clock, to +-{u:.3} us"),
            None => "by this computer's clock".into(),
        },
        _ => "by hand".into(),
    };
    format!(
        "{} onto {}: tick 0 at {:+.3} us, {by}",
        path.display(),
        name_of(to),
        us("offset_us")
    )
}

/// JSON text as Python's json.dumps writes it by default (ensure_ascii).
fn ascii(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii() {
            out.push(c);
        } else {
            let mut b = [0u16; 2];
            for u in c.encode_utf16(&mut b) {
                out += &format!("\\u{u:04x}");
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn j(text: &str) -> J {
        J::parse(text).unwrap()
    }

    #[test]
    fn files_opened_together_by_the_captures_they_are() {
        let of = |name: &str, id: &str, to: &[(&str, &str)]| {
            let to = to.iter().map(|(n, i)| (n.to_string(), i.to_string())).collect();
            Some(Laid {
                name: name.into(),
                id: id.into(),
                to,
            })
        };
        let run = &[("run.wireskein", "1")];
        // (its name does not tell; not one of another capture of that name, nor one that is no WireSkein file)
        let files = [
            of("current.wireskein", "2", run),
            None,
            of("run.wireskein", "1", &[]),
            of("old.wireskein", "3", &[("run.wireskein", "0")]),
            of("run.demo.wireskein", "4", run),
        ];
        assert_eq!(sets(&files), [vec![2, 0, 4], vec![1], vec![3]]);
        // two that name each other: once each; without the one they are aligned to: each on its own
        let two = [
            of("a", "1", &[("b", "2")]),
            of("b", "2", &[("a", "1")]),
            of("c", "3", &[("a", "1")]),
        ];
        assert_eq!(sets(&two), [vec![1, 0], vec![2]]);
        assert_eq!(sets(&[files[0].clone(), files[4].clone()]), [vec![0], vec![1]]);
        assert!(sets(&[]).is_empty());
    }

    #[test]
    fn a_start_on_the_computers_clock() {
        let none = J::dict();
        let part = j(r#"{"start_unix_ns": 1700000000000000500, "start_unix_uncertainty_ns": 2000}"#);
        assert_eq!(start_unix(&none, &part), Some((1_700_000_000_000_000_500, Some(2000))));
        // a probe's: started 3 ms after the reading before it (uptime 5 ms), its clock 1000 ppm fast
        let meta = j(r#"{"probe": {"clock": {"rate_ppm": 1000,
            "before": {"unix_ns": 1700000000000000000, "uptime_ns": 5000000, "uncertainty_ns": 70},
            "after": {"unix_ns": 1700000009000000000, "uptime_ns": 9005000000}}}}"#);
        let part = j(r#"{"start_ns": 8000000, "start_uncertainty_ns": 30}"#);
        assert_eq!(
            start_unix(&meta, &part),
            Some((1_700_000_000_000_000_000 + 2_997_003, Some(100)))
        );
        assert_eq!(start_unix(&none, &part), None);
    }
}
