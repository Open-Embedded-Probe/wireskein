//! `measure` (Python's `wireskein measure`): the items of one's own a recording keeps in `view/measures.json`
//! worked out by the apps' core (`wireskein_view::measure_report`), as text or JSON; the same values from both
//! command lines. A run's directory, or `--sections` (the verdicts the recording keeps), is worked out section by
//! section (`--section GLOB`: only those whose path matches, by section by itself; `--from` / `--to` then from each
//! section's start); a limit that fails is said on stderr and the exit is 1 (as `verify`'s NG), the result printed all
//! the same.

use crate::{Args, Takes, fail, usage_error};
use std::path::Path;
use std::process::ExitCode;
use wireskein_view::measure_report::{Request, measure as work_out};

/// The files of Python's functions: `--measures FILE.py` (repeatable), else WIRESKEIN_MEASURES (separated as PATH).
pub fn measure_files(given: Vec<&str>) -> Vec<String> {
    if !given.is_empty() {
        return given.into_iter().map(String::from).collect();
    }
    std::env::var_os("WIRESKEIN_MEASURES")
        .map(|v| {
            std::env::split_paths(&v)
                .filter(|p| !p.as_os_str().is_empty())
                .map(|p| p.to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}

pub fn measure(args: &[String]) -> ExitCode {
    let takes = Takes {
        values: &["--part", "--from", "--to", "--measures", "--out", "--section"],
        flags: &["--json", "--all", "--sections"],
        lists: &[],
    };
    let a = match Args::parse(args, &takes) {
        Ok(a) => a,
        Err(e) => return usage_error("measure", &e),
    };
    let [file] = a.pos.as_slice() else {
        return usage_error("measure", "give FILE or RUN_DIR (one)");
    };
    let part = match a.get("--part").map(|v| v.parse::<usize>()) {
        None => 0,
        Some(Ok(k)) => k,
        Some(Err(_)) => return usage_error("measure", "argument --part: invalid int value"),
    };
    let mut secs = [None, None];
    for (k, opt) in ["--from", "--to"].iter().enumerate() {
        match a.get(opt).map(|v| v.parse::<f64>()) {
            None => {}
            Some(Ok(x)) if x.is_finite() => secs[k] = Some(x),
            Some(_) => return usage_error("measure", &format!("argument {opt}: invalid float value")),
        }
    }
    let files = measure_files(a.all("--measures"));
    let mut providers: Vec<std::sync::Arc<dyn wireskein_view::custom::MeasureProvider>> = vec![];
    if !files.is_empty() {
        providers.push(std::sync::Arc::new(
            wireskein_view::custom_process::ProcessProvider::python(None, &files),
        ));
    }
    let all = a.has("--all");
    let report = match work_out(&Request {
        path: Path::new(file),
        part,
        from: secs[0],
        to: secs[1],
        providers,
        all,
        sections: a.has("--sections"),
        section: a.get("--section"),
    }) {
        Ok(r) => r,
        Err(e) => return fail("measure", &e),
    };
    let text = if a.has("--json") || all {
        let mut t = serde_json::to_string_pretty(&report.json()).unwrap_or_default();
        t.push('\n');
        t
    } else {
        report.text()
    };
    match a.get("--out") {
        Some(f) if f != "-" => {
            if let Err(e) = std::fs::write(f, text) {
                return fail("measure", &format!("{f}: {e}"));
            }
        }
        _ => print!("{text}"),
    }
    match report.failed() {
        Some(why) => fail("measure", &why),
        None => ExitCode::SUCCESS,
    }
}
