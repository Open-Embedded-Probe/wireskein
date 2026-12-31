//! A capture drawn as it comes, through commands and the session's pump, against the demo device (never an OEP
//! probe): the growing recording open from the start, its changes those of the capture's recording that replaces
//! it; the view following its end until moved; a capture that fails keeping what it drew, or, with nothing drawn,
//! giving the recording before back. And a recording not saved asked about before it is let go.

use std::sync::Arc;
use wireskein_capture::live::{Changes, Live, LiveLine, LiveSpan};
use wireskein_view::capture::{CaptureCmd as K, CaptureMode, Length, RunState};
use wireskein_view::command::Command;
use wireskein_view::digital::EdgeSource;
use wireskein_view::document::Source;

use wireskein_view::{Session, Tick};

fn session() -> Session {
    let mut s = Session::new();
    s.set_capture_registry(wireskein_capture::Registry::new().with(Box::new(wireskein_capture::demo::Demo)));
    s
}

fn cap(s: &mut Session, c: K) -> Result<(), String> {
    s.apply(Command::Capture(c)).map(|_| ())
}

/// The demo device at `source` opened, lines `ids` on (named as their ids).
fn open(s: &mut Session, source: &str, ids: &[&str]) {
    cap(s, K::OpenDevice(source.into())).unwrap();
    s.step_capture_tasks();
    assert!(s.capture.open_error.is_none(), "{:?}", s.capture.open_error);
    cap(s, K::AllLines(false)).unwrap();
    for id in ids {
        cap(
            s,
            K::SetLine {
                id: (*id).into(),
                on: true,
            },
        )
        .unwrap();
    }
}

/// Every change of a line in [a, b) (None: not all of them are there one by one).
fn changes_in(src: &dyn EdgeSource, a: Tick, b: Tick) -> Option<Vec<Tick>> {
    let mut v = vec![];
    src.edges_in(a, b, usize::MAX, &mut v).then_some(v)
}

#[test]
fn a_capture_drawn_as_it_comes_then_replaced_by_its_recording() {
    // a stream at its real pace (100 kHz, 0.8 s) of D3 and D6, whose changes are few (told one by one); then the
    // same with chunk 5 dropped and the stream going on: two parts on the growing timeline, nothing told between
    for drop in [false, true] {
        let mut s = session();
        let src = if drop {
            "demo:?lines=8&chunk=2048&drop=5"
        } else {
            "demo:?lines=8&chunk=2048"
        };
        open(&mut s, src, &["D3", "D6"]);
        cap(&mut s, K::SetMode(CaptureMode::Stream)).unwrap();
        cap(&mut s, K::SetRate(100_000)).unwrap();
        cap(&mut s, K::SetLength(Length::Seconds(0.8))).unwrap();
        cap(&mut s, K::SetOnLoss { stop: false }).unwrap();
        cap(&mut s, K::Start).unwrap();
        // the growing recording is open at once, as long as the stream is asked to be
        let d = s.doc.as_ref().unwrap();
        assert!(matches!(d.source, Source::Live { .. }));
        assert_eq!(d.n_ticks, 80_000);
        assert_eq!(d.lines.len(), 2);
        assert!(
            s.unsaved().is_none(),
            "a growing capture is not a recording to save yet"
        );
        let srcs: Vec<Arc<dyn EdgeSource>> = d.lines.iter().map(|l| l.src.clone()).collect();
        // (a marker placed while it runs)
        s.apply(Command::AddMarker {
            t: Some(1234),
            name: Some("here".into()),
        })
        .unwrap();
        let mut t = s.take_capture_task().unwrap();
        let th = std::thread::spawn(move || {
            t.run();
            t
        });
        // drawn while it comes: it grows, a scene draws it
        let mut grew = false;
        let t0 = std::time::Instant::now();
        while !th.is_finished() && t0.elapsed().as_secs() < 20 {
            if s.pump_live() {
                let n = srcs[0].n_ticks();
                grew |= n > 0 && n < 80_000;
                let id = s.views[0].id;
                let sc = s.scene(id, 7.0).unwrap();
                assert_eq!(sc.lanes.len(), 2);
            }
            std::thread::sleep(std::time::Duration::from_millis(30));
        }
        let t = th.join().unwrap();
        s.pump_live();
        assert!(grew, "drop {drop}: drawn while it ran");
        assert_eq!(s.capture.progress().unwrap().live_missed, 0);
        let told = srcs[0].n_ticks();
        // replaced by the capture's recording: the changes as they were drawn
        assert!(s.finish_capture_task(t));
        let d = s.doc.as_ref().unwrap();
        assert!(!matches!(d.source, Source::Live { .. }));
        let marks: Vec<(&str, Tick)> = d.markers.iter().map(|m| (&m.name[..], m.t)).collect();
        assert_eq!((marks, d.markers.dirty), (vec![("here", 1234)], true));
        if !drop {
            assert_eq!(told, d.n_ticks);
            for (k, src) in srcs.iter().enumerate() {
                assert_eq!(
                    changes_in(src.as_ref(), 0, told).unwrap(),
                    d.io_lines[k].edges,
                    "line {k}"
                );
            }
            continue;
        }
        assert_eq!(d.losses.len(), 1);
        let n0 = d.n_ticks;
        for (k, src) in srcs.iter().enumerate() {
            assert_eq!(
                changes_in(src.as_ref(), 0, n0).unwrap(),
                d.io_lines[k].edges,
                "part 0 line {k}"
            );
        }
        // part 1, after the stretch lost
        s.apply(Command::OpenPart(1)).unwrap();
        let d = s.doc.as_ref().unwrap();
        let at = d.part_info().tick0.unwrap();
        assert!(at > n0);
        assert!(
            changes_in(srcs[0].as_ref(), n0, at).is_none(),
            "nothing told where it was lost"
        );
        assert_eq!(told, at + d.n_ticks);
        for (k, src) in srcs.iter().enumerate() {
            let mine: Vec<Tick> = changes_in(src.as_ref(), at, told)
                .unwrap()
                .iter()
                .map(|e| e - at)
                .collect();
            assert_eq!(mine, d.io_lines[k].edges, "part 1 line {k}");
        }
    }
}

