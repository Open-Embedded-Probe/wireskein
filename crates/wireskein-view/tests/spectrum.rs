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
    // the line of the same name with another expression: its spectrum, not the one kept
    s.apply(Command::SetMath {
        name: Some("H".into()),
        expr: "lowpass(S, 5000)".into(),
    })
    .unwrap();
    let v = s.spectrum_view().unwrap();
    let k = (1e3 / v.df).round() as usize;
    let low = v.amp[k - 3..=k + 3].iter().copied().fold(0.0, f64::max);
    assert!(low > 0.5, "{low}");
}

#[test]
fn pieces_put_together_the_peak_between_bins_and_the_markers() {
    // a sine half-way between two bins (40.5): Hann reads it 15 % low on the bins; read between them, its frequency
    // within a twentieth of a bin and its amplitude within 4 % (the worst place for a parabola through Hann's logs)
    let tau = std::f64::consts::TAU;
    let f0 = 40.5 * 100e3 / 4096.0;
    let x: Vec<f64> = (0..4096).map(|k| (tau * f0 * k as f64 / 100e3).sin()).collect();
    let v = wireskein_view::spectrum::spectrum("x", "V", &x, 100e3, Window::Hann, false);
    let (f, a) = v.fine.unwrap();
    assert!((f - f0).abs() < v.df / 20.0, "{f}");
    assert!((a - 1.0).abs() < 0.04 && v.peak.unwrap().1 < 0.9, "{a} {:?}", v.peak);
    // the recording's 1 kHz (bin 40.96)
    let mut s = open();
    let v = s.spectrum_view().unwrap();
    let (f, a) = v.fine.unwrap();
    assert!((f - 1e3).abs() < v.df / 20.0 && (a - 1.0).abs() < 0.02, "{f} {a}");
    // 8 pieces of 512: their power's mean reads the sine as one transform does (a coarser bin), and each bin's
    // most is at least that
    s.apply(Command::Spectrum(SpectrumCmd::Segments(8))).unwrap();
    let m = s.spectrum_view().unwrap();
    assert_eq!((m.segments, m.n, m.nfft, m.max_hold), (8, 512, 512, false));
    assert!((m.fine.unwrap().0 - 1e3).abs() < m.df / 10.0);
    s.apply(Command::Spectrum(SpectrumCmd::MaxHold(true))).unwrap();
    let h = s.spectrum_view().unwrap();
    assert!(h.max_hold && h.amp.iter().zip(&m.amp).all(|(x, y)| *x >= *y - 1e-12));
    assert!(s.apply(Command::Spectrum(SpectrumCmd::Segments(0))).is_err());
    // the markers: one at the peak, one at 12.5 kHz; their levels and difference (dB)
    s.apply(Command::Spectrum(SpectrumCmd::Segments(1))).unwrap();
    s.apply(Command::Spectrum(SpectrumCmd::MaxHold(false))).unwrap();
    s.apply(Command::Spectrum(SpectrumCmd::Window(Window::FlatTop)))
        .unwrap();
    s.apply(Command::Spectrum(SpectrumCmd::MarkerAtPeak(0))).unwrap();
    s.apply(Command::Spectrum(SpectrumCmd::Marker {
        which: 1,
        freq: Some(12.5e3),
    }))
    .unwrap();
    let v = s.spectrum_view().unwrap();
    let r = v.markers(s.spectrum.markers, true);
    let (a, b, d) = (r.a.unwrap(), r.b.unwrap(), r.delta.unwrap());
    assert!((a.0 - 1e3).abs() <= v.df && a.1.abs() < 0.2, "{a:?}");
    assert!((b.0 - 12.5e3).abs() <= v.df / 2.0 && (b.1 + 20.0).abs() < 0.2, "{b:?}");
    assert!((d.0 - (b.0 - a.0)).abs() < 1e-9 && (d.1 + 20.0).abs() < 0.3, "{d:?}");
    assert!(v.delta_text(r.delta, true).starts_with("Δ "));
    s.apply(Command::Spectrum(SpectrumCmd::Marker { which: 1, freq: None }))
        .unwrap();
    assert!(
        s.spectrum_view()
            .unwrap()
            .markers(s.spectrum.markers, true)
            .delta
            .is_none()
    );
    assert!(
        s.apply(Command::Spectrum(SpectrumCmd::Marker {
            which: 2,
            freq: Some(1.0)
        }))
        .is_err()
    );
}

