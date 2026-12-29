//! How long a recording takes from its file to the screen: the file read, each job the session runs on it (the lines'
//! summaries, the analysis), the results given to the session (the frame it happens in waits for that), the summary
//! panel and the first frames' scenes.
//!
//! `cargo run --release -p wireskein-view --example open_bench -- FILE...`

use std::time::Instant;
use wireskein_view::command::{Command, ViewId};
use wireskein_view::document::Document;
use wireskein_view::summary::Summary;
use wireskein_view::{Lang, Session};

fn main() -> Result<(), String> {
    for f in std::env::args().skip(1) {
        let whole = Instant::now();
        let took = |t: Instant| t.elapsed().as_secs_f64() * 1e3;
        let t = Instant::now();
        let doc = Document::open_path(f.as_ref(), 0)?;
        println!("{f}\n  read       {:9.1} ms", took(t));
        let mut s = Session::new();
        s.ask_unsaved = false;
        s.apply(Command::Resize { width: 1600.0 })?;
        let t = Instant::now();
        s.open(doc);
        println!("  opened     {:9.1} ms", took(t));
        while let Some(mut job) = s.take_job() {
            let what = format!("{:?} {}", job.kind, job.label);
            let t = Instant::now();
            job.run();
            let ran = took(t);
            let t = Instant::now();
            s.finish_job(job);
            println!("  job        {ran:9.1} ms, taken in {:.1} ms: {what}", took(t));
        }
        let t = Instant::now();
        let rows = Summary::of_session(&s).rows(Lang::En).len();
        println!("  summary    {:9.1} ms, {rows} rows", took(t));
        for frame in ["the first", "the next"] {
            let t = Instant::now();
            s.scene(ViewId(1), 7.0);
            println!("  scene      {:9.1} ms, {frame} frame", took(t));
        }
        println!("  in all     {:9.1} ms", took(whole));
    }
    Ok(())
}
