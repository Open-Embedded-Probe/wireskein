//! `measure` (Python's `wireskein measure`): the items of one's own a recording keeps in `view/measures.json`
//! (or those of a file: `--setup FILE`, written into the recording with `--save`) worked out by the apps' core
//! (`wireskein_view::measure_report`), as text or JSON; the same values from both command lines. A run's directory, or `--sections` (the verdicts the recording keeps), is worked out section by
//! section (`--section GLOB`: only those whose path matches, by section by itself; `--from` / `--to` then from each
//! section's start); a limit that fails is said on stderr and the exit is 1 (as `verify`'s NG), the result printed all
//! the same.

use crate::{Args, Takes, fail, usage_error};
use std::path::Path;
use std::process::ExitCode;
use wireskein_view::measure_report::{Request, measure as work_out, read_setup, save_setup};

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
        values: &[
            "--part",
            "--from",
            "--to",
            "--measures",
            "--out",
            "--section",
            "--setup",
        ],
        flags: &["--json", "--all", "--sections", "--save"],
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
        match a.get(opt).map(|v| (v, crate::time_of(v))) {
            None => {}
            Some((_, Some(x))) => secs[k] = Some(x),
            Some((v, None)) => return usage_error("measure", &format!("argument {opt}: not a time: {v}")),
        }
    }
    if let Some(f) = a.all("--measures").into_iter().find(|f| !Path::new(f).is_file()) {
        return fail("measure", &format!("{f}: no such file"));
    }
    let files = measure_files(a.all("--measures"));
    let mut providers: Vec<std::sync::Arc<dyn wireskein_view::custom::MeasureProvider>> = vec![];
    if !files.is_empty() {
        providers.push(std::sync::Arc::new(
            wireskein_view::custom_process::ProcessProvider::python(None, &files),
        ));
    }
    let all = a.has("--all");
    if a.has("--save") && a.get("--setup").is_none() {
        return usage_error("measure", "argument --save: give --setup FILE");
    }
    let setup = match a.get("--setup").map(|f| read_setup(Path::new(f))) {
        None => None,
        Some(Ok(v)) => Some(v),
        Some(Err(e)) => return fail("measure", &e),
    };
    let report = match work_out(&Request {
        path: Path::new(file),
        part,
        from: secs[0],
        to: secs[1],
        providers,
        all,
        sections: a.has("--sections"),
        section: a.get("--section"),
        setup: setup.clone(),
    }) {
        Ok(r) => r,
        Err(e) => return fail("measure", &e),
    };
    // written in once worked out (the limits that fail are the run's, not the setup's)
    if let (true, Some(v)) = (a.has("--save"), &setup)
        && let Err(e) = save_setup(Path::new(file), v)
    {
        return fail("measure", &e);
    }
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