#[test]
fn overlapping_pieces_a_log_axis_and_the_phase() {
    let mut s = open();
    // 7 pieces overlapping by half: 1024 samples each, 512 apart (side by side: 585)
    s.apply(Command::Spectrum(SpectrumCmd::Segments(7))).unwrap();
    assert_eq!(s.spectrum_view().unwrap().n, 585);
    s.apply(Command::Spectrum(SpectrumCmd::Overlap(true))).unwrap();
    let v = s.spectrum_view().unwrap();
    assert_eq!((v.segments, v.n, v.nfft, v.overlap), (7, 1024, 1024, true));
    assert!((v.fine.unwrap().0 - 1e3).abs() < v.df / 10.0);
    // the logarithmic axis and the phase change only how it is drawn: the same spectrum kept
    s.apply(Command::Spectrum(SpectrumCmd::LogFreq(true))).unwrap();
    s.apply(Command::Spectrum(SpectrumCmd::Phase(true))).unwrap();
    assert!(s.spectrum.log_freq && s.spectrum.phase);
    assert!(Arc::ptr_eq(&v, &s.spectrum_view().unwrap()));
    // one transform of all 4096: the phase drawn at 1 kHz's bin, not at every bin; the log axis from the first bin
    s.apply(Command::Spectrum(SpectrumCmd::Overlap(false))).unwrap();
    s.apply(Command::Spectrum(SpectrumCmd::Segments(1))).unwrap();
    let v = s.spectrum_view().unwrap();
    let k = (1e3 / v.df).round() as usize;
    assert!(v.phase_deg(k).is_some());
    let ax = v.axis(true);
    assert!((ax.lo - v.df).abs() < 1e-9 && ax.hi == 50e3);
    let (cols, range) = v.plot(256, true, true, true);
    assert_eq!(range, [-180.0, 180.0]);
    assert!(cols.iter().any(|c| c.is_finite()) && cols.iter().any(|c| c.is_nan()));
}

#[test]
fn autoset_shows_five_periods_and_fits_the_analog_lines() {
    let mut s = open();
    // the whole part in view: 1 kHz is 1000 ticks a period
    let a = s.doc.as_ref().unwrap().analog[0].period_near(20_000.0).unwrap();
    assert!((a.1 - 1000.0).abs() < 15.0, "{a:?}");
    s.apply(Command::Autoset).unwrap();
    let v = s.view().vp;
    // five periods, a rising crossing of the middle at the view's middle (the sine rises through 0 at each 1000)
    assert!((v.span() - 5000.0).abs() < 80.0, "{}", v.span());
    let mid = v.t0 + v.span() / 2.0;
    let off = mid.rem_euclid(1000.0);
    assert!(off.min(1000.0 - off) < 40.0, "{mid}");
    // the line fitted to its data there (±1.1 V, a twentieth spare)
    let r = s.layout.style("S").unwrap().range.unwrap();
    assert!(r[0] < -1.0 && r[0] > -1.4 && r[1] > 1.0 && r[1] < 1.4, "{r:?}");
    // the palette's command, and none without an analog line shown
    assert_eq!(s.command_for("view.autoset"), Some(Command::Autoset));
    s.apply(Command::HideChannel {
        key: "S".into(),
        hidden: true,
    })
    .unwrap();
    assert!(s.apply(Command::Autoset).is_err());
}

#[test]
fn autoset_without_a_period_keeps_the_time() {
    // a line that only rises: no period, the view as it was, the line fitted
    let mut d = doc();
    let n = d.analog[0].values.len();
    d.analog[0] = AnalogLine::new("S", "V", 0.0, 10.0, (0..n).map(|k| k as f32 / n as f32).collect());
    let mut s = Session::new();
    s.open(d);
    s.apply(Command::Resize { width: 1000.0 }).unwrap();
    s.apply(Command::Fit).unwrap();
    let before = s.view().vp;
    assert_eq!(s.doc.as_ref().unwrap().analog[0].period_near(20_000.0), None);
    s.apply(Command::Autoset).unwrap();
    assert_eq!(s.view().vp, before);
    assert!(s.layout.style("S").unwrap().range.is_some());
}

