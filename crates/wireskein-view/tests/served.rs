//! The web served by `wireskein gui`: a recording fetched from a URL is given back to be written there (its origin),
//! notes added to it go with it, a test run is given by the frontend (run.json's captures, then the verification
//! the server made) and its captures are opened from their bytes.
#![cfg(feature = "native")] // a run verified here to compare; AddNote with the clock

use serde_json::{Value, json};
use std::sync::Arc;
use wireskein_view::command::Command;
use wireskein_view::document::Document;
use wireskein_view::run::{RunStatus, RunView};
use wireskein_view::session::Answer;
use wireskein_view::{Outcome, Session, Tick};

fn line(name: &str, edges: Vec<Tick>) -> wireskein_io::Line {
    wireskein_io::Line {
        name: name.into(),
        initial: 0,
        edges,
        step: 1,
        phase: 0,
        reduction: None,
        acquisition: Default::default(),
    }
}

/// A small WireSkein file's bytes.
fn recording() -> Vec<u8> {
    let part = wireskein_io::Part {
        part: 0,
        parts: None,
        ticks: 1000,
        tick0: Some(0),
        meta: Default::default(),
        lines: vec![line("clk", (1..100).map(|i| i * 10).collect())],
        events: vec![],
        analog: vec![],
        skipped: vec![],
    };
    let cap = wireskein_io::Capture {
        kind: wireskein_io::Kind::WireSkein,
        tick_hz: (1_000_000, 1),
        id: None,
        complete: true,
        lost: vec![],
        layout: "timeline".into(),
        n_parts: 1,
        meta: Default::default(),
        parts: vec![part],
    };
    let mut out = std::io::Cursor::new(vec![]);
    wireskein_io::write::write_wireskein_to(&mut out, &cap, &[]).unwrap();
    out.into_inner()
}

fn open_from(s: &mut Session, url: &str) {
    s.apply(Command::OpenBytesFrom {
        name: "a.wireskein".into(),
        bytes: recording(),
        part: 0,
        origin: url.into(),
    })
    .unwrap();
}

#[test]
fn a_save_goes_back_where_the_recording_came_from() {
    let mut s = Session::new();
    open_from(&mut s, "/files/a.wireskein");
    assert_eq!(s.doc.as_ref().unwrap().origin.as_deref(), Some("/files/a.wireskein"));
    s.apply(Command::AddMarker {
        t: Some(100),
        name: Some("here".into()),
    })
    .unwrap();
    assert!(s.unsaved().unwrap().markers);
    let Outcome::File {
        name, bytes, origin, ..
    } = s.apply(Command::SaveMarkers).unwrap()
    else {
        panic!("a file to keep")
    };
    assert_eq!(
        (name.as_str(), origin.as_deref()),
        ("a.wireskein", Some("/files/a.wireskein"))
    );
    assert!(s.unsaved().is_none());
    let back = Document::from_bytes("a.wireskein", Arc::new(bytes.to_vec()), 0).unwrap();
    assert_eq!(back.markers.len(), 1);
    assert_eq!((back.analysis_range, back.view_analysis.clone()), (None, None));
    // the range analyzed alone kept with it (view/analysis.json), read back when it is opened again
    s.apply(Command::AnalyzeRange {
        range: Some((200, 100)),
    })
    .unwrap();
    let Outcome::File { bytes, .. } = s.apply(Command::SaveMarkers).unwrap() else {
        panic!("a file to keep")
    };
    let back = Document::from_bytes("a.wireskein", Arc::new(bytes.to_vec()), 0).unwrap();
    assert_eq!(back.analysis_range, Some((100, 200)));
    assert_eq!(
        back.view_analysis,
        Some(serde_json::json!([{"part": 0, "t": 100, "end": 200}]))
    );
    // all of the part again: an empty list written in its place
    s.apply(Command::AnalyzeRange { range: None }).unwrap();
    let Outcome::File { bytes, .. } = s.apply(Command::SaveMarkers).unwrap() else {
        panic!("a file to keep")
    };
    let back = Document::from_bytes("a.wireskein", Arc::new(bytes.to_vec()), 0).unwrap();
    assert_eq!(
        (back.analysis_range, back.view_analysis),
        (None, Some(serde_json::json!([])))
    );
    // another part read again from the same bytes keeps where they came from
    s.apply(Command::OpenPart(0)).unwrap();
    assert_eq!(s.doc.as_ref().unwrap().origin.as_deref(), Some("/files/a.wireskein"));

    // a file chosen or dropped (no origin): a download
    let mut d = Session::new();
    d.apply(Command::OpenBytes {
        name: "a.wireskein".into(),
        bytes: recording(),
        part: 0,
    })
    .unwrap();
    d.apply(Command::AddMarker { t: Some(5), name: None }).unwrap();
    let Outcome::File { origin, .. } = d.apply(Command::SaveMarkers).unwrap() else {
        panic!("a file to keep")
    };
    assert_eq!(origin, None);
}

