//! A test run opened (docs/run-format.md): its verification's results (OK / NG / unchecked / measured by section and
//! check) and its sections placed on the captures that hold them, so a frontend shows the run beside the
//! recording: the sections as bands on the time axis, each with its worst result, and NG on the overview.
//!
//! Read with wireskein-verify (`verify` and `sections`, as `wireskein verify` and `wireskein states --section` read a
//! run). Feature `native`: a run is a directory on a disk.

use crate::Tick;

/// A result's status (run-format §3).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RunStatus {
    /// no check of its own
    None,
    Measured,
    Ok,
    Unchecked,
    Ng,
}

impl RunStatus {
    pub fn of(s: &str) -> RunStatus {
        match s {
            "ok" => RunStatus::Ok,
            "ng" => RunStatus::Ng,
            "unchecked" => RunStatus::Unchecked,
            "measured" => RunStatus::Measured,
            _ => RunStatus::None,
        }
    }
    /// The text key of its name (`text::tr`).
    pub fn text_key(self) -> &'static str {
        match self {
            RunStatus::None => "run.none",
            RunStatus::Measured => "run.measured",
            RunStatus::Ok => "run.ok",
            RunStatus::Unchecked => "run.unchecked",
            RunStatus::Ng => "run.ng",
        }
    }
}

/// A result of the run's verification.
#[derive(Clone, Debug, PartialEq)]
pub struct RunResult {
    /// the section's path ("test/step")
    pub path: String,
    /// the capture it was checked on
    pub capture: Option<String>,
    pub check: String,
    pub status: RunStatus,
    pub reason: String,
}

/// A section of the run on a capture that holds it.
#[derive(Clone, Debug, PartialEq)]
pub struct RunSection {
    pub path: String,
    /// the capture file (None: no capture holds it, `why` says so)
    pub file: Option<String>,
    /// the capture's part (its number in the file)
    pub part: usize,
    /// its ticks in that part (None: the whole part)
    pub window: Option<(Tick, Tick)>,
    /// the worst status of its results on this capture
    pub status: RunStatus,
    pub why: String,
    /// its checks (a recording's own verdicts: `verdicts_of`; a run's are in `RunView::results`, so empty there)
    pub checks: Vec<RunResult>,
}

/// A column of the run's results and of a recording's verdicts to sort them by (`Command::RunSort`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum RunColumn {
    /// worst first when descending
    Status,
    /// the part (verdicts only)
    Part,
    /// where it starts (verdicts only: by part, then tick)
    Time,
    /// how long it is (verdicts only)
    Length,
    /// the section's path
    Section,
    Check,
    Reason,
}

impl RunColumn {
    /// Every column, in the verdicts table's order.
    pub const ALL: [RunColumn; 7] = [
        RunColumn::Status,
        RunColumn::Part,
        RunColumn::Time,
        RunColumn::Length,
        RunColumn::Section,
        RunColumn::Check,
        RunColumn::Reason,
    ];
}

/// Rows sorted by a column (`by`: None keeps their order; ties keep it too), descending if asked.
pub fn sort_rows<T>(rows: &mut [T], by: Option<(RunColumn, bool)>, key: impl Fn(&T, RunColumn) -> RowKey) {
    let Some((c, desc)) = by else { return };
    rows.sort_by(|a, b| {
        let o = key(a, c).cmp(&key(b, c));
        if desc { o.reverse() } else { o }
    });
}

/// A row's key in a column: a status, numbers or text.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum RowKey {
    Status(RunStatus),
    Num(i64, i64),
    Text(String),
}

impl RunResult {
    /// Its key in a column (those it has not: the same for all).
    pub fn key(&self, c: RunColumn) -> RowKey {
        match c {
            RunColumn::Status => RowKey::Status(self.status),
            RunColumn::Section => RowKey::Text(self.path.clone()),
            RunColumn::Check => RowKey::Text(self.check.clone()),
            RunColumn::Reason => RowKey::Text(self.reason.clone()),
            RunColumn::Part | RunColumn::Time | RunColumn::Length => RowKey::Num(0, 0),
        }
    }
}

impl VerdictRow {
    /// Its key in a column.
    pub fn key(&self, c: RunColumn) -> RowKey {
        match c {
            RunColumn::Status => RowKey::Status(self.status),
            RunColumn::Part => RowKey::Num(self.part as i64, 0),
            RunColumn::Time => RowKey::Num(self.part as i64, self.t0),
            RunColumn::Length => RowKey::Num(self.ticks, 0),
            RunColumn::Section => RowKey::Text(self.path.clone()),
            RunColumn::Check => RowKey::Text(self.check.clone()),
            RunColumn::Reason => RowKey::Text(self.reason.clone()),
        }
    }
}

