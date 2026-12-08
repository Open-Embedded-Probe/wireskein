//! The spectrum panel (`Command::Spectrum`, `Session::spectrum_view`): an analog line's amplitude spectrum over the
//! selection (the view's while none is selected), its window, the probe applied, a math line's, kept until what it
//! is made from changes. All through `apply`, on a made-up recording whose line is the sum of two sines (the truth:
//! their frequencies and amplitudes).

use std::sync::Arc;
use wireskein_view::analog::AnalogLine;
use wireskein_view::command::{Command, UiAction};
use wireskein_view::document::{Document, Source};
use wireskein_view::spectrum::{SpectrumCmd, Window};
use wireskein_view::stats::Scope;
use wireskein_view::{Session, Tick};

const TICKS: Tick = 40_960;

/// "S": 1 V at 1 kHz and 0.1 V at 12.5 kHz, a sample every 10 ticks of 1 MHz (100 kS/s: 4096 samples).
fn doc() -> Document {
    let tau = std::f64::consts::TAU;
    let v: Vec<f32> = (0..TICKS / 10)
        .map(|k| {
            let t = k as f64 / 100e3;
            ((tau * 1e3 * t).sin() + 0.1 * (tau * 12.5e3 * t).sin()) as f32
        })
        .collect();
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
    d.analog.push(AnalogLine::new("S", "V", 0.0, 10.0, v));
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
fn the_sines_found_at_their_frequencies() {
    let mut s = open();
    // the palette's command brings its panel forward
    assert_eq!(
        s.command_for("spectrum.show"),
        Some(Command::Ui(UiAction::ShowSpectrum))
    );
    // nothing selected: the view's (all of it), the first analog line, Hann
    let v = s.spectrum_view().expect("a spectrum");
    assert_eq!((v.line.as_str(), v.n, v.nfft, v.fs), ("S", 4096, 4096, 100e3));
    assert!((v.df - 100e3 / 4096.0).abs() < 1e-9);
    let (f, a) = v.peak.unwrap();
    assert!((f - 1e3).abs() <= v.df, "{f}");
    // 1 kHz falls between bins (24.4 Hz apart): the flat top reads its amplitude, the 12.5 kHz one too
    s.apply(Command::Spectrum(SpectrumCmd::Window(Window::FlatTop)))
        .unwrap();
    let ft = s.spectrum_view().unwrap();
    let at = |f: f64| {
        let k = (f / ft.df).round() as usize;
        ft.amp[k - 3..=k + 3].iter().copied().fold(0.0, f64::max)
    };
    assert!((at(1e3) - 1.0).abs() < 0.01, "{}", at(1e3));
    assert!((at(12.5e3) - 0.1).abs() < 0.001, "{}", at(12.5e3));
    assert!(ft.peak.unwrap().1 > a, "the Hann window reads less between bins");
    // the same asked again: the one kept
    assert!(Arc::ptr_eq(&ft, &s.spectrum_view().unwrap()));
    // a probe of 10: ten times
    s.apply(Command::SetAnalogProbe {
        key: "S".into(),
        probe: "10".into(),
    })
    .unwrap();
    let p = s.spectrum_view().unwrap();
    assert!(!Arc::ptr_eq(&ft, &p));
    assert!((p.peak.unwrap().1 - 10.0 * ft.peak.unwrap().1).abs() < 1e-6);
    // the selection: its samples only (a tenth)
    s.apply(Command::SelectRange { t0: 0, t1: 4096 }).unwrap();
    let sel = s.spectrum_view().unwrap();
    assert_eq!((sel.n, sel.nfft), (410, 512));
    // over the whole part whatever is selected
    s.apply(Command::Spectrum(SpectrumCmd::Scope(Scope::Whole))).unwrap();
    assert_eq!(s.spectrum_view().unwrap().n, 4096);
    // fewer than 2 samples: none
    s.apply(Command::Spectrum(SpectrumCmd::Scope(Scope::Selection)))
        .unwrap();
    s.apply(Command::SelectRange { t0: 100, t1: 105 }).unwrap();
    assert!(s.spectrum_view().is_none());
}

#[test]
fn a_math_lines_spectrum() {
    let mut s = open();
    s.apply(Command::SetMath {
        name: Some("H".into()),
        expr: "highpass(S, 5000)".into(),
    })
    .unwrap();
    assert!(
        s.apply(Command::Spectrum(SpectrumCmd::Line(Some("nope".into()))))
            .is_err()
    );
    s.apply(Command::Spectrum(SpectrumCmd::Line(Some("H".into())))).unwrap();
    s.apply(Command::Spectrum(SpectrumCmd::Window(Window::FlatTop)))
        .unwrap();
    let v = s.spectrum_view().unwrap();
    assert_eq!(v.line, "H");
    // the 1 kHz sine mostly gone (a first-order filter: about 1/5 left), most of the 12.5 kHz one kept
    let at = |f: f64| {
        let k = (f / v.df).round() as usize;
        v.amp[k - 3..=k + 3].iter().copied().fold(0.0, f64::max)
    };
    assert!(at(1e3) < 0.25, "{}", at(1e3));
    assert!(at(12.5e3) > 0.07, "{}", at(12.5e3));
    let (cols, range) = v.columns(64, true);
    assert_eq!(cols.len(), 64);
    assert!(range[1] > range[0]);
}