#[test]
fn the_question_saves_the_first_recording_to_its_own_origin() {
    let mut s = Session::new();
    open_from(&mut s, "/files/a.wireskein");
    s.apply(Command::AddMarker {
        t: Some(100),
        name: None,
    })
    .unwrap();
    // another recording from another URL: asked first, then the file given back is the first one's, to its URL
    s.apply(Command::OpenBytesFrom {
        name: "b.wireskein".into(),
        bytes: recording(),
        part: 0,
        origin: "/files/b.wireskein".into(),
    })
    .unwrap();
    assert!(s.confirm().is_some());
    let Outcome::File { origin, bytes, .. } = s.apply(Command::Unsaved(Answer::Save { path: None })).unwrap() else {
        panic!("a file to keep")
    };
    assert_eq!(origin.as_deref(), Some("/files/a.wireskein"));
    assert_eq!(
        Document::from_bytes("a", Arc::new(bytes.to_vec()), 0)
            .unwrap()
            .markers
            .len(),
        1
    );
    assert_eq!(s.doc.as_ref().unwrap().origin.as_deref(), Some("/files/b.wireskein"));
}

/// The server refused the write (the file changed there since it was fetched: 412): what the save took as kept is
/// unsaved again and the question asked (`Reason::Changed`): overwrite (the file again, `overwrite`: `If-Match: *`),
/// a download (no origin) or cancel (still unsaved); refused for a recording no longer open (the web downloads).
#[test]
fn a_write_refused_for_a_changed_file_is_asked_about() {
    use wireskein_view::session::{Reason, Then};
    let mut s = Session::new();
    open_from(&mut s, "/files/a.wireskein");
    s.apply(Command::AddMarker {
        t: Some(100),
        name: Some("here".into()),
    })
    .unwrap();
    let Outcome::File { overwrite, .. } = s.apply(Command::SaveMarkers).unwrap() else {
        panic!("a file to keep")
    };
    assert!(!overwrite && s.unsaved().is_none());
    // the frontend's PUT answered 412
    assert!(
        s.apply(Command::SaveRefused {
            origin: "/files/b.wireskein".into()
        })
        .is_err(),
        "not the recording open"
    );
    s.apply(Command::SaveRefused {
        origin: "/files/a.wireskein".into(),
    })
    .unwrap();
    let c = s.confirm().unwrap().clone();
    assert_eq!((c.reason, &c.then), (Reason::Changed, &Then::Stay));
    assert!(c.unsaved.markers && !c.unsaved.notes && c.can_cancel());
    assert!(s.unsaved().unwrap().markers, "unsaved again");
    // asked once at a time
    assert!(
        s.apply(Command::SaveRefused {
            origin: "/files/a.wireskein".into()
        })
        .is_err()
    );
    // cancelled: nothing given, still unsaved
    assert_eq!(s.apply(Command::Unsaved(Answer::Cancel)).unwrap(), Outcome::None);
    assert!(s.confirm().is_none() && s.unsaved().unwrap().markers);
    // a download: the file without its origin (the one where it was left as the other tool wrote it)
    s.apply(Command::SaveMarkers).unwrap();
    s.apply(Command::SaveRefused {
        origin: "/files/a.wireskein".into(),
    })
    .unwrap();
    let Outcome::File {
        origin,
        overwrite,
        bytes,
        ..
    } = s.apply(Command::Unsaved(Answer::SaveCopy { path: None })).unwrap()
    else {
        panic!("a download")
    };
    assert_eq!((origin, overwrite), (None, false));
    assert_eq!(
        Document::from_bytes("a", Arc::new(bytes.to_vec()), 0)
            .unwrap()
            .markers
            .len(),
        1
    );
    assert!(s.confirm().is_none() && s.unsaved().is_none());
    // overwrite anyway: back to the origin, written over whatever is there
    s.apply(Command::AddNoteAt {
        text: "a note".into(),
        time: "t0".into(),
    })
    .unwrap();
    s.apply(Command::SaveMarkers).unwrap();
    s.apply(Command::SaveRefused {
        origin: "/files/a.wireskein".into(),
    })
    .unwrap();
    let c = s.confirm().unwrap();
    assert!(c.unsaved.notes && !c.unsaved.markers, "what was unsaved, as it was");
    let Outcome::File { origin, overwrite, .. } = s.apply(Command::Unsaved(Answer::Overwrite)).unwrap() else {
        panic!("a file to keep")
    };
    assert_eq!((origin.as_deref(), overwrite), (Some("/files/a.wireskein"), true));
    assert!(s.confirm().is_none() && s.unsaved().is_none());
    // the question before letting go, saved, refused after the recording went: an error (the web downloads)
    s.apply(Command::AddMarker { t: Some(5), name: None }).unwrap();
    s.apply(Command::Close).unwrap();
    let Outcome::File { .. } = s.apply(Command::Unsaved(Answer::Save { path: None })).unwrap() else {
        panic!("a file to keep")
    };
    assert!(s.doc.is_none());
    assert!(
        s.apply(Command::SaveRefused {
            origin: "/files/a.wireskein".into()
        })
        .is_err()
    );
}

