//! Files read ahead of being opened (`ahead`): taken by the session as they were read, unless they changed since.
#![cfg(feature = "native")]
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};
use wireskein_view::Session;
use wireskein_view::ahead::{Ahead, Got, Opened, Reader};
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
