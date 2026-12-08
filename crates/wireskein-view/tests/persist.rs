//! The persistence panel (`Command::Persist`, `Session::persist_view`): an analog line's periods drawn over each
//! other, each rising crossing at the middle. All through `apply`, on a made-up recording of a square wave of 1 V at
//! 1 kHz, a sample every 10 ticks of 1 MHz (100 a period, rising at 50, 150, ...), with one glitch to the middle in
//! the low half of one period (the truth: every sweep on the same cells but the glitch's, which two sweeps hold).

use std::sync::Arc;
use wireskein_view::analog::AnalogLine;
use wireskein_view::command::{Command, UiAction};
use wireskein_view::document::{Document, Source};
use wireskein_view::persist::{COLS, PersistCmd, ROWS};
use wireskein_view::stats::Scope;
use wireskein_view::{Session, Tick};

const TICKS: Tick = 40_960;
/// the glitch's sample: 25 samples after the fall at 700, 25 before the rise at 750
const GLITCH: usize = 725;

fn doc() -> Document {
    let part = wireskein_io::Part {
        part: 0,
        parts: None,
        ticks: TICKS,
        tick0: Some(0),
        meta: Default::default(),
        lines: vec![],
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
    let mut d = Document::from_capture(cap.clone(), "test", Source::Memory(Arc::new(cap)), 0, &[], &[]).unwrap();
    let sq: Vec<f32> = (0..(TICKS / 10) as usize)
        .map(|k| {
            if k == GLITCH {
                0.5
            } else if k % 100 >= 50 {
                1.0
            } else {
                0.0
            }
        })
        .collect();
    d.analog.push(AnalogLine::new("Q", "V", 0.0, 10.0, sq));
    d.analog
        .push(AnalogLine::new("K", "V", 0.0, 10.0, vec![0.25; (TICKS / 10) as usize]));
    d
}

fn open() -> Session {
    let mut s = Session::new();
    s.open(doc());
    s.apply(Command::Resize { width: 1000.0 }).unwrap();
    s.apply(Command::Fit).unwrap();
    s
}

#[test]
fn a_square_wave_s_periods_over_each_other_its_glitch_faint() {
    let mut s = open();
    assert_eq!(s.command_for("persist.show"), Some(Command::Ui(UiAction::ShowPersist)));
    // the first analog line over the view (nothing selected): 4096 samples, rising at 50 .. 4050 (41 crossings);
    // two periods a sweep, so the first and last (half a sweep, 100 samples, from either end) left out
    let v = s.persist_view().unwrap();
    assert_eq!((v.line.as_str(), v.crossings, v.sweeps, v.step), ("Q", 41, 39, 1));
    assert_eq!(
        (v.period, v.span, v.lo, v.hi, v.truncated),
        (1000.0, 2000.0, 0.0, 1.0, false)
    );
    assert_eq!(v.period_text(1e6), wireskein_view::time::fmt_time(1e-3));
    assert_eq!(v.range_text(), "Q: 0.0000 V … 1.0000 V");
    assert_eq!(
        v.ends_texts(1e6),
        [-1e-3, 0.0, 1e-3].map(wireskein_view::time::fmt_time)
    );
    // the middle row: the edges (every sweep, each in a column or two) and the glitch's way up and down (the two
    // sweeps around it, the crossings at 650 and 750, each in its own columns: once each)
    let mid: Vec<u32> = v.hits[(ROWS / 2) * COLS..(ROWS / 2 + 1) * COLS].to_vec();
    let edges = mid.iter().filter(|&&c| c == 39).count();
    let glitch = mid.iter().filter(|&&c| c > 0 && c < 39).count();
    assert!((4..=8).contains(&edges) && (2..=8).contains(&glitch), "{mid:?}");
    assert!(mid.iter().all(|&c| c <= 2 || c == 39), "{mid:?}");
    // shown faint, but shown; the edges' bright
    let shades = v.shades();
    let row = &shades[(ROWS / 2) * COLS..(ROWS / 2 + 1) * COLS];
    let faint = mid.iter().position(|&c| c > 0 && c < 39).unwrap();
    let bright = mid.iter().position(|&c| c == 39).unwrap();
    assert!(
        row[faint] >= 24 && row[faint] < row[bright],
        "{} {}",
        row[faint],
        row[bright]
    );
    assert_eq!(shades.iter().copied().max(), Some(255));
    // kept until what it is made from changes
    assert!(Arc::ptr_eq(&v, &s.persist_view().unwrap()));
    // three periods a sweep: a wider sweep, fewer of them in the range
    s.apply(Command::Persist(PersistCmd::Periods(3))).unwrap();
    let v = s.persist_view().unwrap();
    assert_eq!((v.span, v.sweeps), (3000.0, 38));
    assert!(s.apply(Command::Persist(PersistCmd::Periods(0))).is_err());
    assert!(s.apply(Command::Persist(PersistCmd::Periods(17))).is_err());
    s.apply(Command::Persist(PersistCmd::Periods(2))).unwrap();
    // a selection of 10 ms around the middle: 10 crossings, 8 whole sweeps
    s.apply(Command::SelectRange { t0: 15_000, t1: 25_000 }).unwrap();
    let v = s.persist_view().unwrap();
    assert_eq!((v.crossings, v.sweeps), (10, 8));
    // the whole part, the selection kept
    s.apply(Command::Persist(PersistCmd::Scope(Scope::Whole))).unwrap();
    assert_eq!(s.persist_view().unwrap().crossings, 41);
}

#[test]
fn a_line_with_no_swing_or_none_chosen_that_is_gone() {
    let mut s = open();
    // a flat line: no crossing, nothing to draw
    s.apply(Command::Persist(PersistCmd::Line(Some("K".into())))).unwrap();
    assert_eq!(s.persist_line().map(|a| a.name.as_str()), Some("K"));
    assert!(s.persist_view().is_none());
    // a line that is not there: refused, the choice kept
    assert!(
        s.apply(Command::Persist(PersistCmd::Line(Some("nope".into()))))
            .is_err()
    );
    assert_eq!(s.persist_line().map(|a| a.name.as_str()), Some("K"));
    // none chosen: the first
    s.apply(Command::Persist(PersistCmd::Line(None))).unwrap();
    assert_eq!(s.persist_view().unwrap().line, "Q");
}
