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
fn one_analog_line_is_not_enough() {
    let mut d = doc();
    d.analog.truncate(1);
    let mut s = Session::new();
    s.open(d);
    s.apply(Command::Resize { width: 1000.0 }).unwrap();
    assert!(s.xy_view().is_none());
}
