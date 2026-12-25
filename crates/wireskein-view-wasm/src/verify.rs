//! A test run verified in the page: a folder dropped or chosen there, its files read as they are needed
//! (`verify.worker.ts`), with no server and no paths.

use wireskein_verify::files::Files;
use wireskein_verify::{J, report};

/// The verification as the app takes it (`Command::RunVerified`, the same as `wireskein gui`'s `/api/run/report`
/// gives): verify's results (path, capture, check, status, reason) and summary, and the run's sections (path, file,
/// part, window, why); or `{"error"}`. `tables`: the protocol tables in use (`Session::protocol_tables`).
/// `step(phase, done, total)`: how far it is, "judge" the expected sections and then "place" the run's; false stops it.
pub fn run_report(
    run: &dyn Files,
    tables: Vec<serde_json::Value>,
    mut step: impl FnMut(&str, usize, usize) -> bool,
) -> J {
    wireskein_verify::decoded::set_protocol_tables(tables);
    let made = report::verify_of(run, |d, n| step("judge", d, n)).and_then(|rep| {
        let sections = report::sections_of(run, |d, n| step("place", d, n))?;
        Ok((rep, sections))
    });
    let (rep, sections) = match made {
        Ok(x) => x,
        Err(e) => return J::Dict(vec![("error".into(), J::from(e))]),
    };
    let results = rep.get("results").list().iter().map(|r| {
        let keep = ["path", "capture", "check", "status", "reason"];
        J::Dict(keep.iter().map(|&k| (k.into(), r.get(k).clone())).collect())
    });
    let sections = sections.into_iter().map(|s| {
        J::Dict(vec![
            ("path".into(), J::from(s.path)),
            ("file".into(), s.file.map_or(J::Null, J::from)),
            ("part".into(), s.part),
            ("window".into(), s.window),
            ("why".into(), J::from(s.why)),
        ])
    });
    J::Dict(vec![
        ("results".into(), J::List(results.collect())),
        ("summary".into(), rep.get("summary").clone()),
        ("sections".into(), J::List(sections.collect())),
    ])
}
