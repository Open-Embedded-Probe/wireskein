//! The XY panel (`Command::Xy`, `Session::xy_view`): one analog line against another over the selection (the view's
//! while none is selected). All through `apply`, on a made-up recording of a sine and a cosine of 1 V at 1 kHz (the
//! truth: a circle of radius 1), the cosine at half the sine's rate.

use std::sync::Arc;
use wireskein_view::analog::AnalogLine;
use wireskein_view::command::{Command, UiAction};
use wireskein_view::document::{Document, Source};
use wireskein_view::stats::Scope;
use wireskein_view::xy::XyCmd;
use wireskein_view::{Session, Tick};

const TICKS: Tick = 40_960;

/// "S": sin at 1 kHz, a sample every 10 ticks of 1 MHz; "C": cos at 1 kHz, a sample every 20 ticks.
fn doc() -> Document {
    let tau = std::f64::consts::TAU;
    let line = |every: Tick, f: fn(f64) -> f64| -> Vec<f32> {
        (0..TICKS / every)
            .map(|k| f(tau * 1e3 * (k * every) as f64 / 1e6) as f32)
            .collect()
    };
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
    d.analog.push(AnalogLine::new("S", "V", 0.0, 10.0, line(10, f64::sin)));
    d.analog.push(AnalogLine::new("C", "V", 0.0, 20.0, line(20, f64::cos)));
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
fn a_sine_against_a_cosine_draws_a_circle() {
    let mut s = open();
    assert_eq!(s.command_for("xy.show"), Some(Command::Ui(UiAction::ShowXy)));
    // the first two analog lines, the view's samples (nothing selected): S's 4096
    let v = s.xy_view().unwrap();
    assert_eq!((v.x.as_str(), v.y.as_str(), v.n, v.step), ("S", "C", 4096, 1));
    // C's sample nearest each of S's times: at most 10 ticks (a hundredth of a period) apart
    assert!(v.points.len() >= 4094);
    assert!(
        v.points.iter().all(|&(x, y)| (x.hypot(y) - 1.0).abs() < 0.04),
        "not a circle"
    );
    assert!(v.x_range[0] < -0.99 && v.x_range[1] > 0.99 && v.y_range[0] < -0.99 && v.y_range[1] > 0.99);
    assert_eq!(v.range_texts()[0], "S: -1.0000 V … 1.0000 V");
    // kept until what it is made from changes
    assert!(Arc::ptr_eq(&v, &s.xy_view().unwrap()));
    // a selection of 1 ms: a full turn, 100 of S's samples
    s.apply(Command::SelectRange { t0: 10_000, t1: 11_000 }).unwrap();
    let v = s.xy_view().unwrap();
    assert_eq!(v.n, 100);
    // swapped: C against S
    s.apply(Command::Xy(XyCmd::Swap)).unwrap();
    let w = s.xy_view().unwrap();
    assert_eq!((w.x.as_str(), w.y.as_str(), w.n), ("C", "S", 50));
    // the whole part; a line it does not have refused; X and Y the same line: a diagonal
    s.apply(Command::Xy(XyCmd::Scope(Scope::Whole))).unwrap();
    assert_eq!(s.xy_view().unwrap().n, 2048);
    assert!(s.apply(Command::Xy(XyCmd::X(Some("nope".into())))).is_err());
    s.apply(Command::Xy(XyCmd::X(Some("S".into())))).unwrap();
    s.apply(Command::Xy(XyCmd::Y(Some("S".into())))).unwrap();
    let d = s.xy_view().unwrap();
    assert!(d.points.iter().all(|&(x, y)| x == y));
}

#[test]
fn cursors_on_the_circle_and_the_colours_by_time() {
    let mut s = open();
    let v = s.xy_view().unwrap();
    // a click at the circle's top (u 0.5, w 1): onto the point there, S about 0 and C 1
    s.apply(Command::Xy(XyCmd::CursorAt {
        which: 0,
        u: 0.5,
        w: 1.0,
    }))
    .unwrap();
    let [x, y] = s.xy.cursors[0].unwrap();
    assert!(v.points.contains(&(x, y)) && x.abs() < 0.05 && y > 0.99, "{x} {y}");
    // a click in the middle, far from every point: there, about (0, 0)
    s.apply(Command::Xy(XyCmd::CursorAt {
        which: 1,
        u: 0.5,
        w: 0.5,
    }))
    .unwrap();
    let [bx, by] = s.xy.cursors[1].unwrap();
    assert!(bx.abs() < 0.01 && by.abs() < 0.01, "{bx} {by}");
    let read = v.cursor_texts(&s.xy.cursors);
    assert_eq!(read.len(), 3);
    assert!(read[0].starts_with("A: S ") && read[1].starts_with("B: S ") && read[2].starts_with("ΔX "));
    // set by value; a third cursor and a place not a number refused
    s.apply(Command::Xy(XyCmd::Cursor {
        which: 1,
        at: Some([0.5, -0.5]),
    }))
    .unwrap();
    assert_eq!(s.xy.cursors[1], Some([0.5, -0.5]));
    assert!(s.apply(Command::Xy(XyCmd::Cursor { which: 2, at: None })).is_err());
    assert!(
        s.apply(Command::Xy(XyCmd::CursorAt {
            which: 0,
            u: f64::NAN,
            w: 0.0
        }))
        .is_err()
    );
    // swapped: the cursors turned over with the lines
    s.apply(Command::Xy(XyCmd::Swap)).unwrap();
    assert_eq!(s.xy.cursors[1], Some([-0.5, 0.5]));
    // another line: let go
    s.apply(Command::Xy(XyCmd::X(Some("S".into())))).unwrap();
    assert_eq!(s.xy.cursors, [None, None]);
    // the colours by time: the first point's time and the last's (the last of S's samples with one of C's nearest:
    // 40 940, C's last at 40 940)
    s.apply(Command::Xy(XyCmd::TimeColor(true))).unwrap();
    assert!(s.xy.time_color);
    s.apply(Command::Xy(XyCmd::X(None))).unwrap();
    s.apply(Command::Xy(XyCmd::Y(None))).unwrap();
    let v = s.xy_view().unwrap();
    assert_eq!(v.t_range, [0.0, 40_940.0]);
    assert_eq!(v.time_texts(1e6), [0.0, 40_940e-6].map(wireskein_view::time::fmt_time));
}

#[test]
fn one_analog_line_is_not_enough() {
    let mut d = doc();
    d.analog.truncate(1);
    let mut s = Session::new();
    s.open(d);
    s.apply(Command::Resize { width: 1000.0 }).unwrap();
    assert!(s.xy_view().is_none());
}
