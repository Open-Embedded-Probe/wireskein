//! Ranges and markers by what a user wants (docs/design.md §6.1, the tutorial's §6.5): each use, A to G, from its
//! start to its end as a list of commands, on a made-up recording taken "without a trigger": a second of two UART
//! messages with a long quiet before and after. The original recording is never changed silently.

use std::sync::Arc;
use wireskein_view::command::{Command, UiAction};
use wireskein_view::document::{Document, Source};
use wireskein_view::job::JobKind;
use wireskein_view::overview::MarkKind;
use wireskein_view::range::{NoteKind, RangeFrom};
use wireskein_view::stats::Scope;
use wireskein_view::time::TimeBase;
use wireskein_view::{Outcome, Session, Tick};

fn line(name: &str, initial: u8, edges: Vec<Tick>) -> wireskein_io::Line {
    wireskein_io::Line {
        name: name.into(),
        initial,
        edges,
        step: 1,
        phase: 0,
        reduction: None,
        acquisition: Default::default(),
    }
}

/// UART at 100 ticks a bit (10 kBd at 1 MHz), 8N1, idle high: the bytes at their start ticks.
fn uart(name: &str, msgs: &[(Tick, &[u8])]) -> wireskein_io::Line {
    let mut edges = vec![];
    let mut level = 1u8;
    let mut put = |t: Tick, v: u8, edges: &mut Vec<Tick>| {
        if v != level {
            edges.push(t);
            level = v;
        }
    };
    for &(t0, bytes) in msgs {
        for (k, &b) in bytes.iter().enumerate() {
            let t = t0 + k as Tick * 1000;
            put(t, 0, &mut edges);
            for i in 0..8 {
                put(t + 100 * (i + 1), (b >> i) & 1, &mut edges);
            }
            put(t + 900, 1, &mut edges);
        }
    }
    line(name, 1, edges)
}

const TICKS: Tick = 1_000_000;
/// the first message's start, the second's
const FIRST: Tick = 400_000;
const SECOND: Tick = 430_000;

fn capture() -> wireskein_io::Capture {
    let msgs: Vec<(Tick, &[u8])> = vec![(FIRST, b"Hello, world\n"), (SECOND, b"Again\n")];
    let part = wireskein_io::Part {
        part: 0,
        parts: None,
        ticks: TICKS,
        tick0: Some(0),
        meta: Default::default(),
        lines: vec![uart("TX", &msgs), line("q", 0, vec![])],
        events: vec![],
        analog: vec![],
        skipped: vec![],
    };
    wireskein_io::Capture {
        kind: wireskein_io::Kind::WireSkein,
        tick_hz: (1_000_000, 1),
        id: None,
        complete: true,
        lost: vec![],
        layout: "timeline".into(),
        n_parts: 1,
        meta: Default::default(),
        parts: vec![part],
    }
}

fn run_jobs(s: &mut Session) {
    while s.step_jobs(1 << 12) {}
}

fn ready(mut s: Session) -> Session {
    s.apply(Command::Resize { width: 1000.0 }).unwrap();
    run_jobs(&mut s);
    s
}

/// The capture just taken: held in memory, not saved.
fn taken() -> Session {
    let cap = capture();
    let mut s = Session::new();
    s.open(Document::from_capture(cap.clone(), "long", Source::Memory(Arc::new(cap)), 0, &[], &[]).unwrap());
    ready(s)
}

/// The same as a WireSkein file held as bytes (a file opened).
fn file_bytes() -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    wireskein_io::write::write_wireskein_to(&mut out, &capture(), &[]).unwrap();
    out.into_inner()
}

fn opened() -> Session {
    let mut s = Session::new();
    s.open(Document::from_bytes("long.wireskein", Arc::new(file_bytes()), 0).unwrap());
    ready(s)
}

/// The start ticks of what was read on a line.
fn items_on(s: &Session, line: &str) -> Vec<Tick> {
    let Some(a) = s.analysis() else { return vec![] };
    a.claims
        .iter()
        .filter(|c| c.roles.iter().any(|(_, l)| l == line))
        .flat_map(|c| {
            c.layers
                .iter()
                .max_by_key(|l| l.len())
                .map(|l| l.track.items().iter().map(|i| i.s).collect::<Vec<_>>())
        })
        .flatten()
        .collect()
}

fn note(s: &Session, kind: NoteKind) -> Option<wireskein_view::range::LineNote> {
    s.result_line().notes.into_iter().find(|n| n.kind == kind)
}

fn by_id(s: &mut Session, id: &str) -> Outcome {
    let c = s
        .command_for(id)
        .unwrap_or_else(|| panic!("{id} has nothing to do here"));
    s.apply(c).unwrap()
}

fn state(s: &Session) -> (u64, Tick, String) {
    let d = s.doc.as_ref().unwrap();
    (d.generation, d.n_ticks, d.title.clone())
}

fn marker_marks(s: &Session) -> usize {
    let o = s.overview(1000).unwrap();
    o.marks.iter().filter(|m| m.kind == MarkKind::Marker).count()
}