/// A row of the table of a recording's verdicts (`Session::verdict_rows`): a check of a section.
#[derive(Clone, Debug, PartialEq)]
pub struct VerdictRow {
    /// the section: its index in `Document::verdicts` (`Command::ShowSection`)
    pub section: usize,
    /// its part (its number in the file), and whether that is the part in view
    pub part: usize,
    pub here: bool,
    /// where it starts (under the time base on the part in view; else from its part's start) and how long it is
    pub at: String,
    pub length: String,
    /// the same in its part's ticks (to sort by)
    pub t0: Tick,
    pub ticks: Tick,
    pub path: String,
    /// the section's worst status, and the check's
    pub section_status: RunStatus,
    pub status: RunStatus,
    /// the check (empty: a section of no checks) and why it is so
    pub check: String,
    pub reason: String,
}

/// A check of a section as the run open has it beside what the recording keeps (`Session::run_vs_recorded`): one
/// of them may have none.
#[derive(Clone, Debug, PartialEq)]
pub struct CompareRow {
    pub path: String,
    /// the check (empty: a section of no checks)
    pub check: String,
    /// the run's (on this recording's capture) and the recording's (`verify/verdicts.json`): the worst of each
    pub run: Option<RunStatus>,
    pub recorded: Option<RunStatus>,
    pub run_reason: String,
    pub recorded_reason: String,
}

impl CompareRow {
    /// They are not the same (one has it, the other not; or another status).
    pub fn differs(&self) -> bool {
        self.run != self.recorded
    }
}

/// The run's results on capture `file` beside the recording's own verdicts (every part's), by section and check:
/// the run's order, then those only the recording keeps; the worst where a section is there more than once.
pub fn compare_rows(results: &[RunResult], file: &str, verdicts: &[RunSection]) -> Vec<CompareRow> {
    let mut rows: Vec<CompareRow> = vec![];
    let mut put = |path: &str, check: &str, st: RunStatus, reason: &str, run: bool| {
        let i = match rows.iter().position(|r| r.path == path && r.check == check) {
            Some(i) => i,
            None => {
                rows.push(CompareRow {
                    path: path.into(),
                    check: check.into(),
                    run: None,
                    recorded: None,
                    run_reason: String::new(),
                    recorded_reason: String::new(),
                });
                rows.len() - 1
            }
        };
        let r = &mut rows[i];
        let (slot, why) = if run {
            (&mut r.run, &mut r.run_reason)
        } else {
            (&mut r.recorded, &mut r.recorded_reason)
        };
        if slot.is_none_or(|s| st > s) {
            *slot = Some(st);
            *why = reason.into();
        }
    };
    for x in results
        .iter()
        .filter(|x| x.capture.as_deref().is_none_or(|c| c == file))
    {
        put(&x.path, &x.check, x.status, &x.reason, true);
    }
    for v in verdicts {
        if v.checks.is_empty() {
            put(&v.path, "", v.status, "", false);
        }
        for c in &v.checks {
            put(&v.path, &c.check, c.status, &c.reason, false);
        }
    }
    rows
}

/// A run opened.
#[derive(Clone, Debug, PartialEq)]
pub struct RunView {
    pub dir: String,
    /// its captures' files, in order
    pub captures: Vec<String>,
    pub results: Vec<RunResult>,
    pub sections: Vec<RunSection>,
    /// "3 ok, 1 ng, ..." (verify's summary line; empty until verified)
    pub summary: String,
    /// its verification is done (`results`, `sections` and `summary` are its); false while the job runs
    /// (`Command::OpenRun` reads run.json at once and verifies in the background: `job::VerifyWork`)
    pub verified: bool,
    /// the verification failed: why (the run's captures can still be opened)
    pub error: Option<String>,
}

/// The run directory of a path: the directory itself, or the one holding its run.json.
#[cfg(feature = "native")]
pub fn run_dir(path: &std::path::Path) -> &std::path::Path {
    if path.file_name().is_some_and(|n| n == "run.json") {
        path.parent().unwrap_or(path)
    } else {
        path
    }
}

impl RunView {
    /// A run directory (its run.json) read, not verified yet: its captures (cheap, as opening it goes).
    #[cfg(feature = "native")]
    pub fn read(dir: &std::path::Path) -> Result<RunView, String> {
        let dir = run_dir(dir);
        let path = dir.join("run.json");
        let text = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        RunView::parse(&dir.to_string_lossy(), &text)
    }

