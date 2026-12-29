//! `summary`: a recording's or a test run's summary (`wireskein-summary/1`, docs/ai-guide.md §2.1), the model the
//! apps show (`wireskein_view::summary`); and the losses of a recording said on stderr by the subcommands that read
//! one (`INCOMPLETE`, as `capture` says them: docs/interface.md §3).

use crate::{Args, Takes, fail, thresholds, usage_error};
use serde_json::{Value, json};
use std::path::Path;
use std::process::ExitCode;
use wireskein_io::j::J;
use wireskein_view::summary::{Summary, recording};

/// A recording as its header (a WireSkein file) or the capture read (another format) gives it.
pub struct Rec {
    pub tick_hz: f64,
    /// each part's ticks
    pub ticks: Vec<i64>,
    /// each part's channels, the encodings this version reads
    pub channels: Vec<Vec<String>>,
    pub lost: Vec<Value>,
}

/// A recording's parts, channels and losses: from its header, or read whole when it is not a WireSkein file.
pub fn rec_of(path: &Path) -> Result<Rec, String> {
    if wireskein_io::sniff_path(path) == Some(wireskein_io::Kind::WireSkein) {
        let raw = wireskein_io::markers::read_header(path)?;
        let th = raw.get("tick_hz").list();
        let tick_hz = th.first().and_then(J::f).unwrap_or(f64::NAN) / th.get(1).and_then(J::f).unwrap_or(1.0);
        let parts = raw.get("parts").list();
        let raw_v: Value = serde_json::from_str(&raw.dumps()).unwrap_or(Value::Null);
        return Ok(Rec {
            tick_hz,
            ticks: parts.iter().map(|p| p.get("ticks").i().unwrap_or(0)).collect(),
            channels: parts
                .iter()
                .map(|p| {
                    p.get("channels")
                        .list()
                        .iter()
                        .filter(|c| crate::files::ENCODINGS.contains(&c.get("encoding").s().unwrap_or("bits")))
                        .map(|c| wireskein_io::j::py_str(c.get("name")))
                        .collect()
                })
                .collect(),
            lost: raw_v["lost"].as_array().cloned().unwrap_or_default(),
        });
    }
    let cap = wireskein_io::read(path)?;
    let tick_hz = cap.tick_hz.0 as f64 / cap.tick_hz.1 as f64;
    Ok(Rec {
        tick_hz,
        ticks: cap.parts.iter().map(|p| p.ticks).collect(),
        channels: cap
            .parts
            .iter()
            .map(|p| {
                p.lines
                    .iter()
                    .map(|l| l.name.clone())
                    .chain(p.events.iter().map(|e| e.name.clone()))
                    .chain(p.analog.iter().map(|a| a.name.clone()))
                    .collect()
            })
            .collect(),
        lost: if cap.complete { vec![] } else { cap.lost.clone() },
    })
}

/// The INCOMPLETE lines of a recording that lost data (none when it is whole): from its header, else from what the
/// document of it says (`capture.complete`, `capture.lost`, its parts' ticks).
pub fn incomplete(path: &Path, doc: Option<&J>) -> Vec<String> {
    if wireskein_io::sniff_path(path) == Some(wireskein_io::Kind::WireSkein) {
        return match wireskein_io::markers::read_header(path) {
            Ok(raw) if raw.get("complete") == &J::Bool(false) => crate::files::loss_lines(&raw),
            _ => vec![],
        };
    }
    let Some(d) = doc else { return vec![] };
    let cap = d.get("capture");
    if cap.get("complete") != &J::Bool(false) {
        return vec![];
    }
    let mut raw = J::dict();
    raw.set("lost", cap.get("lost").clone());
    raw.set("parts", d.get("parts").clone());
    crate::files::loss_lines(&raw)
}

/// Said on stderr: the losses of a recording (`incomplete`); whether there were any.
pub fn say_incomplete(path: &Path, doc: Option<&J>) -> bool {
    let lines = incomplete(path, doc);
    for l in &lines {
        eprintln!("{l}");
    }
    !lines.is_empty()
}