fn temp(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("wireskein-ranges-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A. Taken long without a trigger: the quiet before and after tidied away, then all of it back.
#[test]
fn a_the_quiet_around_tidied_away_and_back() {
    let mut s = opened();
    let was = state(&s);
    let whole = items_on(&s, "TX");
    assert_eq!(whole.len(), 19, "{whole:?}");
    // offered on the line of results, not done by itself
    assert_eq!(s.doc.as_ref().unwrap().shown, None);
    let offer = note(&s, NoteKind::Offer).expect("the active part is offered");
    assert_eq!(offer.command, "range.narrow_active");
    assert!(offer.text.contains("96%"), "{}", offer.text);
    assert!(note(&s, NoteKind::Shown).is_none());
    // taken: the view, the overview, the tools' whole and the analysis are of the active part only
    by_id(&mut s, offer.command);
    run_jobs(&mut s);
    let (a, b) = s.doc.as_ref().unwrap().shown.expect("narrowed");
    assert!(
        a < FIRST && a > FIRST - 5000 && b > SECOND + 5900 && b < SECOND + 10_000,
        "{a} {b}"
    );
    assert_eq!(s.bounds(), (a, b));
    assert_eq!(state(&s), was, "the recording is as it was");
    let vp = s.view().vp;
    assert!(
        (vp.t0 - a as f64).abs() < 1.0 && (vp.t1() - b as f64).abs() < 1.0,
        "{vp:?}"
    );
    assert_eq!(wireskein_view::stats::scope_range(&s, Scope::Whole), Some((a, b)));
    let fit = s.overview_fit(1000.0);
    assert!((fit.t_of(0.0) - a as f64).abs() < 1.0 && (fit.t_of(1000.0) - b as f64).abs() < 1.0);
    assert_eq!(items_on(&s, "TX"), whole, "everything read is in the active part");
    // said in words, with the way back; the offer is gone
    let shown = note(&s, NoteKind::Shown).expect("said on the line of results");
    assert_eq!(shown.command, "range.whole");
    assert!(
        shown.text.contains("of 1 s") && shown.text.contains("ms"),
        "{}",
        shown.text
    );
    assert_eq!(s.shown_text(), Some(shown.text.clone()));
    assert!(note(&s, NoteKind::Offer).is_none());
    assert!(s.result_line().facts.starts_with("3"), "{}", s.result_line().facts);
    // no way out of the range by moving the view
    s.apply(Command::Fit).unwrap();
    s.apply(Command::ZoomOut).unwrap();
    s.apply(Command::PageLeft).unwrap();
    s.apply(Command::PageLeft).unwrap();
    let vp = s.view().vp;
    assert!(vp.t0 >= a as f64 - 1.0 && vp.t1() <= b as f64 + 1.0, "{vp:?}");
    // times stay as they are; the range's start as 0 is a matter of display
    assert_ne!(s.axis().label(a as f64), "0 s");
    by_id(&mut s, "time.shown");
    assert_eq!(s.time_base, TimeBase::Shown);
    assert_eq!(s.axis().label(a as f64), "0 s");
    // a save puts the range into the recording: it opens narrowed, all of it still there
    let Outcome::File { bytes, .. } = s.apply(Command::SaveMarkers).unwrap() else {
        panic!("a file to keep");
    };
    let mut r = Session::new();
    r.open(Document::from_bytes("long.wireskein", bytes, 0).unwrap());
    let mut r = ready(r);
    let d = r.doc.as_ref().unwrap();
    assert_eq!((d.shown, d.n_ticks), (Some((a, b)), TICKS));
    assert!(note(&r, NoteKind::Shown).is_some());
    let vp = r.view().vp;
    assert!((vp.t0 - a as f64).abs() < 1.0, "{vp:?}");
    // all of it back, at any time; and the narrowing undone and done again as any edit
    by_id(&mut r, "range.whole");
    assert_eq!(r.doc.as_ref().unwrap().shown, None);
    assert_eq!(r.bounds(), (0, TICKS));
    assert!(r.command_for("range.whole").is_some() && r.apply(Command::ShowWhole).is_err());
    by_id(&mut s, "range.whole");
    run_jobs(&mut s);
    assert!(note(&s, NoteKind::Shown).is_none() && note(&s, NoteKind::Offer).is_some());
    assert_eq!(s.view().vp.t0, 0.0);
    assert_eq!(s.axis().label(0.0), "0 s", "no range: its start is the part's");
    s.apply(Command::Undo).unwrap();
    assert_eq!(s.doc.as_ref().unwrap().shown, Some((a, b)));
    s.apply(Command::Redo).unwrap();
    assert_eq!(s.doc.as_ref().unwrap().shown, None);
    // narrowed by hand: the selection, else what the view shows
    s.apply(Command::SelectRange {
        t0: SECOND - 1000,
        t1: SECOND + 7000,
    })
    .unwrap();
    by_id(&mut s, "range.narrow");
    run_jobs(&mut s);
    assert_eq!(s.doc.as_ref().unwrap().shown, Some((SECOND - 1000, SECOND + 7000)));
    let part = items_on(&s, "TX");
    assert_eq!(part.len(), 6, "the second message only: {part:?}");
    s.apply(Command::ShowRange {
        t0: (SECOND + 1000) as f64,
        t1: (SECOND + 3000) as f64,
    })
    .unwrap();
    by_id(&mut s, "range.narrow");
    assert_eq!(s.doc.as_ref().unwrap().shown, Some((SECOND + 1000, SECOND + 3000)));
    assert_eq!(state(&s), was);
}

/// B. A place marked to come back to: put, named, gone to, listed, hidden.
#[test]
fn b_places_marked_listed_and_hidden() {
    let mut s = opened();
    // at the view's centre (no pointer here)
    s.apply(Command::ShowRange {
        t0: (FIRST - 5000) as f64,
        t1: (FIRST + 5000) as f64,
    })
    .unwrap();
    by_id(&mut s, "marker.add");
    s.apply(Command::AddMarker {
        t: Some(SECOND),
        name: Some("again".into()),
    })
    .unwrap();
    let rows = s.marker_rows();
    assert_eq!(rows.len(), 2);
    let (first, again) = (rows[0].id, rows[1].id);
    s.apply(Command::RenameMarker {
        id: first,
        name: "hello".into(),
    })
    .unwrap();
    s.apply(Command::SetMarkerNote {
        id: first,
        note: "the greeting".into(),
    })
    .unwrap();
    // the table: name, time, length (a point's reaches to the next marker, the last to the end), note
    let rows = s.marker_rows();
    assert_eq!(
        (rows[0].name.as_str(), rows[0].note.as_str(), rows[0].at.as_str()),
        ("hello", "the greeting", "400.0000 ms")
    );
    assert_eq!((rows[0].t, rows[0].end, rows[0].span), (FIRST, SECOND, false));
    assert_eq!(rows[0].length, "30.0000 ms");
    assert_eq!((rows[1].t, rows[1].end), (SECOND, TICKS));
    // gone to from the table, and by the keys' commands
    s.apply(Command::Fit).unwrap();
    s.apply(Command::ShowRange { t0: 0.0, t1: 10_000.0 }).unwrap();
    s.apply(Command::JumpMarker(again)).unwrap();
    let vp = s.view().vp;
    assert!(vp.t0 < SECOND as f64 && vp.t1() > SECOND as f64);
    assert!(s.marker_rows()[1].chosen);
    s.apply(Command::PrevMarker).unwrap();
    assert!(s.view().vp.t0 < FIRST as f64 && s.view().vp.t1() < SECOND as f64);
    // hidden by its row: not drawn, passed by "next marker", still listed, and counted in words
    assert_eq!(marker_marks(&s), 2);
    s.apply(Command::HideMarker {
        id: again,
        hidden: true,
    })
    .unwrap();
    assert_eq!(marker_marks(&s), 1);
    assert!(s.apply(Command::NextMarker).is_err(), "the hidden one is passed");
    let rows = s.marker_rows();
    assert_eq!((rows.len(), rows[1].hidden), (2, true));
    let hidden = note(&s, NoteKind::Hidden).expect("the count is said");
    assert!(hidden.text.contains('1'), "{}", hidden.text);
    // all hidden with one key, nothing removed
    by_id(&mut s, "marker.hide_all");
    assert!(s.markers_hidden);
    assert_eq!(marker_marks(&s), 0);
    assert!(note(&s, NoteKind::Hidden).unwrap().text.contains('2'));
    assert_eq!(s.doc.as_ref().unwrap().markers.len(), 2);
    // a row's hiding goes into the recording
    let Outcome::File { bytes, .. } = s.apply(Command::SaveMarkers).unwrap() else {
        panic!("a file to keep");
    };
    let d = Document::from_bytes("long.wireskein", bytes.clone(), 0).unwrap();
    let kept: Vec<(String, bool)> = d.markers.iter().map(|m| (m.name.clone(), m.hidden)).collect();
    assert_eq!(kept, [("hello".to_string(), false), ("again".to_string(), true)]);
    // and so does hiding them all (with the layout: `view/layout.json`'s `markers_hidden`), read by the next one
    // who opens the file; shown again and saved, it is not there
    assert_eq!(
        d.view_layout.as_ref().unwrap()["markers_hidden"],
        serde_json::json!(true)
    );
    let mut other = Session::new();
    other.ask_unsaved = false;
    other.open(d);
    assert!(other.markers_hidden);
    assert_eq!(other.n_markers_hidden(), 2);
    other.apply(Command::HideMarkers(false)).unwrap();
    assert!(
        other.unsaved().is_some_and(|u| u.markers),
        "to be saved as a row's hiding is"
    );
    let Outcome::File { bytes: shown, .. } = other.apply(Command::SaveMarkers).unwrap() else {
        panic!("a file to keep");
    };
    let d = Document::from_bytes("shown.wireskein", shown, 0).unwrap();
    assert!(d.view_layout.as_ref().unwrap().get("markers_hidden").is_none());
    // (a recording that keeps a layout without it: not hidden, whatever the one before was)
    let mut other = Session::new();
    other.ask_unsaved = false;
    other.open(Document::from_bytes("long.wireskein", bytes, 0).unwrap());
    assert!(other.markers_hidden);
    other.open(d);
    assert!(!other.markers_hidden);
    // shown again from the line of results
    let show = note(&s, NoteKind::Hidden).unwrap().command;
    by_id(&mut s, show);
    assert!(!s.markers_hidden);
    assert_eq!(marker_marks(&s), 2);
    assert!(note(&s, NoteKind::Hidden).is_none());
    // hiding is undone as any edit of the markers
    s.apply(Command::Undo).unwrap();
    assert!(s.marker_rows()[1].hidden);
}

/// C. One stretch only measured and analyzed, and said to be so.
#[test]
fn c_one_stretch_analyzed_and_said_so() {
    let mut s = opened();
    let whole = items_on(&s, "TX");
    assert!(note(&s, NoteKind::Analyzed).is_none());
    // the selection → a span marker (one key), and back to the selection from the marker
    s.apply(Command::SelectRange {
        t0: SECOND - 1000,
        t1: SECOND + 7000,
    })
    .unwrap();
    by_id(&mut s, "marker.from_range");
    let m = s.marker_rows()[0].clone();
    assert_eq!((m.t, m.end, m.span), (SECOND - 1000, SECOND + 7000, true));
    s.apply(Command::ClearRange).unwrap();
    assert!(s.command_for("analysis.range").is_none());
    s.apply(Command::SelectFrom(RangeFrom::Marker(m.id))).unwrap();
    assert_eq!(s.selection, Some((m.t, m.end)));
    // that range analyzed alone: said on the line of results, with the way back
    by_id(&mut s, "analysis.range");
    run_jobs(&mut s);
    let part = items_on(&s, "TX");
    assert_eq!(part.len(), 6, "{part:?}");
    assert!(part.iter().all(|&t| (m.t..m.end).contains(&t)));
    let said = note(&s, NoteKind::Analyzed).expect("said to be of a range only");
    assert!(
        said.text.contains("429 ms") && said.text.contains("437 ms"),
        "{}",
        said.text
    );
    assert_eq!(said.command, "analysis.whole");
    // a measuring tool's scope "selection" is that range
    assert_eq!(
        wireskein_view::stats::scope_range(&s, Scope::Selection),
        Some((m.t, m.end))
    );
    by_id(&mut s, said.command);
    run_jobs(&mut s);
    assert_eq!(items_on(&s, "TX"), whole);
    assert!(note(&s, NoteKind::Analyzed).is_none());
    // from a row of the table: the marker's stretch, with no selection made
    s.apply(Command::ClearRange).unwrap();
    let r = s.range_of(RangeFrom::Marker(m.id)).unwrap();
    s.apply(Command::AnalyzeRange { range: Some(r) }).unwrap();
    run_jobs(&mut s);
    assert_eq!(items_on(&s, "TX").len(), 6);
    assert_eq!(s.doc.as_ref().unwrap().n_ticks, TICKS);
}

/// The selection and the markers turn into each other; a range's end dragged snaps to a marker.
#[test]
fn the_selection_and_the_markers_turn_into_each_other() {
    let mut s = opened();
    for (t, name) in [(FIRST, "a"), (SECOND, "b"), (SECOND + 8000, "c")] {
        s.apply(Command::AddMarker {
            t: Some(t),
            name: Some(name.into()),
        })
        .unwrap();
    }
    let ids: Vec<_> = s.marker_rows().iter().map(|r| r.id).collect();
    // a point reads as the stretch up to the next marker
    s.apply(Command::SelectFrom(RangeFrom::Marker(ids[0]))).unwrap();
    assert_eq!(s.selection, Some((FIRST, SECOND)));
    // between two: the first selected, then "to" the other (Shift in the table)
    s.apply(Command::SelectFrom(RangeFrom::To(ids[2]))).unwrap();
    assert_eq!(s.selection, Some((FIRST, SECOND + 8000)));
    s.apply(Command::SelectFrom(RangeFrom::Between(ids[2], ids[1])))
        .unwrap();
    assert_eq!(s.selection, Some((SECOND, SECOND + 8000)));
    // dragged: an end within a few pixels of a marker is on it, one far from any is as dragged
    s.apply(Command::ShowRange {
        t0: (FIRST - 10_000) as f64,
        t1: (SECOND + 20_000) as f64,
    })
    .unwrap();
    let px = s.view().vp.tpp;
    let near = SECOND + (3.0 * px) as Tick;
    let far = FIRST + (40.0 * px) as Tick;
    s.apply(Command::DragRange { t0: far, t1: near }).unwrap();
    assert_eq!(s.selection, Some((far, SECOND)));
    // a hidden marker does not pull
    s.apply(Command::HideMarker {
        id: ids[1],
        hidden: true,
    })
    .unwrap();
    s.apply(Command::DragRange { t0: far, t1: near }).unwrap();
    assert_eq!(s.selection, Some((far, near)));
}

/// D. Only what matters handed over: saved under another name, the recording open as it was.
#[test]
fn d_a_range_saved_under_another_name() {
    let dir = temp("d");
    let mut s = opened();
    let was = state(&s);
    s.apply(Command::AddMarker {
        t: Some(SECOND + 100),
        name: Some("again".into()),
    })
    .unwrap();
    assert!(s.command_for("export.range").is_some());
    s.apply(Command::SelectRange {
        t0: SECOND - 1000,
        t1: SECOND + 7000,
    })
    .unwrap();
    assert_eq!(by_id(&mut s, "export.range"), Outcome::Ui(UiAction::ExportRange));
    let out = dir.join("part.wireskein");
    s.apply(Command::ExportRange {
        path: out.to_string_lossy().into(),
    })
    .unwrap();
    assert_eq!(state(&s), was, "the recording open does not change");
    assert_eq!(s.doc.as_ref().unwrap().shown, None);
    let d = Document::open_path(&out, 0).unwrap();
    assert_eq!(d.n_ticks, 8000);
    let marks: Vec<(String, Tick)> = d.markers.iter().map(|m| (m.name.clone(), m.t)).collect();
    assert_eq!(marks, [("again".to_string(), 1100)]);
    let _ = std::fs::remove_dir_all(&dir);
}

/// E. A part looked into beside the original: a new tab's recording, the one open as it was.
#[test]
fn e_a_range_in_a_new_tab() {
    let mut s = opened();
    let was = state(&s);
    assert!(s.take_tab().is_none());
    s.apply(Command::SelectRange {
        t0: SECOND - 1000,
        t1: SECOND + 7000,
    })
    .unwrap();
    assert_eq!(by_id(&mut s, "range.open_tab"), Outcome::Ui(UiAction::OpenRangeTab));
    let tab = s.take_tab().expect("a recording for the new tab").unwrap();
    assert!(s.take_tab().is_none(), "taken once");
    assert_eq!(tab.n_ticks, 8000);
    assert!(
        tab.title.contains("429 ms") && tab.title.contains("437 ms"),
        "{}",
        tab.title
    );
    assert!(matches!(tab.source, Source::Memory(_)));
    assert_eq!(state(&s), was, "the original and its tab stay");
    assert_eq!(s.selection, Some((SECOND - 1000, SECOND + 7000)));
    assert!(s.unsaved().is_none(), "nothing of the original became unsaved");
    // the new tab's session reads it as any recording
    let mut t = Session::new();
    t.open(tab);
    let t = ready(t);
    assert_eq!(items_on(&t, "TX").len(), 6);
    // where a tab is another core (the web): the same range as a file's bytes
    s.apply(Command::OpenRangeTab(RangeFrom::Ticks(FIRST - 1000, FIRST + 14_000)))
        .unwrap();
    let (name, bytes) = s.take_tab_bytes(Some("0".repeat(32))).unwrap().unwrap();
    assert!(name.ends_with(".wireskein") && name.contains("399 ms"), "{name}");
    assert_eq!(Document::from_bytes(&name, Arc::new(bytes), 0).unwrap().n_ticks, 15_000);
    assert_eq!(state(&s), was);
}

/// F. What is not needed thrown away: cut in place, brought back by an undo, its file never written over.
#[test]
fn f_cut_in_place_and_brought_back() {
    let mut s = taken();
    let was = state(&s);
    s.apply(Command::AddMarker {
        t: Some(SECOND + 100),
        name: Some("again".into()),
    })
    .unwrap();
    s.apply(Command::SelectRange {
        t0: SECOND - 1000,
        t1: SECOND + 7000,
    })
    .unwrap();
    let view = s.view().vp;
    // the capture is held in memory and the recording before stays in the journal: cut without a question
    by_id(&mut s, "range.crop");
    assert!(s.confirm().is_none());
    run_jobs(&mut s);
    let d = s.doc.as_ref().unwrap();
    assert_eq!(d.n_ticks, 8000);
    assert!(d.title.ends_with("[cut]"), "{}", d.title);
    assert!(
        matches!(d.source, Source::Memory(_)),
        "saved as a capture is: asked where"
    );
    assert!(s.unsaved().unwrap().capture);
    assert!(matches!(
        s.command_for("app.save"),
        Some(Command::Ui(UiAction::SaveRecording))
    ));
    assert_eq!(items_on(&s, "TX").len(), 6);
    assert_eq!(s.edits.undo.last().map(|e| e.what), Some("edit.what.cut"));
    // an edit on the cut, then both undone in turn: the recording before is back as it was looked at
    s.apply(Command::AddMarker {
        t: Some(10),
        name: Some("on the cut".into()),
    })
    .unwrap();
    s.apply(Command::Undo).unwrap();
    s.apply(Command::Undo).unwrap();
    run_jobs(&mut s);
    assert_eq!(state(&s), was);
    assert_eq!(s.selection, Some((SECOND - 1000, SECOND + 7000)));
    assert_eq!(s.view().vp, view);
    assert_eq!(s.doc.as_ref().unwrap().markers.len(), 1);
    assert_eq!(items_on(&s, "TX").len(), 19, "what was read of it is still there");
    // and the cut again
    s.apply(Command::Redo).unwrap();
    assert_eq!(s.doc.as_ref().unwrap().n_ticks, 8000);
    s.apply(Command::Undo).unwrap();
    assert_eq!(state(&s), was);
    // the other cuts are the same: before, after, what the view shows
    s.apply(Command::ClearRange).unwrap();
    s.apply(Command::SetCursor {
        which: wireskein_view::command::Cursor::A,
        t: FIRST - 1000,
    })
    .unwrap();
    by_id(&mut s, "range.delete_before");
    assert_eq!(s.doc.as_ref().unwrap().n_ticks, TICKS - (FIRST - 1000));
    s.apply(Command::SelectRange { t0: 0, t1: 50_000 }).unwrap();
    by_id(&mut s, "range.delete_after");
    assert_eq!(s.doc.as_ref().unwrap().n_ticks, 50_000);
    s.apply(Command::ShowRange {
        t0: 500.0,
        t1: 20_500.0,
    })
    .unwrap();
    by_id(&mut s, "range.crop_view");
    assert_eq!(s.doc.as_ref().unwrap().n_ticks, 20_000);
    for _ in 0..3 {
        s.apply(Command::Undo).unwrap();
    }
    assert_eq!(state(&s), was);
    // the edits from before the cuts are still to undo (the marker put at the start)
    s.apply(Command::Undo).unwrap();
    assert_eq!(s.doc.as_ref().unwrap().markers.len(), 0);
    s.apply(Command::Redo).unwrap();
    // another recording opened: the ones kept across cuts are let go with the journal's cuts
    by_id(&mut s, "range.delete_before");
    s.ask_unsaved = false;
    s.apply(Command::OpenSynth { changes: 100, lines: 2 }).unwrap();
    assert!(s.edits.undo.iter().all(|e| e.what != "edit.what.cut"));
}

/// A made-up recording (its lines made on the fly, none in memory): a range of it is a recording like any other
/// (opened in a tab, saved, cut to), its changes those the lines make there; a range of more changes than are held
/// in memory is refused in words before it is tried, and what offers it is not enabled.
#[test]
fn a_range_of_a_made_up_recording_is_cut_like_any_other() {
    use wireskein_view::fields::Act;
    use wireskein_view::ribbon::{Field, RibbonTab};
    let mut s = Session::new();
    s.ask_unsaved = false;
    s.apply(Command::Resize { width: 1000.0 }).unwrap();
    s.apply(Command::OpenSynth {
        changes: 20_000,
        lines: 3,
    })
    .unwrap();
    let mut s = ready(s);
    let n = s.doc.as_ref().unwrap().n_ticks;
    let (a, b) = (n / 4 + 3, n / 2);
    // what its lines make over the range, by the lines themselves
    let want: Vec<(u8, Vec<Tick>)> = s
        .doc
        .as_ref()
        .unwrap()
        .lines
        .iter()
        .map(|l| {
            let mut before = vec![];
            assert!(l.src.edges_in(0, a + 1, usize::MAX, &mut before));
            let mut e = vec![];
            assert!(l.src.edges_in(a + 1, b, usize::MAX, &mut e));
            ((before.len() & 1) as u8, e.iter().map(|t| t - a).collect())
        })
        .collect();
    assert!(want.iter().any(|(_, e)| e.len() > 100), "the range has changes");
    s.apply(Command::SelectRange { t0: a, t1: b }).unwrap();
    let item = |s: &Session, id: &str| {
        // (under "More" of the View tab's Range group: a choice greyed says why in the place of what it does)
        let m = s.field_model(Field::RangeMore, &s.field_cx(RibbonTab::View));
        let c = m
            .choices
            .iter()
            .find(|c| matches!(&c.act, Act::Id(x) if *x == id))
            .unwrap();
        (c.enabled, if c.enabled { String::new() } else { c.tip.clone() })
    };
    for id in ["export.range", "range.open_tab", "range.crop"] {
        assert_eq!(item(&s, id), (true, String::new()), "{id}");
    }
    // in a new tab: the bytes of a recording of the range
    assert_eq!(
        s.apply(Command::OpenRangeTab(RangeFrom::Auto)).unwrap(),
        Outcome::Ui(UiAction::OpenRangeTab)
    );
    let d = s.doc.as_ref().unwrap();
    let bytes = wireskein_view::export::range_bytes_own(d, a, b, Some("0".repeat(32))).unwrap();
    let cap = wireskein_io::read_bytes(&bytes).unwrap();
    assert_eq!(cap.parts[0].ticks, b - a);
    let got: Vec<(u8, Vec<Tick>)> = cap.parts[0]
        .lines
        .iter()
        .map(|l| (l.initial, l.edges.clone()))
        .collect();
    assert_eq!(got, want);
    // cut to it in place: a recording in memory, and back
    by_id(&mut s, "range.crop");
    let d = s.doc.as_ref().unwrap();
    assert!(matches!(d.source, Source::Memory(_)));
    assert_eq!((d.n_ticks, d.lines.len()), (b - a, 3));
    s.apply(Command::Undo).unwrap();
    assert!(matches!(s.doc.as_ref().unwrap().source, Source::Synth { .. }));
    // more changes than are held in memory: not offered, with the reason in words; asked for anyway, refused so
    s.apply(Command::OpenSynth {
        changes: 100_000_000,
        lines: 2,
    })
    .unwrap();
    let n = s.doc.as_ref().unwrap().n_ticks;
    s.apply(Command::SelectRange { t0: 0, t1: n }).unwrap();
    let why = s.cut_refused((0, n)).expect("refused");
    assert!(why.contains("too many changes"), "{why}");
    assert_eq!(item(&s, "export.range"), (false, why.clone()));
    assert_eq!(item(&s, "range.crop"), (false, why.clone()));
    assert_eq!(s.apply(Command::OpenRangeTab(RangeFrom::Selection)), Err(why.clone()));
    assert_eq!(s.apply(Command::CropToRange), Err(why));
    // a short range of it: offered
    s.apply(Command::SelectRange { t0: 0, t1: n / 1000 }).unwrap();
    assert_eq!(item(&s, "export.range"), (true, String::new()));
}

/// F, of a file: its markers not yet written back are asked about before the cut; the file is not touched.
#[test]
fn f_a_files_unsaved_markers_asked_about_before_a_cut() {
    use wireskein_view::session::Answer;
    let dir = temp("f");
    let path = dir.join("long.wireskein");
    std::fs::write(&path, file_bytes()).unwrap();
    let before = std::fs::read(&path).unwrap();
    let mut s = Session::new();
    s.apply(Command::OpenPath {
        path: path.to_string_lossy().into(),
        part: 0,
    })
    .unwrap();
    let mut s = ready(s);
    s.apply(Command::SelectRange {
        t0: FIRST - 1000,
        t1: SECOND + 7000,
    })
    .unwrap();
    // nothing unsaved: cut at once, the file as it was
    s.apply(Command::CropToRange).unwrap();
    assert!(s.confirm().is_none());
    assert_eq!(s.doc.as_ref().unwrap().n_ticks, 38_000);
    assert_eq!(std::fs::read(&path).unwrap(), before, "the file is never made smaller");
    s.apply(Command::Undo).unwrap();
    assert_eq!(s.doc.as_ref().unwrap().n_ticks, TICKS);
    assert!(matches!(s.doc.as_ref().unwrap().source, Source::Path(_)));
    // a marker not written back: asked first, cancelled leaves everything
    s.apply(Command::AddMarker {
        t: Some(10),
        name: Some("outside".into()),
    })
    .unwrap();
    s.apply(Command::CropToRange).unwrap();
    assert!(s.confirm().is_some());
    s.apply(Command::Unsaved(Answer::Cancel)).unwrap();
    assert_eq!(s.doc.as_ref().unwrap().n_ticks, TICKS);
    s.apply(Command::CropToRange).unwrap();
    s.apply(Command::Unsaved(Answer::Save { path: None })).unwrap();
    assert_eq!(s.doc.as_ref().unwrap().n_ticks, 38_000);
    assert_eq!(wireskein_io::markers::markers(&path).unwrap().len(), 1);
    assert_eq!(wireskein_io::read(&path).unwrap().parts[0].ticks, TICKS);
    let _ = std::fs::remove_dir_all(&dir);
}

/// G. A long recording split into its scenes: a file a marker, named after it, nothing written over.
#[test]
fn g_a_file_per_marker() {
    let dir = temp("g");
    let mut s = opened();
    let was = state(&s);
    assert!(s.marker_files().is_empty());
    for (t, name) in [(FIRST - 1000, "hello"), (SECOND - 1000, "a/b")] {
        s.apply(Command::AddMarker {
            t: Some(t),
            name: Some(name.into()),
        })
        .unwrap();
    }
    s.apply(Command::AddSpanMarker {
        t0: SECOND,
        t1: SECOND + 3000,
        name: Some("hello".into()),
    })
    .unwrap();
    let files = s.marker_files();
    let names: Vec<&str> = files.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        names,
        ["long-hello.wireskein", "long-a_b.wireskein", "long-hello-2.wireskein"]
    );
    assert_eq!(files[0].1, (FIRST - 1000, SECOND - 1000));
    assert_eq!(files[1].1, (SECOND - 1000, SECOND));
    assert_eq!(files[2].1, (SECOND, SECOND + 3000));
    assert_eq!(
        by_id(&mut s, "export.by_markers"),
        Outcome::Ui(UiAction::ExportByMarkers)
    );
    s.apply(Command::ExportMarkerRanges {
        dir: dir.to_string_lossy().into(),
    })
    .unwrap();
    assert_eq!(state(&s), was);
    let d = Document::open_path(&dir.join("long-hello.wireskein"), 0).unwrap();
    assert_eq!(d.n_ticks, 30_000);
    assert_eq!(
        Document::open_path(&dir.join("long-hello-2.wireskein"), 0)
            .unwrap()
            .n_ticks,
        3000
    );
    // again into the same folder: refused before anything is written over
    let e = s
        .apply(Command::ExportMarkerRanges {
            dir: dir.to_string_lossy().into(),
        })
        .unwrap_err();
    assert!(e.contains("long-hello.wireskein"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// What is narrowed keeps what is done within it inside: the selection, a marker out of it, a range analyzed.
#[test]
fn narrowed_keeps_inside() {
    let mut s = opened();
    s.apply(Command::AddMarker {
        t: Some(10),
        name: Some("early".into()),
    })
    .unwrap();
    s.apply(Command::AnalyzeRange {
        range: Some((FIRST - 1000, FIRST + 14_000)),
    })
    .unwrap();
    s.apply(Command::Narrow(RangeFrom::Ticks(SECOND - 1000, SECOND + 7000)))
        .unwrap();
    run_jobs(&mut s);
    let d = s.doc.as_ref().unwrap();
    assert_eq!(
        d.analysis_range, None,
        "a range analyzed alone out of the range shown is let go"
    );
    assert_eq!(items_on(&s, "TX").len(), 6);
    // a selection is cut to the range; a marker out of it is listed as outside, not gone to, not drawn
    s.apply(Command::SelectRange { t0: 0, t1: TICKS }).unwrap();
    assert_eq!(s.selection, Some((SECOND - 1000, SECOND + 7000)));
    let rows = s.marker_rows();
    assert!(rows[0].outside);
    assert!(s.apply(Command::JumpMarker(rows[0].id)).is_err());
    assert_eq!(marker_marks(&s), 0);
    assert!(s.apply(Command::Narrow(RangeFrom::Ticks(5, 5))).is_err());
    // both ranges kept in the file: the one analyzed alone first, then the one shown
    s.apply(Command::AnalyzeRange {
        range: Some((SECOND, SECOND + 3000)),
    })
    .unwrap();
    let ranges = s.doc.as_ref().unwrap().view_analysis.clone().unwrap();
    assert_eq!(
        ranges,
        serde_json::json!([
            {"part": 0, "t": SECOND, "end": SECOND + 3000},
            {"part": 0, "t": SECOND - 1000, "end": SECOND + 7000, "shown": true}
        ])
    );
    assert!(note(&s, NoteKind::Shown).is_some() && note(&s, NoteKind::Analyzed).is_some());
}

/// A range asked for while the whole recording is still being read: the range's reading is what is shown, whichever
/// ends last (the whole recording's took its place when it ended after it).
#[test]
fn a_reading_asked_for_takes_the_place_of_the_one_before() {
    let mut s = Session::new();
    s.open(Document::from_bytes("long.wireskein", Arc::new(file_bytes()), 0).unwrap());
    s.apply(Command::Resize { width: 1000.0 }).unwrap();
    // the whole recording's on a thread of the frontend's, the summaries done
    let mut whole = None;
    while let Some(mut j) = s.take_job() {
        if j.kind == JobKind::Analysis {
            whole = Some(j);
        } else {
            j.run();
            s.finish_job(j);
        }
    }
    let mut whole = whole.expect("the recording opened is read");
    s.apply(Command::Narrow(RangeFrom::Ticks(SECOND - 1000, SECOND + 7000)))
        .unwrap();
    assert!(whole.ctl.is_cancelled(), "not read on for nothing");
    let readings = |s: &Session| s.jobs().iter().filter(|j| j.kind == JobKind::Analysis).count();
    assert_eq!(readings(&s), 1, "one reading listed");
    run_jobs(&mut s);
    assert_eq!(items_on(&s, "TX").len(), 6);
    whole.run();
    s.finish_job(whole);
    assert_eq!(items_on(&s, "TX").len(), 6);
    assert!(!s.analysing());
    // both still queued: one is left
    s.apply(Command::ShowWhole).unwrap();
    s.apply(Command::Narrow(RangeFrom::Ticks(SECOND - 1000, SECOND + 7000)))
        .unwrap();
    run_jobs(&mut s);
    assert_eq!(items_on(&s, "TX").len(), 6);
}

/// The same with a second bus on a line of its own, "A", that speaks first and stops: TX is the second bus of the
/// whole, the first of a range A is silent in.
fn two_buses() -> Document {
    let mut cap = capture();
    let early: Vec<(Tick, &[u8])> = vec![(100_000, b"Early bird\n"), (130_000, b"Sleeps now\n")];
    cap.parts[0].lines.insert(0, uart("A", &early));
    Document::from_capture(cap.clone(), "two", Source::Memory(Arc::new(cap)), 0, &[], &[]).unwrap()
}

/// A file says which bus each one measured is, not its place alone: written while a range is narrowed to, where TX is
/// the first bus or not there, it is TX that is measured when the whole is opened again.
#[test]
fn a_file_says_which_bus_is_measured() {
    use wireskein_view::busval::BusSource;
    use wireskein_view::stats::MeasureCmd;
    let open = |setup: Option<serde_json::Value>| {
        let mut d = two_buses();
        d.view_measures = setup;
        let mut s = Session::new();
        s.open(d);
        ready(s)
    };
    let of = |s: &Session| match &s.measures.setup.buses[0] {
        BusSource::Words { claim, .. } => *claim,
        b => panic!("{b:?}"),
    };
    let mut s = open(None);
    let source = (s.bus_sources().into_iter().map(|(b, _)| b))
        .find(|b| matches!(b, BusSource::Words { claim: 1, .. }))
        .unwrap();
    s.apply(Command::Measure(MeasureCmd::Bus { source, on: true })).unwrap();
    let label = s.measured_buses();
    assert!(label[0].contains("TX"), "{label:?}");
    for (from, to, at) in [(95_000, 150_000, 1), (FIRST - 5000, SECOND + 10_000, 0)] {
        s.apply(Command::Narrow(RangeFrom::Ticks(from, to))).unwrap();
        run_jobs(&mut s);
        let kept = s.doc.as_ref().unwrap().view_measures.clone().unwrap();
        assert_eq!(
            kept["claims"],
            serde_json::json!([{"claim": at, "protocol": "uart", "lines": ["TX"]}])
        );
        assert_eq!(kept["buses"][0]["Words"]["claim"], at);
        let again = open(Some(kept));
        assert_eq!((of(&again), again.measured_buses()), (1, label.clone()));
        assert!(again.measures.setup.claims.is_empty());
    }
    // one written before files said it: by its place in the reading
    let mut kept = s.doc.as_ref().unwrap().view_measures.clone().unwrap();
    kept.as_object_mut().unwrap().remove("claims");
    assert_eq!(of(&open(Some(kept))), 0);
}

/// What names a bus by its place in the reading goes with the bus into the next: the list, the terminal, the bus
/// measured, the one chosen, those hidden. A range the first bus is silent in makes the second one the first.
#[test]
fn a_bus_is_the_same_bus_in_the_next_reading() {
    use wireskein_view::busval::BusSource;
    use wireskein_view::detail::Subject;
    use wireskein_view::list::ListId;
    use wireskein_view::stats::MeasureCmd;
    use wireskein_view::terminal::TermSource;
    let mut s = Session::new();
    s.open(two_buses());
    let mut s = ready(s);
    let place = |s: &Session, line: &str| {
        let c = &s.analysis().unwrap().claims;
        c.iter().position(|c| c.roles.iter().any(|(_, l)| l == line))
    };
    let list = ListId(1);
    let bus = |s: &Session| {
        let a = s.analysis().unwrap();
        a.claims.get(s.list(list).unwrap().claim).map(|c| c.roles[0].1.clone())
    };
    let (a, tx) = (place(&s, "A").unwrap(), place(&s, "TX").unwrap());
    assert_eq!((a, tx), (0, 1), "two buses");
    let words = (s.bus_sources().into_iter().map(|(b, _)| b))
        .find(|b| matches!(b, BusSource::Words { claim, .. } if *claim == tx))
        .unwrap();
    let of = |s: &Session| match &s.measures.setup.buses[0] {
        BusSource::Words { claim, .. } => *claim,
        b => panic!("{b:?}"),
    };
    s.apply(Command::ListShow {
        list,
        claim: tx,
        layer: 0,
    })
    .unwrap();
    s.apply(Command::HideClaim { claim: a, hidden: true }).unwrap();
    s.apply(Command::AddTerminal {
        source: Some(TermSource::Claim(tx)),
    })
    .unwrap();
    s.apply(Command::Measure(MeasureCmd::Bus {
        source: words,
        on: true,
    }))
    .unwrap();
    let label = s.measured_buses();

    // where only TX speaks
    s.apply(Command::Narrow(RangeFrom::Ticks(FIRST - 5000, SECOND + 10_000)))
        .unwrap();
    run_jobs(&mut s);
    assert_eq!((place(&s, "A"), place(&s, "TX")), (None, Some(0)));
    assert_eq!(bus(&s).as_deref(), Some("TX"));
    assert!(!s.layout.hidden_claims.contains(&0), "A was hidden, not TX");
    assert_eq!(s.terminals[0].source, Some(TermSource::Claim(0)));
    assert_eq!((of(&s), s.measured_buses()), (0, label.clone()));

    // where only A does: the list shows it meanwhile, and nothing else is taken for TX
    s.apply(Command::Narrow(RangeFrom::Ticks(95_000, 150_000))).unwrap();
    run_jobs(&mut s);
    assert_eq!((place(&s, "A"), place(&s, "TX")), (Some(0), None));
    assert_eq!(bus(&s).as_deref(), Some("A"));
    assert!(s.layout.hidden_claims.contains(&0), "A is hidden here too");
    assert_ne!(s.terminals[0].source, Some(TermSource::Claim(0)));
    assert_ne!(of(&s), 0);
    assert!(s.measured_buses()[0].contains("TX"), "{:?}", s.measured_buses());

    // and all of it again
    s.apply(Command::ShowWhole).unwrap();
    run_jobs(&mut s);
    assert_eq!((place(&s, "A"), place(&s, "TX")), (Some(0), Some(1)));
    assert_eq!(bus(&s).as_deref(), Some("TX"));
    assert_eq!(s.layout.hidden_claims, [0]);
    assert_eq!(s.terminals[0].source, Some(TermSource::Claim(1)));
    assert_eq!((of(&s), s.measured_buses()), (1, label));

    // a layout kept says which bus is hidden, not its place alone; one written before did
    let kept = serde_json::to_value(&s.layout).unwrap();
    assert_eq!(
        kept["hidden_buses"],
        serde_json::json!([{"protocol": "uart", "lines": ["A"]}])
    );
    let mut wrong = s.layout.clone();
    wrong.hidden_claims = vec![1];
    s.apply(Command::SetLayout(wrong.clone())).unwrap();
    assert_eq!(s.layout.hidden_claims, [0]);
    wrong.hidden_buses.clear();
    s.apply(Command::SetLayout(wrong)).unwrap();
    assert_eq!(
        (s.layout.hidden_claims.len(), s.layout.hidden_buses[0].lines[0].as_str()),
        (1, "TX")
    );
    // shown again, one of two and then the last: shown in the next reading too
    s.apply(Command::HideClaim { claim: 0, hidden: true }).unwrap();
    assert_eq!(s.layout.hidden_claims, [0, 1]);
    for (claim, left) in [(1, vec![0]), (0, vec![])] {
        s.apply(Command::HideClaim { claim, hidden: false }).unwrap();
        assert_eq!(s.layout.hidden_claims, left);
        assert_eq!(s.layout.hidden_buses.len(), left.len());
    }
    s.apply(Command::Analyze {
        hints: serde_json::json!({}),
    })
    .unwrap();
    run_jobs(&mut s);
    assert!(s.layout.hidden_claims.is_empty());

    // the bus chosen (its card) too
    s.apply(Command::Choose(Subject::Bus(1))).unwrap();
    s.apply(Command::Narrow(RangeFrom::Ticks(FIRST - 5000, SECOND + 10_000)))
        .unwrap();
    run_jobs(&mut s);
    assert_eq!(s.subject(), Subject::Bus(0));
}

/// An edit of the lines undone takes back that edit alone: the radix, the buses and their rows hidden since stay.
#[test]
fn undo_leaves_what_was_chosen_of_the_view() {
    use wireskein_view::layout::Radix;
    let mut s = taken();
    s.apply(Command::RenameChannel {
        key: "TX".into(),
        name: Some("console".into()),
    })
    .unwrap();
    s.apply(Command::SetRadix(Radix::Dec)).unwrap();
    s.apply(Command::HideClaim { claim: 0, hidden: true }).unwrap();
    let label = |s: &Session| s.layout.style("TX").unwrap().label.clone();
    assert_eq!(label(&s).as_deref(), Some("console"));
    for (cmd, want) in [(Command::Undo, None), (Command::Redo, Some("console"))] {
        s.apply(cmd).unwrap();
        assert_eq!(label(&s).as_deref(), want);
        assert_eq!(s.layout.radix, Radix::Dec);
        assert_eq!(s.layout.hidden_claims, [0]);
    }
}