fn live(first: u64, samples: u64, edges: &[u64]) -> Live {
    Live {
        run: 0,
        spans: vec![LiveSpan {
            part: 0,
            tick0: 0,
            first,
            samples,
            lines: vec![LiveLine {
                name: "D3".into(),
                before: 0,
                changes: Changes::Edges(edges.to_vec()),
            }],
        }],
        ..Default::default()
    }
}

/// A capture started but not run (its task left queued): what its watcher would hand over put on its queue here.
fn started(s: &mut Session) {
    open(s, "demo:?lines=8", &["D3"]);
    cap(s, K::SetLength(Length::Samples(10_000))).unwrap();
    cap(s, K::Start).unwrap();
    assert_eq!(s.capture.run.as_ref().unwrap().state, RunState::Queued);
}

fn push(s: &Session, l: Live) {
    s.capture.live.as_ref().unwrap().inbox.push(l);
}

#[test]
fn the_view_follows_the_end_until_moved_and_a_failure_keeps_what_was_drawn() {
    let mut s = session();
    s.apply(Command::OpenSynth {
        changes: 1000,
        lines: 2,
    })
    .unwrap();
    let before = s.doc.as_ref().unwrap().generation;
    started(&mut s);
    assert_eq!(s.doc.as_ref().unwrap().n_ticks, 10_000);
    let id = s.views[0].id;
    s.apply(Command::Resize { width: 1000.0 }).unwrap();
    assert!(!s.pump_live(), "nothing came");
    push(&s, live(0, 2000, &[8, 16, 1500]));
    assert!(s.pump_live());
    let src = s.doc.as_ref().unwrap().lines[0].src.clone();
    assert_eq!(src.n_ticks(), 2000);
    assert_eq!(changes_in(src.as_ref(), 0, 2000).unwrap(), [8, 16, 1500]);
    // zoomed in: the window keeps its width and follows the end
    s.apply(Command::ShowRange { t0: 0.0, t1: 1000.0 }).unwrap();
    push(&s, live(2000, 3000, &[4000]));
    s.pump_live();
    let v = s.view_by(id).unwrap().vp;
    assert!((v.t1() - 5000.0).abs() < 1.0, "{v:?}");
    // moved back by hand: it stays where it was put
    s.apply(Command::Pan { px: -300.0 }).unwrap();
    let kept = s.view_by(id).unwrap().vp;
    push(&s, live(5000, 1000, &[]));
    s.pump_live();
    assert!(!s.capture.live.as_ref().unwrap().follow);
    assert_eq!(s.view_by(id).unwrap().vp, kept);
    // asked to follow again
    s.apply(Command::Capture(K::FollowLive(true))).unwrap();
    push(&s, live(6000, 500, &[]));
    s.pump_live();
    assert!((s.view_by(id).unwrap().vp.t1() - 6500.0).abs() < 1.0);
    // stopped before its task ran: a failure, the growing recording kept as far as it came, marked failed
    cap(&mut s, K::Stop).unwrap();
    assert!(matches!(s.capture.run.as_ref().unwrap().state, RunState::Failed(_)));
    let d = s.doc.as_ref().unwrap();
    assert!(matches!(d.source, Source::Live { .. }));
    assert!(d.failed());
    assert!(d.title.contains("Failed"), "{}", d.title);
    assert!(s.capture.live.is_none());

    // with nothing drawn, the recording before comes back
    let mut s = session();
    s.apply(Command::OpenSynth {
        changes: 1000,
        lines: 2,
    })
    .unwrap();
    let synth = s.doc.as_ref().unwrap().title.clone();
    started(&mut s);
    assert_ne!(s.doc.as_ref().unwrap().generation, before);
    cap(&mut s, K::Stop).unwrap();
    assert_eq!(s.doc.as_ref().unwrap().title, synth);
}