#[test]
fn notes_added_go_with_the_file() {
    let mut s = Session::new();
    open_from(&mut s, "/files/a.wireskein");
    assert!(
        s.apply(Command::AddNoteAt {
            text: " ".into(),
            time: "t".into()
        })
        .is_err()
    );
    s.apply(Command::AddNoteAt {
        text: "probe moved to P3".into(),
        time: "2026-12-02T10:00:00+09:00".into(),
    })
    .unwrap();
    let u = s.unsaved().unwrap();
    assert!(u.notes && !u.markers);
    let d = s.doc.as_ref().unwrap();
    assert_eq!(d.notes.len(), 1);
    assert_eq!(d.notes[0].text, "probe moved to P3");
    // saved: the note in the file given back, numbered as the log numbers them, nothing left unsaved
    let Outcome::File { bytes, origin, .. } = s.apply(Command::SaveMarkers).unwrap() else {
        panic!("a file to keep")
    };
    assert_eq!(origin.as_deref(), Some("/files/a.wireskein"));
    assert!(s.unsaved().is_none());
    let raw = wireskein_io::wsk::entry(&bytes, "notes/0001.json").unwrap();
    let note: Value = serde_json::from_slice(&raw).unwrap();
    assert_eq!(
        note,
        json!({"time": "2026-12-02T10:00:00+09:00", "content": "probe moved to P3", "by": "viewer"})
    );
    let back = Document::from_bytes("a", Arc::new(bytes.to_vec()), 0).unwrap();
    assert_eq!(back.notes.len(), 1);
    // AddNote (the native clock) writes the next one
    s.apply(Command::AddNote { text: "again".into() }).unwrap();
    assert_eq!(s.doc.as_ref().unwrap().notes.len(), 2);
    assert!(s.unsaved().unwrap().notes);
    // a made-up recording keeps none
    s.apply(Command::Unsaved(Answer::Discard)).ok();
    let mut m = Session::new();
    m.apply(Command::OpenSynth {
        changes: 1000,
        lines: 1,
    })
    .unwrap();
    assert!(
        m.apply(Command::AddNoteAt {
            text: "x".into(),
            time: "t".into()
        })
        .is_err()
    );
}

/// A run's report and sections as `wireskein gui` gives them (verify's JSON; the sections without their capture).
fn served_run(dir: &std::path::Path) -> (Value, Value) {
    let rep = wireskein_verify::verify(dir).unwrap();
    let report: Value = serde_json::from_str(&rep.dumps()).unwrap();
    let sections: Vec<Value> = wireskein_verify::report::sections(dir)
        .unwrap()
        .into_iter()
        .map(|s| {
            json!({
                "path": s.path, "file": s.file, "why": s.why,
                "part": serde_json::from_str::<Value>(&s.part.dumps()).unwrap(),
                "window": serde_json::from_str::<Value>(&s.window.dumps()).unwrap(),
            })
        })
        .collect();
    (report, Value::Array(sections))
}

