//! What the checks found written into each capture file's markers (Python's `verify._mark`; `wireskein verify
//! --mark`): every notice and every change `becomes` found, at its tick, by "verify"; the markers of others kept,
//! verify's earlier ones replaced. And the verdicts of its sections on each capture (`verify/verdicts.json`,
//! wireskein-format §5.8; Python's `verify.verdicts_of`), so a viewer shows OK / NG on the time axis from the
//! recording alone.

use crate::J;
use std::collections::BTreeMap;
use std::path::Path;
use wireskein_io::markers::{VERDICTS, VERDICTS_FORMAT};

/// The markers of a report, by capture file.
pub fn markers_of(rep: &J) -> BTreeMap<String, Vec<J>> {
    let mut per: BTreeMap<String, Vec<J>> = BTreeMap::new();
    let mk = |t: &J, part: &J, label: String| {
        J::Dict(vec![
            ("t".into(), t.clone()),
            ("part".into(), part.clone()),
            ("label".into(), J::from(label)),
            ("by".into(), J::from("verify")),
        ])
    };
    for r in rep.get("results").list() {
        let Some(cap) = r.get("capture").s().filter(|s| !s.is_empty()) else {
            continue;
        };
        let f = cap
            .split('#')
            .next()
            .unwrap_or("")
            .split('@')
            .next()
            .unwrap_or("")
            .to_string();
        let path = r.get("path").s().unwrap_or("");
        for m in r.get("notices").list() {
            let label = format!(
                "{}: {path}",
                m.get("kind").s().map_or_else(|| m.get("kind").repr(), String::from)
            );
            per.entry(f.clone())
                .or_default()
                .push(mk(m.get("tick"), m.get("part"), label));
        }
        let measured = r.get("measured");
        let got = if measured.has("outer") {
            measured.get("outer")
        } else {
            measured
        };
        if r.get("check").s() == Some("becomes") && !got.get("change_tick").is_null() {
            let part = if got.has("change_part") {
                got.get("change_part").clone()
            } else {
                J::Int(0)
            };
            per.entry(f)
                .or_default()
                .push(mk(got.get("change_tick"), &part, format!("change: {path}")));
        }
    }
    per
}

/// Each capture file of the run given the report's markers (verify's earlier ones replaced).
pub fn mark(run_dir: &Path, rep: &J) -> Result<(), String> {
    let per = markers_of(rep);
    let verdicts = verdicts_of(run_dir, rep)?;
    let none: Vec<J> = vec![];
    let run = std::fs::read_to_string(run_dir.join("run.json")).map_err(|e| format!("{}: {e}", run_dir.display()))?;
    let doc = J::parse(&run)?;
    let mut files: Vec<&str> = doc
        .get("captures")
        .list()
        .iter()
        .filter_map(|c| c.get("file").s())
        .collect();
    files.sort_unstable();
    files.dedup();
    for f in files {
        let p = run_dir.join(f);
        let mut all: Vec<J> = wireskein_io::markers::markers(&p)?
            .into_iter()
            .filter(|m| m.get("by").s() != Some("verify"))
            .collect();
        all.extend(per.get(f).cloned().unwrap_or_default());
        wireskein_io::markers::set_markers(&p, &all)?;
        let had = wireskein_io::markers::entries(&p, VERDICTS)?
            .iter()
            .any(|(n, _)| n == VERDICTS);
        if let Some(v) = verdicts.get(f).or(had.then_some(&none)) {
            let doc = J::Dict(vec![
                ("format".into(), J::from(VERDICTS_FORMAT)),
                ("by".into(), J::from("verify")),
                ("verdicts".into(), J::List(v.clone())),
            ]);
            wireskein_io::markers::put(&p, VERDICTS, wireskein_io::markers::dumps_indent(&doc).as_bytes())?;
        }
    }
    Ok(())
}

/// The order of the statuses, the worst last.
fn worst(s: &str) -> u8 {
    match s {
        "measured" => 1,
        "ok" => 2,
        "unchecked" => 3,
        "ng" => 4,
        _ => 0,
    }
}

/// Ticks [s0, s1] of a capture that may be parts joined, as (the file's part, from, to) in each part (Python's
/// `verify._pieces`).
fn pieces(meta: &J, s0: i64, s1: i64) -> Vec<(i64, i64, i64)> {
    if s1 <= s0 {
        let (k, t) = crate::report::locate(meta, s0);
        return vec![(k, t, t)];
    }
    let given = meta.get("part_starts").list();
    let starts: Vec<(i64, i64)> = if given.is_empty() {
        vec![(meta.get("part").i().unwrap_or(0), 0)]
    } else {
        given
            .iter()
            .map(|x| (x.list()[0].i().unwrap_or(0), x.list()[1].i().unwrap_or(0)))
            .collect()
    };
    let mut out = vec![];
    for (i, &(k, off)) in starts.iter().enumerate() {
        let a = s0.max(off);
        let b = starts.get(i + 1).map_or(s1, |n| s1.min(n.1));
        if a < b {
            out.push((k, a - off, b - off));
        }
    }
    out
}

/// A report's verdicts by capture file (Python's `verify.verdicts_of`, wireskein-format §5.8): each section on each
/// capture that holds it, with results there (those of no capture of their own count on each), as its span in the
/// capture's part, its path, its worst status and its checks, in the sections' order.
pub fn verdicts_of(run_dir: &Path, rep: &J) -> Result<BTreeMap<String, Vec<J>>, String> {
    let file_of = |c: &str| {
        c.split('#')
            .next()
            .unwrap_or("")
            .split('@')
            .next()
            .unwrap_or("")
            .to_string()
    };
    let mut out: BTreeMap<String, Vec<J>> = BTreeMap::new();
    for s in crate::report::sections(run_dir)? {
        let (Some(f), Some(cap)) = (&s.file, &s.cap) else {
            continue;
        };
        let rs: Vec<&J> = rep
            .get("results")
            .list()
            .iter()
            .filter(|r| {
                r.get("path").s() == Some(s.path.as_str())
                    && match r.get("capture").s().filter(|c| !c.is_empty()) {
                        None => true,
                        Some(c) => file_of(c) == *f,
                    }
            })
            .collect();
        let Some(status) = rs
            .iter()
            .map(|r| r.get("status").s().unwrap_or(""))
            .reduce(|a, b| if worst(b) > worst(a) { b } else { a })
        else {
            continue;
        };
        let checks: Vec<J> = rs
            .iter()
            .map(|r| {
                let mut d = vec![
                    ("check".into(), r.get("check").clone()),
                    ("status".into(), r.get("status").clone()),
                ];
                if r.get("reason").s().is_some_and(|x| !x.is_empty()) {
                    d.push(("reason".into(), r.get("reason").clone()));
                }
                J::Dict(d)
            })
            .collect();
        let (s0, s1) = match s.window.list() {
            [a, b] => (a.i().unwrap_or(0), b.i().unwrap_or(0)),
            _ => (0, cap.n),
        };
        for (k, a, b) in pieces(&cap.meta, s0, s1) {
            out.entry(f.clone()).or_default().push(J::Dict(vec![
                ("t".into(), J::Int(a)),
                ("end".into(), J::Int(b)),
                ("part".into(), J::Int(k)),
                ("path".into(), J::from(s.path.as_str())),
                ("status".into(), J::from(status)),
                ("checks".into(), J::List(checks.clone())),
            ]));
        }
    }
    Ok(out)
}