#[test]
fn autoset_by_the_first_digital_line_where_no_analog_line_is_shown() {
    // "clk": rising every 100 ticks (at 100 k + 7), high for 30; "g": a single pulse; no analog line
    let line = |name: &str, edges: Vec<Tick>| wireskein_io::Line {
        name: name.into(),
        initial: 0,
        edges,
        step: 1,
        phase: 0,
        reduction: None,
        acquisition: Default::default(),
    };
    let clk: Vec<Tick> = (0..1000).flat_map(|k| [100 * k + 7, 100 * k + 37]).collect();
    let part = wireskein_io::Part {
        part: 0,
        parts: None,
        ticks: 100_000,
        tick0: Some(0),
        meta: Default::default(),
        lines: vec![line("g", vec![50_000, 50_010]), line("clk", clk)],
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
    let d = Document::from_capture(cap.clone(), "test", Source::Memory(Arc::new(cap)), 0, &[], &[]).unwrap();
    let mut s = Session::new();
    s.open(d);
    s.apply(Command::Resize { width: 1000.0 }).unwrap();
    s.apply(Command::Fit).unwrap();
    // the first line shown ("g", one rising edge) has no period: refused, the view as it was
    let before = s.view().vp;
    assert!(s.apply(Command::Autoset).is_err());
    assert_eq!(s.view().vp, before);
    // "g" hidden: "clk", five periods, a rising edge at the middle
    s.apply(Command::HideChannel {
        key: "g".into(),
        hidden: true,
    })
    .unwrap();
    s.apply(Command::Autoset).unwrap();
    let v = s.view().vp;
    assert!((v.span() - 500.0).abs() < 1.0, "{}", v.span());
    let mid = v.t0 + v.span() / 2.0;
    assert!(((mid - 7.0).rem_euclid(100.0)).abs() < 1.0, "{mid}");
    assert!((mid - 50_000.0).abs() <= 100.0, "{mid}");
    // nothing shown: refused
    s.apply(Command::HideChannel {
        key: "clk".into(),
        hidden: true,
    })
    .unwrap();
    assert!(s.apply(Command::Autoset).is_err());
}

/// The bin nearest `f` Hz.
fn amp_at(v: &wireskein_view::spectrum::SpectrumView, f: f64) -> f64 {
    v.amp[(f / v.df).round() as usize]
}

#[test]
fn the_most_held_over_the_recordings_one_after_another() {
    // as a repeat's or a ring's captures come one after another: the same line, the second with 0.3 V at 20 kHz in
    // place of 0.1 V at 12.5 kHz
    let mut s = open();
    s.apply(Command::Spectrum(SpectrumCmd::Window(Window::FlatTop)))
        .unwrap();
    s.apply(Command::Spectrum(SpectrumCmd::Hold(true))).unwrap();
    let a = s.spectrum_view().unwrap();
    assert_eq!(a.held, 1);
    assert!((amp_at(&a, 12.5e3) - 0.1).abs() < 0.01 && amp_at(&a, 20e3) < 0.01);
    // asked for again: not taken in twice
    assert!(Arc::ptr_eq(&a, &s.spectrum_view().unwrap()));
    let mut d = doc();
    let tau = std::f64::consts::TAU;
    let n = d.analog[0].values.len();
    let v: Vec<f32> = (0..n)
        .map(|k| {
            let t = k as f64 / 100e3;
            ((tau * 1e3 * t).sin() + 0.3 * (tau * 20e3 * t).sin()) as f32
        })
        .collect();
    d.analog[0] = AnalogLine::new("S", "V", 0.0, 10.0, v);
    s.open(d);
    s.apply(Command::Resize { width: 1000.0 }).unwrap();
    s.apply(Command::Fit).unwrap();
    let b = s.spectrum_view().unwrap();
    assert_eq!(b.held, 2);
    assert!((amp_at(&b, 12.5e3) - 0.1).abs() < 0.01, "{}", amp_at(&b, 12.5e3));
    assert!((amp_at(&b, 20e3) - 0.3).abs() < 0.01, "{}", amp_at(&b, 20e3));
    assert!(b.amp.iter().zip(&a.amp).all(|(x, y)| x >= y));
    assert!((b.peak.unwrap().0 - 1e3).abs() <= b.df);
    // cleared: this one alone again
    s.apply(Command::Spectrum(SpectrumCmd::ClearHold)).unwrap();
    let c = s.spectrum_view().unwrap();
    assert_eq!(c.held, 1);
    assert!(amp_at(&c, 12.5e3) < 0.01);
    // other bins (fewer samples in each of two pieces) start it again; off, nothing held
    s.apply(Command::Spectrum(SpectrumCmd::Segments(2))).unwrap();
    let d = s.spectrum_view().unwrap();
    assert_eq!((d.held, d.nfft), (1, 2048));
    s.apply(Command::Spectrum(SpectrumCmd::Hold(false))).unwrap();
    assert_eq!(s.spectrum_view().unwrap().held, 0);
}