#[test]
fn a_run_given_by_the_frontend() {
    let dir = std::path::Path::new(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/data/i2c_bench/x035_100k"
    ));
    let mut s = Session::new();
    s.apply(Command::OpenRunGiven {
        dir: "i2c_bench/x035_100k".into(),
        captures: vec!["c0001.wireskein".into()],
    })
    .unwrap();
    let r = s.run.as_ref().unwrap();
    assert!(!r.verified && r.results.is_empty());
    // its capture opened from bytes, keeping the run (a file opened from bytes otherwise leaves it)
    let bytes = std::fs::read(dir.join("c0001.wireskein")).unwrap();
    s.apply(Command::OpenRunCaptureBytes {
        capture: 0,
        bytes: bytes.clone(),
        part: None,
        origin: Some("/files/i2c_bench/x035_100k/c0001.wireskein".into()),
    })
    .unwrap();
    assert!(s.run.is_some());
    assert_eq!(s.file_name().as_deref(), Some("c0001.wireskein"));
    assert!(
        s.apply(Command::OpenRunCaptureBytes {
            capture: 5,
            bytes: vec![],
            part: None,
            origin: None
        })
        .is_err()
    );
    // the verification given: the same results, sections and summary as the run verified here
    let (report, sections) = served_run(dir);
    assert!(
        s.apply(Command::RunVerified {
            dir: "elsewhere".into(),
            report: report.clone(),
            sections: sections.clone(),
            error: None
        })
        .is_err()
    );
    s.apply(Command::RunVerified {
        dir: "i2c_bench/x035_100k".into(),
        report,
        sections,
        error: None,
    })
    .unwrap();
    let mine = RunView::open(dir).unwrap();
    let r = s.run.as_ref().unwrap();
    assert!(r.verified && r.error.is_none());
    assert_eq!(r.results, mine.results);
    assert_eq!(r.sections, mine.sections);
    assert_eq!(r.summary, mine.summary);
    // the bands on this recording, NG among them as the native run has them
    s.apply(Command::Resize { width: 1000.0 }).unwrap();
    s.apply(Command::Fit).unwrap();
    let on: Vec<(usize, wireskein_view::run::RunSection)> =
        s.run_sections().into_iter().map(|(i, x)| (i, x.clone())).collect();
    assert!(!on.is_empty());
    assert_eq!(
        s.scene(wireskein_view::command::ViewId(1), 7.0).unwrap().sections.len(),
        on.len()
    );
    let ng = on.iter().filter(|(_, x)| x.status == RunStatus::Ng).count();
    if ng > 0 {
        s.apply(Command::NextNg).ok();
    }
    let (i, _) = on.iter().find(|(_, x)| x.window.is_some()).unwrap();
    s.apply(Command::ShowSection(*i)).unwrap();

    // a verification that failed says why; the captures still open
    s.apply(Command::RunVerified {
        dir: "i2c_bench/x035_100k".into(),
        report: Value::Null,
        sections: Value::Null,
        error: Some("verify: boom".into()),
    })
    .unwrap();
    assert_eq!(s.run.as_ref().unwrap().error.as_deref(), Some("verify: boom"));
    // a marker on a run's capture: the question before another capture opens, the save to its URL
    s.apply(Command::AddMarker {
        t: Some(10),
        name: None,
    })
    .unwrap();
    s.apply(Command::OpenRunCaptureBytes {
        capture: 0,
        bytes,
        part: None,
        origin: Some("/files/i2c_bench/x035_100k/c0001.wireskein".into()),
    })
    .unwrap();
    assert!(s.confirm().is_some());
    let Outcome::File { origin, .. } = s.apply(Command::Unsaved(Answer::Save { path: None })).unwrap() else {
        panic!("a file to keep")
    };
    assert_eq!(origin.as_deref(), Some("/files/i2c_bench/x035_100k/c0001.wireskein"));
    assert!(s.run.is_some() && s.doc.is_some());
    // a file opened from elsewhere leaves the run
    open_from(&mut s, "/files/a.wireskein");
    assert!(s.run.is_none());
}

#[test]
fn the_summary_line_is_verifys() {
    let s = json!({"ok": 3, "ng": 1, "unchecked": 0, "measured": 2, "notices": 1, "segments": 4, "captures": 2});
    assert_eq!(
        wireskein_view::run::summary_line(&s),
        "3 ok, 1 ng, 0 unchecked, 2 measured, 1 notice (4 segments, 2 captures)"
    );
}