    /// A run from its run.json's text (`dir`: how it is named), not verified yet: its captures.
    pub fn parse(dir: &str, run_json: &str) -> Result<RunView, String> {
        let doc = wireskein_io::j::J::parse(run_json).map_err(|e| format!("{dir}/run.json: {e}"))?;
        let captures = doc
            .get("captures")
            .list()
            .iter()
            .filter_map(|c| c.get("file").s().map(String::from))
            .collect();
        Ok(RunView::given(dir, captures))
    }

    /// A run directory (its run.json) verified and its sections placed, at once (`read`, then what the verify job
    /// does).
    #[cfg(feature = "native")]
    pub fn open(dir: &std::path::Path) -> Result<RunView, String> {
        let mut r = RunView::read(dir)?;
        let (results, summary) = verify_results(run_dir(dir))?;
        r.sections = place_sections(run_dir(dir), &results)?;
        r.results = results;
        r.summary = summary;
        r.verified = true;
        Ok(r)
    }

    /// A run given by the frontend (the web served by `wireskein gui`, which reads the run directory for it): its
    /// directory as the frontend names it and its captures' files (run.json's, in order), not verified yet
    /// (`given_report` gives the verification when it comes).
    pub fn given(dir: &str, captures: Vec<String>) -> RunView {
        RunView {
            dir: dir.into(),
            captures,
            results: vec![],
            sections: vec![],
            summary: String::new(),
            verified: false,
            error: None,
        }
    }

    /// The verification given (`Command::RunVerified`): verify's JSON report (its `results`, each with path,
    /// capture, check, status and reason, and its `summary`) and the run's sections as `wireskein verify`'s
    /// `sections` gives them (path, file, part, window as ticks of that part or null, why), each placed with the
    /// worst of its results as `place_sections` places them.
    pub fn given_report(&mut self, report: &serde_json::Value, sections: &serde_json::Value) {
        let s = |v: &serde_json::Value| v.as_str().unwrap_or("").to_string();
        let results: Vec<RunResult> = report["results"]
            .as_array()
            .map(|a| a.as_slice())
            .unwrap_or(&[])
            .iter()
            .map(|r| RunResult {
                path: s(&r["path"]),
                capture: r["capture"].as_str().map(String::from),
                check: s(&r["check"]),
                status: RunStatus::of(r["status"].as_str().unwrap_or("")),
                reason: s(&r["reason"]),
            })
            .collect();
        self.sections = sections
            .as_array()
            .map(|a| a.as_slice())
            .unwrap_or(&[])
            .iter()
            .map(|x| {
                let path = s(&x["path"]);
                let file = x["file"].as_str().map(String::from);
                let window = match x["window"].as_array().map(|w| w.as_slice()) {
                    Some([a, b]) => a.as_i64().zip(b.as_i64()),
                    _ => None,
                };
                RunSection {
                    status: section_status(&results, &path, file.as_deref()),
                    path,
                    file,
                    part: x["part"].as_i64().unwrap_or(0).max(0) as usize,
                    window,
                    why: s(&x["why"]),
                    checks: vec![],
                }
            })
            .collect();
        self.summary = summary_line(&report["summary"]);
        self.results = results;
        self.verified = true;
        self.error = None;
    }

    /// The sections on part `part` (its number in the file) of capture `file`.
    pub fn sections_on<'a>(&'a self, file: &'a str, part: usize) -> impl Iterator<Item = &'a RunSection> + 'a {
        self.sections
            .iter()
            .filter(move |s| s.file.as_deref() == Some(file) && s.part == part)
    }

    /// The worst status of the whole run.
    pub fn worst(&self) -> RunStatus {
        self.results.iter().map(|r| r.status).max().unwrap_or(RunStatus::None)
    }
}

/// The run's verification (the long part: every expectation judged on its captures): its results and verify's
/// summary line.
#[cfg(feature = "native")]
pub fn verify_results(dir: &std::path::Path) -> Result<(Vec<RunResult>, String), String> {
    verify_results_with(dir, |_, _| true)
}

/// `verify_results` an expected section at a time (`wireskein_verify::verify_with`): `step(done, total)` before
/// the first section and after each; false stops it (`Err(wireskein_verify::report::CANCELLED)`).
#[cfg(feature = "native")]
pub fn verify_results_with(
    dir: &std::path::Path,
    step: impl FnMut(usize, usize) -> bool,
) -> Result<(Vec<RunResult>, String), String> {
    {
        let rep = wireskein_verify::verify_with(dir, step)?;
        let results: Vec<RunResult> = rep
            .get("results")
            .list()
            .iter()
            .map(|r| RunResult {
                path: r.get("path").s().unwrap_or("").into(),
                capture: r.get("capture").s().map(String::from),
                check: r.get("check").s().unwrap_or("").into(),
                status: RunStatus::of(r.get("status").s().unwrap_or("")),
                reason: r.get("reason").s().unwrap_or("").into(),
            })
            .collect();
        Ok((results, wireskein_verify::summary_line(&rep)))
    }
}

