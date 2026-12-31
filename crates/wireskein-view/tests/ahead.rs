//! Files read ahead of being opened (`ahead`): taken by the session as they were read, unless they changed since.
#![cfg(feature = "native")]
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use wireskein_view::Session;
use wireskein_view::ahead::{Ahead, Fetch, Got, Opened, Reader};
use wireskein_view::command::Command;
use wireskein_view::document::Document;

const ROWS: &str = "Time [s],A,B\n0,0,1\n0.001,1,1\n0.002,0,0\n";

fn folder(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("wireskein-view-ahead-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn file(dir: &Path, name: &str, text: &str) -> String {
    let p = dir.join(name);
    std::fs::write(&p, text).unwrap();
    p.to_string_lossy().into()
}

fn ahead(p: &str) -> Ahead {
    let path = PathBuf::from(p);
    let read = Document::open_path(&path, 0);
    Ahead { path, part: 0, read }
}

fn open(s: &mut Session, p: &str) -> Result<u64, String> {
    s.apply(Command::OpenPath {
        path: p.into(),
        part: 0,
    })?;
    Ok(s.doc.as_ref().unwrap().generation)
}

/// The next thing read, waited for.
fn next(r: &mut Reader) -> Got {
    let t = Instant::now();
    loop {
        if let Some(g) = r.pump() {
            return g;
        }
        assert!(t.elapsed() < Duration::from_secs(30), "nothing read");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// A long file read again, or opened to compare with, is read on a thread first; what was read is what is opened.
#[test]
fn a_long_file_is_read_before_the_command_that_reads_it() {
    let dir = folder("fetch");
    let head = "$timescale 1 us $end
$var wire 1 a A $end
$enddefinitions $end
";
    let long: String = (0..150_000)
        .map(|i| {
            format!(
                "#{}
{}a
",
                i * 10,
                i % 2
            )
        })
        .collect();
    let (long, short) = (
        file(&dir, "long.vcd", &format!("{head}{long}")),
        file(
            &dir,
            "short.vcd",
            &format!(
                "{head}#0
0a
#5
1a
#9
"
            ),
        ),
    );
    let mut s = Session::new();
    s.ask_unsaved = false;
    let first = open(&mut s, &long).unwrap();
    let beside = |p: &str| Command::OpenReference { path: p.into() };
    assert_eq!(s.reads_long(&Command::Reload), Some((PathBuf::from(&long), 0)));
    assert_eq!(s.reads_long(&beside(&long)), Some((PathBuf::from(&long), 0)));
    assert_eq!(
        (s.reads_long(&beside(&short)), s.reads_long(&Command::Fit)),
        (None, None)
    );
    let fetch = |cmd: Command| {
        let f = Fetch::start(cmd, PathBuf::from(&long), 0, Arc::new(|| {})).unwrap();
        let t = Instant::now();
        loop {
            if let Some(read) = f.pump() {
                return read;
            }
            assert!(t.elapsed() < Duration::from_secs(30), "nothing read");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let read = fetch(Command::Reload);
    let of = read[0].read.as_ref().unwrap().generation;
    s.read_ahead(read);
    s.apply(Command::Reload).unwrap();
    assert!(of != first && s.doc.as_ref().unwrap().generation == of);
    let read = fetch(beside(&long));
    s.read_ahead(read);
    s.apply(beside(&long)).unwrap();
    assert!(s.reference.is_some());
    // what is unsaved is asked about before the file is read
    s.apply(Command::AddMarker { t: Some(5), name: None }).unwrap();
    assert!(s.reads_long(&Command::Reload).is_some());
    s.ask_unsaved = true;
    assert_eq!(s.reads_long(&Command::Reload), None);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_recording_read_ahead_is_the_one_opened() {
    let dir = folder("one");
    let p = file(&dir, "a.vcd", "");
    std::fs::write(
        &p,
        "$timescale 1 us $end\n$var wire 1 a A $end\n$enddefinitions $end\n#0\n0a\n#5\n1a\n#9\n",
    )
    .unwrap();
    let mut s = Session::new();
    let a = ahead(&p);
    let read = a.read.as_ref().unwrap().generation;
    s.read_ahead(vec![a]);
    assert_eq!(open(&mut s, &p).unwrap(), read);
    // (taken once: opened again it is read again)
    assert_ne!(open(&mut s, &p).unwrap(), read);

    // changed since it was read: read again
    let a = ahead(&p);
    let read = a.read.as_ref().unwrap().generation;
    std::fs::write(
        &p,
        "$timescale 1 us $end\n$var wire 1 a A $end\n$var wire 1 b B $end\n$enddefinitions $end\n#0\n0a\n0b\n#50\n1a\n#90\n",
    )
    .unwrap();
    s.read_ahead(vec![a]);
    assert_ne!(open(&mut s, &p).unwrap(), read);
    assert_eq!(s.doc.as_ref().unwrap().lines.len(), 2);

    // one that cannot be read: said as when it is read while it is opened
    let bad = file(&dir, "notes.txt", "hello");
    let plain = open(&mut s, &bad).unwrap_err();
    s.read_ahead(vec![ahead(&bad)]);
    assert_eq!(open(&mut s, &bad).unwrap_err(), plain);
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn lots_are_read_in_turn_and_stopped() {
    let dir = folder("lots");
    let sr = file(&dir, "none.sr", "");
    let notes = file(&dir, "notes.txt", "hello");
    let one = file(&dir, "one.csv", ROWS);
    let mut r = Reader::new(Arc::new(|| {}));
    assert!(r.reading().is_none() && r.pump().is_none());
    r.ask(vec![one.clone(), notes.clone()], 0);
    r.ask(vec![sr.clone()], 3);
    assert_eq!(r.reading(), Some(&[one.clone(), notes.clone()][..]));
    let mut seen = vec![];
    let mut ends = 0;
    while ends < 2 {
        match next(&mut r) {
            Got::Read { what, read, part, .. } => {
                let Opened::Path(p) = what else { panic!("{what:?}") };
                assert_eq!((read.len(), read[0].path.as_path()), (1, Path::new(&p)));
                assert_eq!(read[0].part, part);
                seen.push((p, read[0].read.is_ok(), part, ends));
            }
            Got::End => ends += 1,
        }
    }
    assert_eq!(
        seen,
        [(one.clone(), true, 0, 0), (notes, false, 0, 0), (sr, false, 3, 1)]
    );
    assert!(r.reading().is_none());

    // a folder with a run is not read here: it is opened as it is
    let run = dir.join("run");
    std::fs::create_dir_all(&run).unwrap();
    r.ask(vec![run.to_string_lossy().into()], 0);
    let Got::Read { read, .. } = next(&mut r) else {
        panic!("no end yet")
    };
    assert!(read.is_empty() && matches!(next(&mut r), Got::End));

    // stopped: nothing of what was asked for comes, and what is asked for next does
    r.ask(vec![one.clone(), one.clone()], 0);
    r.ask(vec![one.clone()], 0);
    r.stop();
    assert!(r.reading().is_none() && r.pump().is_none());
    r.ask(vec![one.clone()], 0);
    assert!(matches!(next(&mut r), Got::Read { .. }) && matches!(next(&mut r), Got::End));
    std::fs::remove_dir_all(&dir).ok();
}

/// A capture held in memory: a line of `n` changes, a tick apart.
fn held(n: i64) -> Document {
    let line = wireskein_io::Line {
        name: "A".into(),
        initial: 0,
        edges: (1..=n).collect(),
        step: 1,
        phase: 0,
        reduction: None,
        acquisition: Default::default(),
    };
    let part = wireskein_io::Part {
        part: 0,
        parts: None,
        ticks: n + 10,
        tick0: Some(0),
        meta: Default::default(),
        lines: vec![line],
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
    let source = wireskein_view::document::Source::Memory(Arc::new(cap.clone()));
    Document::from_capture(cap, "held", source, 0, &[], &[]).unwrap()
}

fn save(s: &mut Session, to: &Path) -> Result<(), String> {
    use wireskein_view::capture::CaptureCmd;
    let path = to.to_string_lossy().into();
    s.apply(Command::Capture(CaptureCmd::Save { path })).map(|_| ())
}

fn names(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = std::fs::read_dir(dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into())
        .collect();
    v.sort();
    v
}

#[test]
fn a_long_capture_written_before_it_is_saved() {
    let dir = folder("save");
    let at = |n: &str| dir.join(n);
    let begin = |s: &Session, n: &str| s.save_ahead(&at(n).to_string_lossy());
    let changes = |n: &str| Document::open_path(&at(n), 0).unwrap().total_edges;
    let many = wireskein_view::ahead::MANY as i64;
    let mut s = Session::new();
    // a short one is saved at once
    s.open(held(10));
    assert!(begin(&s, "short.wireskein").is_none());

    // a marker placed while it is written goes with it
    s.open(held(many));
    let mut w = begin(&s, "a.wireskein").unwrap();
    s.apply(Command::AddMarker {
        t: Some(500),
        name: Some("mine".into()),
    })
    .unwrap();
    w.run();
    assert!(!at("a.wireskein").exists());
    s.written(Some(w));
    save(&mut s, &at("a.wireskein")).unwrap();
    assert!(s.unsaved().is_none());
    assert_eq!(names(&dir), ["a.wireskein"]);
    assert_eq!(changes("a.wireskein"), many as u64);
    assert_eq!(wireskein_io::markers::markers(&at("a.wireskein")).unwrap().len(), 1);
    // (saved: the next save goes into the file)
    assert!(begin(&s, "b.wireskein").is_none());

    // what was written of another recording, or for another place, is not what is saved
    s.open(held(many));
    let mut w = begin(&s, "c.wireskein").unwrap();
    w.run();
    s.open(held(many + 5));
    s.written(Some(w));
    save(&mut s, &at("c.wireskein")).unwrap();
    assert_eq!(changes("c.wireskein"), many as u64 + 5);
    s.open(held(many));
    let mut w = begin(&s, "d.vcd").unwrap();
    w.run();
    s.written(Some(w));
    save(&mut s, &at("e.vcd")).unwrap();
    assert_eq!(names(&dir), ["a.wireskein", "c.wireskein", "e.vcd"]);

    // one opened from a long file of another format; the file as it was
    let mut s = Session::new();
    open(&mut s, &at("e.vcd").to_string_lossy()).unwrap();
    s.apply(Command::AddNote { text: "mine".into() }).unwrap();
    let mut w = begin(&s, "e.wireskein").unwrap();
    w.run();
    s.written(Some(w));
    save(&mut s, &at("e.wireskein")).unwrap();
    assert_eq!(changes("e.wireskein"), changes("e.vcd"));
    assert_eq!(wireskein_io::attach::notes(&at("e.wireskein")).unwrap().len(), 1);

    // one that cannot be written: why, of the place asked for; let go, nothing is left
    s.open(held(many));
    let mut w = begin(&s, "none/a.wireskein").unwrap();
    w.run();
    s.written(Some(w));
    let why = save(&mut s, &at("none/a.wireskein")).unwrap_err();
    assert!(why.contains("a.wireskein") && !why.contains(".saving-"), "{why}");
    assert!(s.unsaved().unwrap().capture);
    let mut w = begin(&s, "f.wireskein").unwrap();
    w.run();
    drop(w);
    assert_eq!(names(&dir), ["a.wireskein", "c.wireskein", "e.vcd", "e.wireskein"]);
    std::fs::remove_dir_all(&dir).ok();
}