/// (feature `native`: files)
#[cfg(feature = "native")]
#[test]
fn a_capture_not_saved_is_asked_about_before_it_goes() {
    use wireskein_view::session::{Answer, Then};
    let dir = std::env::temp_dir().join(format!("wsk-view-unsaved-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut s = session();
    // off: a capture in memory goes without a word
    assert!(s.ask_unsaved, "on by default");
    s.ask_unsaved = false;
    open(&mut s, "demo:?lines=8&pace=fast", &["D3"]);
    cap(&mut s, K::SetLength(Length::Samples(5000))).unwrap();
    cap(&mut s, K::Start).unwrap();
    s.step_capture_tasks();
    let u = s.unsaved().unwrap();
    assert!(u.capture && !u.markers);
    s.apply(Command::OpenSynth { changes: 100, lines: 1 }).unwrap();
    assert!(s.confirm().is_none());
    assert!(matches!(s.doc.as_ref().unwrap().source, Source::Synth { .. }));

    // on: asked, and the command waits for the answer
    s.ask_unsaved = true;
    cap(&mut s, K::Start).unwrap();
    s.step_capture_tasks();
    let taken = s.doc.as_ref().unwrap().generation;
    s.apply(Command::OpenSynth { changes: 100, lines: 1 }).unwrap();
    let c = s.confirm().unwrap().clone();
    assert!(c.unsaved.capture);
    assert_eq!(
        c.then,
        Then::Command(Box::new(Command::OpenSynth { changes: 100, lines: 1 }))
    );
    assert_eq!(s.doc.as_ref().unwrap().generation, taken, "nothing let go yet");
    // cancel: it stays
    s.apply(Command::Unsaved(Answer::Cancel)).unwrap();
    assert!(s.confirm().is_none());
    assert_eq!(s.doc.as_ref().unwrap().generation, taken);
    // a new capture asks too; discard: the capture starts
    cap(&mut s, K::Start).unwrap();
    assert!(s.confirm().is_some());
    assert!(!s.capture.capturing());
    s.apply(Command::Unsaved(Answer::Discard)).unwrap();
    assert!(s.capture.capturing());
    s.step_capture_tasks();
    // closing the app: save needs a file for a capture; saved, the app may close
    s.apply(Command::Quit).unwrap();
    assert!(!s.take_quit());
    assert_eq!(s.confirm().unwrap().then, Then::Quit);
    assert!(s.apply(Command::Unsaved(Answer::Save { path: None })).is_err());
    assert!(s.confirm().is_some(), "still asked");
    let out = dir.join("kept.wireskein");
    s.apply(Command::Unsaved(Answer::Save {
        path: Some(out.to_string_lossy().into()),
    }))
    .unwrap();
    assert!(out.exists() && s.take_quit());
    assert!(s.unsaved().is_none(), "kept in its file now");
    // markers changed in a file: asked on closing it; saved back
    s.apply(Command::AddMarker {
        t: Some(10),
        name: Some("m".into()),
    })
    .unwrap();
    let u = s.unsaved().unwrap();
    assert!(u.markers && !u.capture);
    s.apply(Command::Close).unwrap();
    assert!(s.doc.is_some() && s.confirm().is_some());
    s.apply(Command::Unsaved(Answer::Save { path: None })).unwrap();
    assert!(s.doc.is_none(), "closed once saved");
    let back = wireskein_view::Document::open_path(&out, 0).unwrap();
    assert_eq!(back.markers.len(), 1);
    // nothing unsaved: no question
    s.apply(Command::OpenPath {
        path: out.to_string_lossy().into(),
        part: 0,
    })
    .unwrap();
    s.apply(Command::Quit).unwrap();
    assert!(s.confirm().is_none() && s.take_quit());
    let _ = std::fs::remove_dir_all(&dir);
}

/// A WireSkein file's bytes (an I2C recording), as the web opens a file.
fn wireskein_bytes() -> Vec<u8> {
    let cap = wireskein_view::synth::i2c_capture(20, 1);
    let mut out = std::io::Cursor::new(vec![]);
    wireskein_io::write::write_wireskein_to(&mut out, &cap, &[]).unwrap();
    out.into_inner()
}

/// A capture started, then a file opened while it runs (`open_other`), then the capture run to its end and given
/// back: whether its recording was opened at once.
fn capture_ending_over(s: &mut Session, mark: bool) -> bool {
    open(s, "demo:?lines=8&pace=fast", &["D3"]);
    cap(s, K::SetLength(Length::Samples(5000))).unwrap();
    cap(s, K::Start).unwrap();
    assert!(matches!(s.doc.as_ref().unwrap().source, Source::Live { .. }));
    let mut t = s.take_capture_task().unwrap();
    // a growing capture is not asked about: the file opens over it
    s.apply(Command::OpenBytes {
        name: "other.wireskein".into(),
        bytes: wireskein_bytes(),
        part: 0,
    })
    .unwrap();
    assert!(s.confirm().is_none());
    assert_eq!(s.doc.as_ref().unwrap().title, "other.wireskein");
    if mark {
        s.apply(Command::AddMarker {
            t: Some(100),
            name: Some("mine".into()),
        })
        .unwrap();
        assert!(s.unsaved().unwrap().markers);
    }
    t.run();
    s.finish_capture_task(t)
}

#[test]
fn a_capture_ending_over_another_recording_asks_as_opening_would() {
    use wireskein_view::session::{Answer, Outcome, Then};
    // nothing unsaved in the recording open: the capture's recording replaces it (as opening another would)
    let mut s = session();
    assert!(capture_ending_over(&mut s, false));
    assert!(matches!(s.doc.as_ref().unwrap().source, Source::Memory(_)));
    assert!(s.confirm().is_none());

    // markers not saved: asked when the capture ends; no cancel (its recording has to go somewhere)
    let mut s = session();
    assert!(!capture_ending_over(&mut s, true));
    let c = s.confirm().unwrap().clone();
    assert_eq!(c.then, Then::OpenCaptured);
    assert!(c.unsaved.markers && !c.unsaved.capture && !c.can_cancel());
    assert_eq!(s.doc.as_ref().unwrap().title, "other.wireskein", "nothing let go yet");
    assert!(s.apply(Command::Unsaved(Answer::Cancel)).is_err());
    assert!(s.confirm().is_some(), "still asked");
    // nothing else lets the recording go meanwhile (the capture's recording waits)
    assert!(s.apply(Command::OpenSynth { changes: 100, lines: 1 }).is_err());
    assert!(s.apply(Command::Close).is_err());
    assert!(s.apply(Command::Capture(K::Start)).is_err());
    assert_eq!(s.doc.as_ref().unwrap().title, "other.wireskein");
    // save: the file with its marker given back to keep, then the capture's recording opened
    let out = s.apply(Command::Unsaved(Answer::Save { path: None })).unwrap();
    let Outcome::File { name, bytes, .. } = out else {
        panic!("a file to keep: {out:?}")
    };
    assert_eq!(name, "other.wireskein");
    let back = wireskein_view::Document::from_bytes(&name, bytes, 0).unwrap();
    assert_eq!(back.markers.len(), 1);
    assert!(s.confirm().is_none());
    let d = s.doc.as_ref().unwrap();
    assert!(matches!(d.source, Source::Memory(_)));
    assert_eq!(d.lines.len(), 1);
    assert!(s.unsaved().unwrap().capture, "the capture itself is still to save");

    // discard: the capture's recording opened, the markers gone
    let mut s = session();
    assert!(!capture_ending_over(&mut s, true));
    s.apply(Command::Unsaved(Answer::Discard)).unwrap();
    assert!(s.confirm().is_none());
    assert!(matches!(s.doc.as_ref().unwrap().source, Source::Memory(_)));
    // and then the next commands go as before
    s.apply(Command::Unsaved(Answer::Discard)).unwrap_err();
    s.apply(Command::OpenSynth { changes: 100, lines: 1 }).unwrap();
    assert!(s.confirm().is_some(), "the capture in memory asked about");
    s.apply(Command::Unsaved(Answer::Discard)).unwrap();
    assert!(matches!(s.doc.as_ref().unwrap().source, Source::Synth { .. }));

    // off: replaced without a word (as before)
    let mut s = session();
    s.ask_unsaved = false;
    assert!(capture_ending_over(&mut s, true));
    assert!(matches!(s.doc.as_ref().unwrap().source, Source::Memory(_)));
}