/// A recording analysed (final mode: part `part`, or the first) and summarised, with the hints `hint` (as --hint
/// takes them, `saved` too); judged by the pass conditions it keeps (`view/conditions.json`, wireskein-format
/// §5.12: the capture's form asked them), the buses to measure being those its saved hints name. pins: those channels
/// alone.
pub fn of_file(
    path: &Path,
    part: Option<usize>,
    hint: Option<&str>,
    window: Option<(f64, f64)>,
    cuts: &wireskein_analysis::analog::Cuts,
    pins: Option<&[String]>,
) -> Result<Summary, String> {
    let target = path.display().to_string();
    let rec = rec_of(path)?;
    let n = rec.ticks.len();
    let k = part.unwrap_or(0);
    if k >= n.max(1) {
        return Err(format!("{target}: {}", wireskein_io::no_part(k, n)));
    }
    let hints = crate::hint_or_saved(hint, path)?;
    let asked = wireskein_analysis::Asked {
        depth: Some("protocol"),
        thresholds: cuts,
        pins,
        ..Default::default()
    };
    // (a recording of one part read as analyze reads it, in pieces when long; of several, the part asked or the
    // first, as the apps open it)
    let doc = wireskein_analysis::analyze_file_asked(
        path,
        &crate::with_device_dirs(&hints),
        (n > 1).then_some(k),
        "final",
        window,
        Some(&wireskein_analysis::split::Options::default()),
        &asked,
    )?;
    if window.is_none() {
        for m in crate::given::not_read(&doc, &hints, "--hint") {
            eprintln!("{m}");
        }
    }
    let file = path
        .file_name()
        .map(|f| f.to_string_lossy().to_string())
        .unwrap_or_else(|| target.clone());
    let mut channels = rec.channels.get(k).cloned().unwrap_or_default();
    channels.retain(|c| pins.is_none_or(|p| p.contains(c)));
    let r = recording(
        &file,
        rec.tick_hz,
        rec.ticks.get(k).copied().unwrap_or(0),
        n,
        k,
        channels,
        &rec.lost,
    );
    let complete = r.complete;
    let mut s = Summary::of_document(r, &doc);
    if let Some(c) = crate::saved_conditions(path).filter(|c| c.any()) {
        let expected = wireskein_view::summary::expected_of_hints(&crate::saved_hints(path).unwrap_or(Value::Null));
        let mut v = wireskein_view::summary::Verdict::default();
        wireskein_view::summary::add_conditions(
            &mut v,
            c,
            &expected,
            s.buses.as_deref(),
            complete,
            wireskein_view::Lang::En,
        );
        s.verdict = Some(v);
    }
    Ok(s)
}

/// `wireskein summary TARGET...`: each a recording analysed (final mode) or a test run verified, summarised; of several,
/// one that cannot be read is said and the others go on.
pub fn summary(args: &[String]) -> ExitCode {
    let takes = Takes {
        values: &["--part", "--hint", "--threshold", "--pins"],
        flags: &["--json", "--allow-unchecked"],
        lists: &[("--window", Some(2))],
    };
    let a = match Args::parse(args, &takes) {
        Ok(a) => a,
        Err(e) => return usage_error("summary", &e),
    };
    if a.pos.is_empty() {
        return usage_error("summary", "give FILE or RUN_DIR (one or more)");
    }
    let part = match a.get("--part").map(|v| v.parse::<usize>()) {
        None => None,
        Some(Ok(k)) => Some(k),
        Some(Err(_)) => return usage_error("summary", "argument --part: invalid int value"),
    };
    let window = match crate::window_of(&a) {
        Ok(w) => w,
        Err(e) => return usage_error("summary", &e),
    };
    let ths = match thresholds(&a.all("--threshold")) {
        Ok(t) => t,
        Err(e) => return fail("summary", &e),
    };
    let mut good = true;
    for (k, target) in a.pos.iter().enumerate() {
        if k > 0 && !a.has("--json") {
            println!();
        }
        good &= match one(Path::new(target), &a, part, window, &ths) {
            Ok(good) => good,
            Err(e) => {
                let _ = fail("summary", &e);
                false
            }
        };
    }
    if good { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

/// One of them, printed; whether it is whole and passes.
fn one(
    path: &Path,
    a: &Args,
    part: Option<usize>,
    window: Option<(f64, f64)>,
    ths: &wireskein_analysis::analog::Cuts,
) -> Result<bool, String> {
    let run = if path.is_dir() {
        Some(path.to_path_buf())
    } else if path.file_name().is_some_and(|n| n == "run.json") {
        path.parent().map(|p| p.to_path_buf())
    } else {
        None
    };
    let s = if let Some(run) = run {
        wireskein_verify::decoded::set_protocol_tables(crate::defs().tables.clone());
        let rep = wireskein_verify::verify(&run).map_err(|e| e.to_string())?;
        let v: Value = serde_json::from_str(&rep.dumps()).unwrap_or(Value::Null);
        Summary::of_report(&v)
    } else {
        of_file(
            path,
            part,
            a.get("--hint"),
            window,
            ths,
            crate::names(a.get("--pins")).as_deref(),
        )?
    };
    if !s.recording.as_ref().is_none_or(|r| r.complete) {
        say_incomplete(path, None);
    }
    if a.has("--json") {
        println!(
            "{}",
            serde_json::to_string(&s).unwrap_or_else(|_| json!(null).to_string())
        );
    } else {
        for line in s.text() {
            println!("{line}");
        }
    }
    Ok(!s.failed(a.has("--allow-unchecked")))
}