/// The run's sections placed on its captures, each with the worst of its results there.
#[cfg(feature = "native")]
pub fn place_sections(dir: &std::path::Path, results: &[RunResult]) -> Result<Vec<RunSection>, String> {
    place_sections_with(dir, results, |_, _| true)
}

/// `place_sections` a segment of the run at a time (`wireskein_verify::report::sections_with`), `step` as
/// `verify_results_with` calls it.
#[cfg(feature = "native")]
pub fn place_sections_with(
    dir: &std::path::Path,
    results: &[RunResult],
    step: impl FnMut(usize, usize) -> bool,
) -> Result<Vec<RunSection>, String> {
    {
        let mut sections = vec![];
        for s in wireskein_verify::report::sections_with(dir, step)? {
            let window = match s.window.list() {
                [a, b] => a.i().zip(b.i()),
                _ => None,
            };
            let status = section_status(results, &s.path, s.file.as_deref());
            sections.push(RunSection {
                path: s.path,
                file: s.file,
                part: s.part.i().unwrap_or(0).max(0) as usize,
                window,
                status,
                why: s.why,
                checks: vec![],
            });
        }
        Ok(sections)
    }
}

/// The worst status of a section's results on capture `file` (the results of no capture of their own count on each).
fn section_status(results: &[RunResult], path: &str, file: Option<&str>) -> RunStatus {
    results
        .iter()
        .filter(|r| r.path == path && (r.capture.is_none() || r.capture.as_deref() == file))
        .map(|r| r.status)
        .max()
        .unwrap_or(RunStatus::None)
}

/// The verdicts a recording keeps (its `verify/verdicts.json`, wireskein-format §5.8, as `wireskein verify --mark`
/// writes it) as sections of a run: every part's, each its span (`window`), path and status, `why` its checks one a
/// line ("check: status - reason"); `file` none (they are the recording's own). None of an entry of another format.
pub fn verdicts_of(data: &[u8]) -> Vec<RunSection> {
    let Ok(doc) = serde_json::from_slice::<serde_json::Value>(data) else {
        return vec![];
    };
    if doc["format"].as_str() != Some(wireskein_io::markers::VERDICTS_FORMAT) {
        return vec![];
    }
    let s = |v: &serde_json::Value| v.as_str().unwrap_or("").to_string();
    doc["verdicts"]
        .as_array()
        .map(|a| a.as_slice())
        .unwrap_or(&[])
        .iter()
        .filter_map(|v| {
            let t = v["t"].as_f64()?.round() as Tick;
            let end = v["end"].as_f64().map_or(t, |e| e.round() as Tick);
            let path = s(&v["path"]);
            let checks: Vec<RunResult> = v["checks"]
                .as_array()
                .map(|a| a.as_slice())
                .unwrap_or(&[])
                .iter()
                .map(|c| RunResult {
                    path: path.clone(),
                    capture: None,
                    check: s(&c["check"]),
                    status: RunStatus::of(c["status"].as_str().unwrap_or("")),
                    reason: s(&c["reason"]),
                })
                .collect();
            let why = v["checks"]
                .as_array()
                .map(|a| a.as_slice())
                .unwrap_or(&[])
                .iter()
                .map(|c| match c["reason"].as_str().filter(|r| !r.is_empty()) {
                    Some(r) => format!("{}: {} - {r}", s(&c["check"]), s(&c["status"])),
                    None => format!("{}: {}", s(&c["check"]), s(&c["status"])),
                })
                .collect::<Vec<_>>()
                .join("\n");
            Some(RunSection {
                path,
                file: None,
                part: v["part"].as_u64().unwrap_or(0) as usize,
                window: Some((t.min(end), t.max(end))),
                status: RunStatus::of(v["status"].as_str().unwrap_or("")),
                why,
                checks,
            })
        })
        .collect()
}

/// verify's summary line of a report's `summary` (as `wireskein_verify::summary_line` and Python's
/// `verify.summary_line` write it).
pub fn summary_line(s: &serde_json::Value) -> String {
    let n = |k: &str| s[k].as_i64().unwrap_or(0);
    let nn = n("notices");
    format!(
        "{} ok, {} ng, {} unchecked, {} measured{} ({} segments, {} captures)",
        n("ok"),
        n("ng"),
        n("unchecked"),
        n("measured"),
        if nn > 0 {
            format!(", {nn} notice{}", if nn != 1 { "s" } else { "" })
        } else {
            String::new()
        },
        n("segments"),
        n("captures")
    )
}
