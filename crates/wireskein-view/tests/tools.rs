//! The waveform tools driven by commands: the measurements table, every period, the pattern search, a time span
//! typed. Each checked against values worked out by hand or by a plain loop over the same changes.

use std::sync::Arc;
use wireskein_view::analog::AnalogLine;
use wireskein_view::command::{Command, UiAction};
use wireskein_view::document::{Document, Source};
use wireskein_view::job::{JobKind, JobState};
use wireskein_view::limits::Quantity;
use wireskein_view::overview::MarkKind;
use wireskein_view::pattern::{Cmp, Edge, Hit, Level, Pattern, PatternCmd, Term, WidthCond, WidthOf};
use wireskein_view::stats::{Levels, LineStats, MeasureCmd, PeriodCmd, Scope, Width};
use wireskein_view::time::{TimeBase, parse_secs, parse_span};
use wireskein_view::{Session, Tick};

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

/// A recording at 1 MHz (a tick a µs).
fn capture(ticks: Tick, lines: Vec<wireskein_io::Line>) -> wireskein_io::Capture {
    let part = wireskein_io::Part {
        part: 0,
        parts: None,
        ticks,
        tick0: Some(0),
        meta: Default::default(),
        lines,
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

fn doc(cap: wireskein_io::Capture) -> Document {
    Document::from_capture(cap.clone(), "test", Source::Memory(Arc::new(cap)), 0, &[], &[]).unwrap()
}

fn open(d: Document) -> Session {
    let mut s = Session::new();
    s.open(d);
    s.apply(Command::Resize { width: 1000.0 }).unwrap();
    s.apply(Command::Fit).unwrap();
    run_jobs(&mut s);
    s
}

fn run_jobs(s: &mut Session) {
    while s.step_jobs(1 << 12) {}
}

/// clk: a period of 20 ticks over 10,000; g: pulses 3000–3100, a 2-tick glitch at 5000, 7000–7400.
fn clock_and_glitch() -> wireskein_io::Capture {
    let clk: Vec<Tick> = (1..1000).map(|k| k * 10).collect();
    let g = vec![3000, 3100, 5000, 5002, 7000, 7400];
    capture(10_000, vec![line("clk", 0, clk), line("g", 0, g)])
}

fn digital<'a>(s: &'a Session, name: &str) -> &'a wireskein_view::stats::DigitalStats {
    let t = s.measures.table.as_ref().expect("a table");
    match t.lines.iter().find(|l| l.0 == name).map(|l| &l.2) {
        Some(LineStats::Digital(d)) => d,
        _ => panic!("no digital {name}"),
    }
}

#[test]
fn measurements_follow_their_range() {
    let mut s = open(doc(clock_and_glitch()));
    // off until a panel turns it on
    assert!(s.measures.table.is_none());
    s.apply(Command::Measure(MeasureCmd::On(true))).unwrap();
    s.apply(Command::Measure(MeasureCmd::Scope(Scope::Whole))).unwrap();
    let c = digital(&s, "clk");
    assert_eq!((c.edges, c.rising, c.falling), (999, 500, 499));
    assert_eq!(
        (c.period.n, c.period.mean, c.period.sd, c.period.min, c.period.max),
        (499, 20.0, 0.0, 20.0, 20.0)
    );
    assert_eq!((c.high.mean, c.low.mean), (10.0, 10.0));
    assert!((c.duty.mean - 0.5).abs() < 1e-12);
    assert_eq!(c.frequency(1e6), Some(50_000.0));
    let g = digital(&s, "g");
    assert_eq!(g.edges, 6);
    assert_eq!((g.high.n, g.high.min, g.high.max), (3, 2.0, 400.0));
    assert!((g.high.mean - 502.0 / 3.0).abs() < 1e-9);
    assert_eq!((g.low.n, g.low.min, g.low.max), (2, 1900.0, 1998.0));
    assert_eq!((g.period.n, g.period.min, g.period.max), (2, 2000.0, 2000.0));
    assert_eq!(g.high_time, 502);
    // the panel's text: frequency and the period's row
    let v = s.measure_view();
    let clk = v.lines.iter().find(|l| l.name == "clk").unwrap();
    assert!(
        clk.values.iter().any(|(k, x)| k == "Frequency" && x == "50.0000 kHz"),
        "{:?}",
        clk.values
    );
    assert_eq!(clk.stats[0].what, "Period");
    assert_eq!(clk.stats[0].mean, "20.0000 µs");
    // and the lines at a glance, a row each
    let b = &v.briefs[0];
    assert_eq!(
        b.heads,
        [
            "Edges",
            "Frequency",
            "Period mean",
            "Duty mean",
            "High width min",
            "High width max",
            "Low width min",
            "Low width max"
        ]
    );
    let row = b.rows.iter().find(|r| r.name == "clk").unwrap();
    assert_eq!(v.lines[row.line].name, "clk");
    assert_eq!(row.cells[1..4], ["50.0000 kHz", "20.0000 µs", "50.00 %"]);
    assert!(row.cells[0].chars().all(|c| c.is_ascii_digit()) && !row.fail, "{row:?}");

    // the view: moved, measured again
    s.apply(Command::Measure(MeasureCmd::Scope(Scope::View))).unwrap();
    s.apply(Command::ShowRange { t0: 0.0, t1: 1000.0 }).unwrap();
    assert_eq!(s.measures.table.as_ref().unwrap().range, (0, 1000));
    assert_eq!(digital(&s, "clk").edges, 99);
    s.apply(Command::ShowRange { t0: 2000.0, t1: 4000.0 }).unwrap();
    assert_eq!(digital(&s, "g").high.n, 1);
    // the selection: none, no table; selected, its range
    s.apply(Command::Measure(MeasureCmd::Scope(Scope::Selection))).unwrap();
    assert!(s.measures.table.is_none());
    s.apply(Command::SelectRange { t0: 4990, t1: 5010 }).unwrap();
    assert_eq!(digital(&s, "g").high.max, 2.0);
    // the lines chosen
    s.apply(Command::Measure(MeasureCmd::Line {
        name: "g".into(),
        on: false,
    }))
    .unwrap();
    let names: Vec<&str> = s
        .measures
        .table
        .as_ref()
        .unwrap()
        .lines
        .iter()
        .map(|l| l.0.as_str())
        .collect();
    assert_eq!(names, ["clk"]);
    s.apply(Command::Measure(MeasureCmd::Line {
        name: "g".into(),
        on: true,
    }))
    .unwrap();
    assert_eq!(s.measures.lines, None);
    assert!(
        s.apply(Command::Measure(MeasureCmd::Line {
            name: "nope".into(),
            on: true
        }))
        .is_err()
    );
    // another recording: the table of the new one
    s.open(doc(capture(100, vec![line("x", 1, vec![10, 20])])));
    s.apply(Command::Measure(MeasureCmd::Scope(Scope::Whole))).unwrap();
    assert_eq!(digital(&s, "x").low.max, 10.0);
}

/// A clock of `n` edges, every `half` ticks.
fn clock(n: usize, half: Tick) -> Vec<Tick> {
    (1..=n as Tick).map(|k| k * half).collect()
}

#[test]
fn a_long_range_is_measured_as_a_job_and_the_newest_range_wins() {
    let n = 1_500_000;
    let mut s = open(doc(capture(3 * n as Tick + 10, vec![line("clk", 0, clock(n, 3))])));
    s.apply(Command::Measure(MeasureCmd::On(true))).unwrap();
    // the whole view is past what is read at once
    let first = s.measures.job.expect("a job");
    assert!(s.measures.table.is_none());
    assert!(s.jobs().iter().any(|j| j.kind == JobKind::Measure));
    // moved before it ends: that job gone, another for the new range
    s.apply(Command::ShowRange {
        t0: 0.0,
        t1: 3.0 * (n as f64) * 0.9,
    })
    .unwrap();
    let second = s.measures.job.expect("a job");
    assert_ne!(first, second);
    assert!(!s.jobs().iter().any(|j| j.id == first));
    run_jobs(&mut s);
    assert_eq!(s.measures.job, None);
    let t = s.measures.table.as_ref().unwrap();
    let c = digital(&s, "clk");
    let (a, b) = t.range;
    let edges = clock(n, 3).iter().filter(|&&e| e >= a && e < b).count() as u64;
    assert_eq!(c.edges, edges);
    assert_eq!((c.period.mean, c.period.sd), (6.0, 0.0));
    // done measurement jobs leave the list of jobs
    assert!(!s.jobs().iter().any(|j| j.kind == JobKind::Measure));
    // a small view again: at once
    s.apply(Command::ShowRange { t0: 0.0, t1: 3000.0 }).unwrap();
    assert_eq!(s.measures.job, None);
    assert_eq!(digital(&s, "clk").edges, 999);
}

/// A trapezoid: 40 samples at 0, a ramp of 10 up, 40 at 1, a ramp of 10 down; a sample a tick, `cycles` of them.
fn trapezoid(cycles: usize) -> Vec<f32> {
    let mut v = vec![];
    for _ in 0..cycles {
        v.extend(std::iter::repeat_n(0.0, 40));
        v.extend((0..10).map(|k| k as f32 / 10.0));
        v.extend(std::iter::repeat_n(1.0, 40));
        v.extend((0..10).map(|k| 1.0 - k as f32 / 10.0));
    }
    v
}

#[test]
fn analog_values_and_times_between_levels() {
    let mut d = doc(capture(10_000, vec![line("clk", 0, vec![5])]));
    d.analog.push(AnalogLine::new("A0", "V", 0.0, 1.0, trapezoid(100)));
    let mut s = open(d);
    s.apply(Command::Measure(MeasureCmd::On(true))).unwrap();
    s.apply(Command::Measure(MeasureCmd::Scope(Scope::Whole))).unwrap();
    let t = s.measures.table.as_ref().unwrap();
    let LineStats::Analog(a) = &t.lines.iter().find(|l| l.0 == "A0").unwrap().2 else {
        panic!()
    };
    assert_eq!((a.n, a.min, a.max), (10_000, 0.0, 1.0));
    assert!((a.mean - 0.5).abs() < 1e-6, "{}", a.mean);
    // RMS by a plain loop
    let rms = (trapezoid(100).iter().map(|&x| (x as f64).powi(2)).sum::<f64>() / 10_000.0).sqrt();
    assert!((a.rms - rms).abs() < 1e-9);
    assert_eq!(a.pp(), 1.0);
    // 10 % to 90 %: 8 ticks of the 10-tick ramp; a period of 100 ticks (10 kHz)
    assert!((a.lo_level - 0.1).abs() < 1e-9 && (a.hi_level - 0.9).abs() < 1e-9);
    assert!((a.rise.mean - 8.0).abs() < 1e-6 && a.rise.sd < 1e-6, "{:?}", a.rise);
    assert!((a.fall.mean - 8.0).abs() < 1e-6, "{:?}", a.fall);
    // (the last fall ends at 0.1, not below it)
    assert_eq!((a.rise.n, a.fall.n, a.period.n), (100, 99, 99));
    assert!((a.period.mean - 100.0).abs() < 1e-6);
    assert!((a.frequency(1e6).unwrap() - 10_000.0).abs() < 1e-3);
    // levels as values: 0.2 to 0.8, 6 ticks
    s.apply(Command::Measure(MeasureCmd::Levels(Levels {
        lo: 0.2,
        hi: 0.8,
        absolute: true,
        of_view: false,
    })))
    .unwrap();
    let t = s.measures.table.as_ref().unwrap();
    let LineStats::Analog(a) = &t.lines.iter().find(|l| l.0 == "A0").unwrap().2 else {
        panic!()
    };
    assert!((a.rise.mean - 6.0).abs() < 1e-5, "{:?}", a.rise);
    // shares outside 0 to 1 refused
    assert!(
        s.apply(Command::Measure(MeasureCmd::Levels(Levels {
            lo: 0.1,
            hi: 1.5,
            absolute: false,
            of_view: false,
        })))
        .is_err()
    );
    // shares of the scale shown: 0..2 shown, 10 % to 40 % of it is 0.2 to 0.8 again
    s.apply(Command::SetAnalogRange {
        key: "A0".into(),
        range: "0..2".into(),
    })
    .unwrap();
    s.apply(Command::Measure(MeasureCmd::Levels(Levels {
        lo: 0.1,
        hi: 0.4,
        absolute: false,
        of_view: true,
    })))
    .unwrap();
    let t = s.measures.table.as_ref().unwrap();
    let LineStats::Analog(a) = &t.lines.iter().find(|l| l.0 == "A0").unwrap().2 else {
        panic!()
    };
    assert!(
        (a.lo_level - 0.2).abs() < 1e-9 && (a.hi_level - 0.8).abs() < 1e-9,
        "{a:?}"
    );
    assert!((a.rise.mean - 6.0).abs() < 1e-5, "{:?}", a.rise);
    // the scale moved: measured again on it (-2..2: 10 % to 40 % is -1.6 to -0.4, no crossing)
    s.apply(Command::SetAnalogRange {
        key: "A0".into(),
        range: "-2..2".into(),
    })
    .unwrap();
    let t = s.measures.table.as_ref().unwrap();
    let LineStats::Analog(a) = &t.lines.iter().find(|l| l.0 == "A0").unwrap().2 else {
        panic!()
    };
    assert!((a.lo_level + 1.6).abs() < 1e-9 && a.rise.n == 0, "{a:?}");
    // without a range set: the data's 0..1, so 0.1 to 0.4
    s.apply(Command::SetAnalogRange {
        key: "A0".into(),
        range: String::new(),
    })
    .unwrap();
    let t = s.measures.table.as_ref().unwrap();
    let LineStats::Analog(a) = &t.lines.iter().find(|l| l.0 == "A0").unwrap().2 else {
        panic!()
    };
    assert!(
        (a.lo_level - 0.1).abs() < 1e-9 && (a.hi_level - 0.4).abs() < 1e-9,
        "{a:?}"
    );
    // its JSON as the web app sends it (of_view left out: false)
    let l: Levels = serde_json::from_str(r#"{"lo": 0.1, "hi": 0.9, "absolute": false}"#).unwrap();
    assert!(!l.of_view);
    s.apply(Command::Measure(MeasureCmd::Levels(l))).unwrap();
    let v = s.measure_view();
    let a0 = v.lines.iter().find(|l| l.name == "A0").unwrap();
    assert!(a0.analog);
    assert!(
        a0.values.iter().any(|(k, x)| k == "RMS" && x.ends_with(" mV")),
        "{:?}",
        a0.values
    );
}

/// A pulse that rings: each 100 samples 30 at 0, a ramp of 10 up, 4 at 1.2 (an overshoot) then 36 at 1, a ramp of 10
/// down, 4 at -0.1 (an undershoot) then 6 at 0; a sample a tick, `cycles` of them.
fn ringing(cycles: usize) -> Vec<f32> {
    let mut v = vec![];
    for _ in 0..cycles {
        v.extend(std::iter::repeat_n(0.0, 30));
        v.extend((0..10).map(|k| k as f32 / 10.0));
        v.extend(std::iter::repeat_n(1.2, 4));
        v.extend(std::iter::repeat_n(1.0, 36));
        v.extend((0..10).map(|k| 1.0 - k as f32 / 10.0));
        v.extend(std::iter::repeat_n(-0.1, 4));
        v.extend(std::iter::repeat_n(0.0, 6));
    }
    v
}

fn analog_of<'a>(s: &'a Session, name: &str) -> &'a wireskein_view::stats::AnalogStats {
    let t = s.measures.table.as_ref().unwrap();
    let LineStats::Analog(a) = &t.lines.iter().find(|l| l.0 == name).unwrap().2 else {
        panic!()
    };
    a
}

#[test]
fn an_oscilloscope_s_measurements_of_a_pulse_that_rings() {
    let mut d = doc(capture(10_000, vec![line("clk", 0, vec![5])]));
    d.analog.push(AnalogLine::new("R", "V", 0.0, 1.0, ringing(100)));
    d.analog.push(AnalogLine::new("T", "V", 0.0, 1.0, trapezoid(100)));
    let mut s = open(d);
    s.apply(Command::Measure(MeasureCmd::On(true))).unwrap();
    s.apply(Command::Measure(MeasureCmd::Scope(Scope::Whole))).unwrap();
    let a = analog_of(&s, "R");
    let near = |x: f64, want: f64, tol: f64| (x - want).abs() <= tol;
    // the top and base where it dwells, not its most and least; the amplitude between them
    assert!(near(a.top, 1.0, 1e-6) && near(a.base, 0.0, 1e-6), "{a:?}");
    assert!((a.min, a.max) == (-0.1f32 as f64, 1.2f32 as f64), "{a:?}");
    assert!(near(a.amplitude(), 1.0, 1e-6));
    // 10 % to 90 % of the amplitude (not of the most and least, which the ringing would move): 8 ticks
    assert!(near(a.lo_level, 0.1, 1e-6) && near(a.hi_level, 0.9, 1e-6), "{a:?}");
    assert!(
        near(a.rise.mean, 8.0, 1e-4) && near(a.fall.mean, 8.0, 1e-4),
        "{:?} {:?}",
        a.rise,
        a.fall
    );
    // each high and low at the middle: the high from the rise's middle (35) to the fall's (85), 50; the duty half
    assert!(
        near(a.high.mean, 50.0, 1e-4) && a.high.sd < 1e-4 && a.high.n == 100,
        "{:?}",
        a.high
    );
    assert!(near(a.low.mean, 50.0, 1e-4) && a.low.n == 99, "{:?}", a.low);
    assert!(near(a.duty.mean, 0.5, 1e-6) && a.duty.n == 99, "{:?}", a.duty);
    // each high 20 % over the top, each low 10 % under the base (the last low not ended by a rise: not counted)
    assert!(
        near(a.overshoot.mean, 0.2, 1e-6) && a.overshoot.sd < 1e-6 && a.overshoot.n == 100,
        "{:?}",
        a.overshoot
    );
    assert!(
        near(a.undershoot.mean, 0.1, 1e-6) && a.undershoot.n == 99,
        "{:?}",
        a.undershoot
    );
    // the RMS about the mean: the samples' σ
    let v: Vec<f64> = ringing(100).iter().map(|&x| x as f64).collect();
    let mean = v.iter().sum::<f64>() / v.len() as f64;
    let sd = (v.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / v.len() as f64).sqrt();
    assert!(near(a.ac_rms, sd, 1e-6), "{} {sd}", a.ac_rms);
    // a trapezoid: no overshoot, its top and base its levels, as before
    let t = analog_of(&s, "T");
    assert!(near(t.top, 1.0, 1e-9) && near(t.base, 0.0, 1e-9) && t.overshoot.max == 0.0 && t.undershoot.max == 0.0);
    assert!(near(t.lo_level, 0.1, 1e-9) && near(t.hi_level, 0.9, 1e-9));
    // limits on each cycle: an overshoot of at most 10 % fails on each of the 100 highs, at the rise; a duty within
    // 45 % to 55 % holds
    s.apply(Command::Measure(MeasureCmd::LimitText {
        line: "R".into(),
        quantity: Quantity::Overshoot,
        min: String::new(),
        max: "10 %".into(),
    }))
    .unwrap();
    s.apply(Command::Measure(MeasureCmd::LimitText {
        line: "R".into(),
        quantity: Quantity::Duty,
        min: "45 %".into(),
        max: "55 %".into(),
    }))
    .unwrap();
    let t = s.measures.table.as_ref().unwrap();
    let c = t.check("R", Quantity::Overshoot).unwrap();
    assert_eq!((c.checked, c.failed), (100, 100));
    let c = t.check("R", Quantity::Duty).unwrap();
    assert_eq!((c.checked, c.failed), (99, 0));
    let f = t.fails.iter().find(|f| f.quantity == Quantity::Overshoot).unwrap();
    assert!(near(f.value, 0.2, 1e-6) && f.t0 == 39, "{f:?}");
    // the table's rows: the values of the whole range, and each cycle's statistics as shares
    let v = s.measure_view();
    let r = v.lines.iter().find(|l| l.name == "R").unwrap();
    for k in ["Top", "Base", "Amplitude", "AC RMS"] {
        assert!(r.values.iter().any(|(n, _)| n == k), "{k}: {:?}", r.values);
    }
    let o = r.stats.iter().find(|x| x.what == "Overshoot").unwrap();
    assert_eq!((o.n, o.mean.as_str(), o.max.as_str()), (100, "20.00 %", "20.00 %"));
    for k in ["High width", "Low width", "Duty", "Undershoot"] {
        assert!(r.stats.iter().any(|x| x.what == k), "{k}");
    }
}

/// The rise time (mean, ticks) of an analog line in the table.
fn rise_of(s: &Session, name: &str) -> (f64, u64) {
    let t = s.measures.table.as_ref().unwrap();
    let LineStats::Analog(a) = &t.lines.iter().find(|l| l.0 == name).unwrap().2 else {
        panic!()
    };
    (a.rise.mean, a.rise.n)
}

#[test]
fn levels_of_a_line_of_its_own_and_kept_in_the_setup() {
    let two = || {
        let mut d = doc(capture(10_000, vec![line("clk", 0, vec![5])]));
        d.analog.push(AnalogLine::new("A0", "V", 0.0, 1.0, trapezoid(100)));
        d.analog.push(AnalogLine::new("A1", "V", 0.0, 1.0, trapezoid(100)));
        d
    };
    let mut s = open(two());
    s.apply(Command::Measure(MeasureCmd::On(true))).unwrap();
    s.apply(Command::Measure(MeasureCmd::Scope(Scope::Whole))).unwrap();
    // nothing set: nothing kept
    assert_eq!(s.doc.as_ref().unwrap().view_measures, None);
    // A1's own levels: 0.2 to 0.8 as values (6 ticks of the ramp), A0 still 10 % to 90 % (8 ticks)
    let own = Levels {
        lo: 0.2,
        hi: 0.8,
        absolute: true,
        of_view: false,
    };
    s.apply(Command::Measure(MeasureCmd::LineLevels {
        line: "A1".into(),
        levels: Some(own),
    }))
    .unwrap();
    assert!((rise_of(&s, "A0").0 - 8.0).abs() < 1e-6);
    assert!((rise_of(&s, "A1").0 - 6.0).abs() < 1e-5);
    assert_eq!(s.levels_of("A1"), own);
    assert_eq!(s.levels_of("A0"), Levels::default());
    // the row says they are its own
    let v = s.measure_view();
    let row = |n: &str| {
        v.lines
            .iter()
            .find(|l| l.name == n)
            .unwrap()
            .values
            .iter()
            .find(|x| x.1.contains('–'))
            .unwrap()
            .0
            .clone()
    };
    assert_eq!(row("A0"), "Levels");
    assert_eq!(row("A1"), "Levels (its own)");
    // kept with the recording
    let kept = s.doc.as_ref().unwrap().view_measures.clone().unwrap();
    assert_eq!(kept["lines"]["A1"]["levels"]["lo"], 0.2);
    assert!(kept.get("levels").is_none());
    // every line's levels: 30 % to 70 % (4 ticks) for A0, A1 keeps its own
    s.apply(Command::Measure(MeasureCmd::Levels(Levels {
        lo: 0.3,
        hi: 0.7,
        absolute: false,
        of_view: false,
    })))
    .unwrap();
    assert!((rise_of(&s, "A0").0 - 4.0).abs() < 1e-5);
    assert!((rise_of(&s, "A1").0 - 6.0).abs() < 1e-5);
    let kept = s.doc.as_ref().unwrap().view_measures.clone().unwrap();
    assert_eq!(kept["levels"]["hi"], 0.7);
    // opened again with its file's setup: the same levels
    let mut d = two();
    d.view_measures = Some(kept);
    let mut s2 = open(d);
    s2.apply(Command::Measure(MeasureCmd::On(true))).unwrap();
    s2.apply(Command::Measure(MeasureCmd::Scope(Scope::Whole))).unwrap();
    assert!((rise_of(&s2, "A0").0 - 4.0).abs() < 1e-5);
    assert!((rise_of(&s2, "A1").0 - 6.0).abs() < 1e-5);
    // its own dropped: every line's again; the defaults again: nothing kept of them
    s.apply(Command::Measure(MeasureCmd::LineLevels {
        line: "A1".into(),
        levels: None,
    }))
    .unwrap();
    assert!((rise_of(&s, "A1").0 - 4.0).abs() < 1e-5);
    s.apply(Command::Measure(MeasureCmd::Levels(Levels::default())))
        .unwrap();
    assert!((rise_of(&s, "A1").0 - 8.0).abs() < 1e-5);
    let kept = s.doc.as_ref().unwrap().view_measures.clone().unwrap();
    assert!(
        kept.get("levels").is_none() && kept["lines"].as_object().unwrap().is_empty(),
        "{kept}"
    );
    // refused: a line that is not analog, levels that are not
    for (line, l) in [
        ("clk", own),
        ("A9", own),
        (
            "A0",
            Levels {
                lo: 0.5,
                hi: 0.5,
                ..own
            },
        ),
        (
            "A0",
            Levels {
                lo: 0.1,
                hi: 1.2,
                absolute: false,
                of_view: false,
            },
        ),
    ] {
        assert!(
            s.apply(Command::Measure(MeasureCmd::LineLevels {
                line: line.into(),
                levels: Some(l),
            }))
            .is_err()
        );
    }
}

#[test]
fn levels_typed_in_a_lines_row() {
    let mut d = doc(capture(10_000, vec![line("clk", 0, vec![5])]));
    d.analog.push(AnalogLine::new("A0", "V", 0.0, 1.0, trapezoid(100)));
    d.analog.push(AnalogLine::new("A1", "V", 0.0, 1.0, trapezoid(100)));
    let mut s = open(d);
    s.apply(Command::Measure(MeasureCmd::On(true))).unwrap();
    s.apply(Command::Measure(MeasureCmd::Scope(Scope::Whole))).unwrap();
    let row = |s: &Session, n: &str| {
        let v = s.measure_view();
        let l = v.lines.iter().find(|l| l.name == n).unwrap().clone();
        let lv = l.levels.clone().unwrap();
        (l.values[lv.row].0.clone(), lv.text, lv.own)
    };
    // every line's (the defaults), shown as typed
    assert_eq!(row(&s, "A1"), ("Levels".into(), "10..90%".into(), false));
    assert!(
        s.measure_view()
            .lines
            .iter()
            .find(|l| l.name == "clk")
            .unwrap()
            .levels
            .is_none()
    );
    // values typed in A1's row: its own, timed so (6 ticks of the ramp), A0 as it was
    s.apply(Command::Measure(MeasureCmd::LineLevelsText {
        line: "A1".into(),
        text: " 0.2..0.8 ".into(),
    }))
    .unwrap();
    assert_eq!(row(&s, "A1"), ("Levels (its own)".into(), "0.2..0.8".into(), true));
    assert!((rise_of(&s, "A1").0 - 6.0).abs() < 1e-5);
    assert!((rise_of(&s, "A0").0 - 8.0).abs() < 1e-5);
    // shares of the range, of the scale shown
    s.apply(Command::Measure(MeasureCmd::LineLevelsText {
        line: "A1".into(),
        text: "30..70%".into(),
    }))
    .unwrap();
    assert_eq!(row(&s, "A1").1, "30..70%");
    assert!((rise_of(&s, "A1").0 - 4.0).abs() < 1e-5);
    s.apply(Command::Measure(MeasureCmd::LineLevelsText {
        line: "A1".into(),
        text: "30..70%view".into(),
    }))
    .unwrap();
    assert_eq!(
        s.levels_of("A1"),
        Levels {
            lo: 0.3,
            hi: 0.7,
            absolute: false,
            of_view: true
        }
    );
    assert_eq!(row(&s, "A1").1, "30..70% view");
    // empty: every line's again
    s.apply(Command::Measure(MeasureCmd::LineLevelsText {
        line: "A1".into(),
        text: String::new(),
    }))
    .unwrap();
    assert_eq!(row(&s, "A1"), ("Levels".into(), "10..90%".into(), false));
    // refused: words, one level, shares past 100 %, a view of values, a digital line
    for (line, t) in [
        ("A1", "low"),
        ("A1", "0.5"),
        ("A1", "10..120%"),
        ("A1", "0.2..0.8 view"),
        ("clk", "10..90%"),
    ] {
        assert!(
            s.apply(Command::Measure(MeasureCmd::LineLevelsText {
                line: line.into(),
                text: t.into()
            }))
            .is_err(),
            "{t}"
        );
    }
}

/// A clock of 20-tick periods with one cycle stretched to 60 ticks (its low) at the 50th.
fn clock_with_stretch() -> Vec<Tick> {
    let mut e = vec![];
    let mut t = 10;
    for k in 0..200 {
        e.push(t); // rising
        e.push(t + 10); // falling
        t += if k == 50 { 60 } else { 20 };
    }
    e
}

#[test]
fn every_period_rows_histogram_and_outliers() {
    let mut s = open(doc(capture(
        5000,
        vec![line("clk", 0, clock_with_stretch()), line("g", 0, vec![])],
    )));
    assert!(s.periods.table.is_none());
    s.apply(Command::Periods(PeriodCmd::Line(Some("clk".into())))).unwrap();
    let t = s.periods.table.clone().expect("at once");
    assert_eq!(t.line, "clk");
    assert_eq!(t.rows.len(), 199);
    assert_eq!(t.rows[0].start, 10);
    assert_eq!((t.rows[50].period, t.rows[50].high, t.rows[50].low), (60, 10, 50));
    assert_eq!(t.stats.period.n, 199);
    assert_eq!((t.stats.period.min, t.stats.period.max), (20.0, 60.0));
    // the histograms count every width
    for w in Width::ALL {
        let h = t.histogram(w).unwrap();
        assert_eq!(h.bins.iter().sum::<u64>() + h.below + h.above, t.stat(w).n, "{w:?}");
    }
    // the stretched cycle is the only outlier
    let out: Vec<usize> = (0..t.rows.len()).filter(|&i| t.outlier(&t.rows[i])).collect();
    assert_eq!(out, [50]);
    s.apply(Command::Periods(PeriodCmd::NextOutlier)).unwrap();
    assert_eq!(s.periods.shown, Some(50));
    assert_eq!(s.cursors, [Some(t.rows[50].start), Some(t.rows[50].start + 60)]);
    let v = s.view().vp;
    assert!(v.t0 <= t.rows[50].start as f64 && v.t1() >= (t.rows[50].start + 60) as f64);
    assert!(s.apply(Command::Periods(PeriodCmd::NextOutlier)).is_err());
    assert!(s.apply(Command::Periods(PeriodCmd::PrevOutlier)).is_err());
    // a row clicked
    s.apply(Command::Periods(PeriodCmd::Show(3))).unwrap();
    assert_eq!(s.cursors[0], Some(t.rows[3].start));
    let rows = s.period_rows(49, 3);
    assert_eq!(rows.len(), 3);
    assert!(rows[1].outlier[0] && rows[1].outlier[2] && !rows[1].outlier[1]);
    assert_eq!(rows[1].period, "60.0000 µs");
    // the panel: jitter and bars
    let pv = s.period_view().unwrap();
    assert_eq!(pv.rows, 199);
    assert_eq!(pv.outliers, 1);
    assert_eq!(pv.stats[0].pp, "40.0000 µs");
    assert!(pv.bars.iter().any(|b| b.outlier && b.count == 1) || pv.above == 1);
    // bins: the table worked out again
    s.apply(Command::Periods(PeriodCmd::Bins(8))).unwrap();
    assert!(s.periods.table.as_ref().unwrap().hist[0].bins.len() <= 8);
    s.apply(Command::Periods(PeriodCmd::Width(Width::Low))).unwrap();
    assert_eq!(s.period_view().unwrap().width, Width::Low);
    // a line with no edges: no rows; a line not there refused
    s.apply(Command::Periods(PeriodCmd::Line(Some("g".into())))).unwrap();
    assert_eq!(s.periods.table.as_ref().unwrap().rows.len(), 0);
    assert!(s.apply(Command::Periods(PeriodCmd::Line(Some("nope".into())))).is_err());
}

#[test]
fn every_period_of_a_long_line_as_a_job() {
    let n = 1_000_000;
    let mut s = open(doc(capture(3 * n as Tick + 10, vec![line("clk", 0, clock(n, 3))])));
    s.apply(Command::Periods(PeriodCmd::Line(Some("clk".into())))).unwrap();
    assert!(s.periods.job.is_some());
    assert!(s.periods.table.is_none());
    run_jobs(&mut s);
    let t = s.periods.table.as_ref().unwrap();
    assert_eq!(t.rows.len(), n / 2 - 1);
    assert_eq!(t.stats.period.mean, 6.0);
    assert_eq!(
        t.histogram(Width::Period).unwrap().bins.iter().sum::<u64>(),
        (n / 2 - 1) as u64
    );
}

/// Hits by a plain loop: ticks where a rises while b is 1.
fn naive_rise_while(a: &[Tick], a0: u8, b: &[Tick], b0: u8) -> Vec<Tick> {
    let level = |e: &[Tick], i0: u8, t: Tick| i0 ^ (e.iter().filter(|&&x| x <= t).count() % 2) as u8;
    a.iter()
        .copied()
        .filter(|&t| level(a, a0, t) == 1 && level(b, b0, t) == 1)
        .collect()
}

#[test]
fn pattern_search_levels_edges_and_widths() {
    let a: Vec<Tick> = (1..200).map(|k| k * 7).collect();
    let b: Vec<Tick> = (1..60).map(|k| k * 23).collect();
    let g = vec![3000, 3100, 5000, 5002, 7000, 7400];
    let mut s = open(doc(capture(
        10_000,
        vec![line("a", 0, a.clone()), line("b", 0, b.clone()), line("g", 0, g)],
    )));
    s.apply(Command::Pattern(PatternCmd::Scope(Scope::Whole))).unwrap();
    // nothing asked: refused
    assert!(s.apply(Command::Pattern(PatternCmd::Run)).is_err());
    // a rises while b is high
    s.apply(Command::Pattern(PatternCmd::Term {
        line: "a".into(),
        level: Level::X,
        edge: Edge::Rising,
    }))
    .unwrap();
    s.apply(Command::Pattern(PatternCmd::Term {
        line: "b".into(),
        level: Level::High,
        edge: Edge::None,
    }))
    .unwrap();
    s.apply(Command::Pattern(PatternCmd::Run)).unwrap();
    assert!(s.pattern.job.is_some());
    run_jobs(&mut s);
    let f = s.pattern.found.clone().unwrap();
    let want = naive_rise_while(&a, 0, &b, 0);
    assert!(!want.is_empty());
    assert_eq!(f.hits.iter().map(|h| h.at).collect::<Vec<_>>(), want);
    assert_eq!(f.count, want.len() as u64);
    // the overview marks them
    let o = s.overview(1000).unwrap();
    assert!(o.marks.iter().any(|m| m.kind == MarkKind::Pattern));
    // next / previous from the view's centre: the cursor on the hit
    s.apply(Command::ShowRange { t0: 200.0, t1: 1200.0 }).unwrap();
    s.apply(Command::Pattern(PatternCmd::Next)).unwrap();
    let k = s.pattern.cur.unwrap();
    assert!(k > 0 && f.hits[k].at > 700 && f.hits[k - 1].at <= 700);
    assert_eq!(s.cursors[0], Some(f.hits[k].at));
    s.apply(Command::Pattern(PatternCmd::Prev)).unwrap();
    assert_eq!(s.pattern.cur, Some(k - 1));
    // the palette's ids
    assert_eq!(s.command_for("pattern.next"), Some(Command::Pattern(PatternCmd::Next)));

    // levels alone: the stretches where a is 1 and b is 0
    s.apply(Command::Pattern(PatternCmd::Set(Pattern {
        terms: vec![
            Term {
                line: "a".into(),
                level: Level::High,
                edge: Edge::None,
            },
            Term {
                line: "b".into(),
                level: Level::Low,
                edge: Edge::None,
            },
        ],
        width: None,
        bus: None,
        analog: None,
    })))
    .unwrap();
    s.apply(Command::Pattern(PatternCmd::Run)).unwrap();
    run_jobs(&mut s);
    let f = s.pattern.found.clone().unwrap();
    let level = |e: &[Tick], t: Tick| (e.iter().filter(|&&x| x <= t).count() % 2) as u8;
    for h in &f.hits {
        assert!(h.t1 > h.t0);
        for t in [h.t0, h.t1 - 1] {
            assert_eq!((level(&a, t), level(&b, t)), (1, 0), "{h:?}");
        }
        // it was not so just before, and is not so at its end
        assert!(!(level(&a, h.t0 - 1) == 1 && level(&b, h.t0 - 1) == 0));
    }
    let total: Tick = f.hits.iter().map(|h| h.t1 - h.t0).sum();
    let want: Tick = (0..10_000).filter(|&t| level(&a, t) == 1 && level(&b, t) == 0).count() as Tick;
    assert_eq!(total, want);

    // a pulse shorter than 10 µs on g: the glitch
    s.apply(Command::Pattern(PatternCmd::Clear)).unwrap();
    assert!(s.pattern.found.is_none());
    s.apply(Command::Pattern(PatternCmd::Width(Some(WidthCond {
        of: WidthOf::Pulse("g".into()),
        cmp: Cmp::Lt,
        a: 10e-6,
        b: 0.0,
    }))))
    .unwrap();
    s.apply(Command::Pattern(PatternCmd::Run)).unwrap();
    run_jobs(&mut s);
    assert_eq!(
        s.pattern.found.as_ref().unwrap().hits,
        [Hit {
            t0: 5000,
            t1: 5002,
            at: 5002
        }]
    );
    // a high pulse of g between 50 and 150 µs: ends falling
    s.apply(Command::Pattern(PatternCmd::Term {
        line: "g".into(),
        level: Level::X,
        edge: Edge::Falling,
    }))
    .unwrap();
    s.apply(Command::Pattern(PatternCmd::Width(Some(WidthCond {
        of: WidthOf::Pulse("g".into()),
        cmp: Cmp::Between,
        a: 50e-6,
        b: 150e-6,
    }))))
    .unwrap();
    s.apply(Command::Pattern(PatternCmd::Run)).unwrap();
    run_jobs(&mut s);
    assert_eq!(
        s.pattern.found.as_ref().unwrap().hits,
        [Hit {
            t0: 3000,
            t1: 3100,
            at: 3100
        }]
    );
    // a gap of more than 1.5 ms before a change of g
    s.apply(Command::Pattern(PatternCmd::Set(Pattern {
        terms: vec![Term {
            line: "g".into(),
            level: Level::X,
            edge: Edge::Any,
        }],
        width: Some(WidthCond {
            of: WidthOf::Gap,
            cmp: Cmp::Gt,
            a: 1.5e-3,
            b: 0.0,
        }),
        bus: None,
        analog: None,
    })))
    .unwrap();
    s.apply(Command::Pattern(PatternCmd::Run)).unwrap();
    run_jobs(&mut s);
    // (the first change has no change before it: no gap)
    let ats: Vec<Tick> = s.pattern.found.as_ref().unwrap().hits.iter().map(|h| h.at).collect();
    assert_eq!(ats, [5000, 7000]);
    assert_eq!(s.pattern.found.as_ref().unwrap().hits[0].t0, 3100);
    // a period: g's rises 2 ms apart (5000, 7000), its falls 1.9 then 2.4 ms
    let search = |s: &mut Session, edge: Edge, level: Level, of: WidthOf, cmp: Cmp, a: f64, b: f64| {
        s.apply(Command::Pattern(PatternCmd::Set(Pattern {
            terms: vec![Term {
                line: "g".into(),
                level,
                edge,
            }],
            width: Some(WidthCond { of, cmp, a, b }),
            bus: None,
            analog: None,
        })))
        .unwrap();
        s.apply(Command::Pattern(PatternCmd::Run))?;
        run_jobs(s);
        Ok::<Vec<Tick>, String>(s.pattern.found.as_ref().unwrap().hits.iter().map(|h| h.at).collect())
    };
    let period = WidthOf::Period("g".into());
    assert_eq!(
        search(&mut s, Edge::Rising, Level::X, period.clone(), Cmp::Gt, 1.5e-3, 0.0).unwrap(),
        [5000, 7000]
    );
    assert_eq!(
        search(&mut s, Edge::Falling, Level::X, period, Cmp::Between, 2e-3, 2.5e-3).unwrap(),
        [7400]
    );
    // a dropout: g low and still for more than 1.5 ms, the hit 1.5 ms in (the end's too)
    assert_eq!(
        search(&mut s, Edge::None, Level::Low, WidthOf::Idle, Cmp::Gt, 1.5e-3, 0.0).unwrap(),
        [1501, 4601, 6503, 8901]
    );
    assert_eq!(s.pattern.found.as_ref().unwrap().hits[1].t0, 3100);
    assert!(
        search(&mut s, Edge::None, Level::High, WidthOf::Idle, Cmp::Gt, 1.5e-3, 0.0)
            .unwrap()
            .is_empty()
    );
    // a dropout is longer than, at levels
    assert!(search(&mut s, Edge::Rising, Level::X, WidthOf::Idle, Cmp::Gt, 1e-3, 0.0).is_err());
    assert!(search(&mut s, Edge::None, Level::Low, WidthOf::Idle, Cmp::Lt, 1e-3, 0.0).is_err());
    // (the gap's pattern again, for its scope below)
    assert_eq!(
        search(&mut s, Edge::Any, Level::X, WidthOf::Gap, Cmp::Gt, 1.5e-3, 0.0).unwrap(),
        [5000, 7000]
    );
    // the selection as its scope
    s.apply(Command::Pattern(PatternCmd::Scope(Scope::Selection))).unwrap();
    assert!(s.apply(Command::Pattern(PatternCmd::Run)).is_err());
    s.apply(Command::SelectRange { t0: 4000, t1: 8000 }).unwrap();
    s.apply(Command::Pattern(PatternCmd::Run)).unwrap();
    run_jobs(&mut s);
    let ats: Vec<Tick> = s.pattern.found.as_ref().unwrap().hits.iter().map(|h| h.at).collect();
    assert_eq!(ats, [5000, 7000]);
    // another recording: the hits gone, the pattern kept
    s.open(doc(clock_and_glitch()));
    assert!(s.pattern.found.is_none());
    assert_eq!(s.pattern.pattern.terms.len(), 1);
    assert!(
        s.jobs()
            .iter()
            .all(|j| j.kind != JobKind::Pattern || j.state != JobState::Pending)
    );
}

#[test]
fn pattern_search_over_many_changes_in_steps() {
    // a and b at different rates, 600 000 changes: several steps
    let a: Vec<Tick> = (1..400_000).map(|k| k * 5).collect();
    let b: Vec<Tick> = (1..200_000).map(|k| k * 11).collect();
    let (a2, b2) = (a.clone(), b.clone());
    let mut s = open(doc(capture(2_100_000, vec![line("a", 0, a), line("b", 1, b)])));
    s.apply(Command::Pattern(PatternCmd::Scope(Scope::Whole))).unwrap();
    s.apply(Command::Pattern(PatternCmd::Term {
        line: "b".into(),
        level: Level::X,
        edge: Edge::Falling,
    }))
    .unwrap();
    s.apply(Command::Pattern(PatternCmd::Term {
        line: "a".into(),
        level: Level::Low,
        edge: Edge::None,
    }))
    .unwrap();
    s.apply(Command::Pattern(PatternCmd::Run)).unwrap();
    run_jobs(&mut s);
    let f = s.pattern.found.as_ref().unwrap();
    // b falls where it goes to 0: b starts at 1, so at its odd-numbered changes; a is low after its even changes
    let level_a = |t: Tick| (a2.partition_point(|&x| x <= t) % 2) as u8;
    let want: Vec<Tick> = b2
        .iter()
        .enumerate()
        .filter(|(i, t)| i % 2 == 0 && level_a(**t) == 0)
        .map(|(_, &t)| t)
        .collect();
    assert_eq!(f.hits.iter().map(|h| h.at).collect::<Vec<_>>(), want);
}

#[test]
fn a_time_span_typed() {
    let mut s = open(doc(clock_and_glitch()));
    s.apply(Command::ViewTimeText("1ms..2ms".into())).unwrap();
    let v = s.view().vp;
    assert!((v.t0 - 1000.0).abs() < 1e-6 && (v.t1() - 2000.0).abs() < 1e-6, "{v:?}");
    s.apply(Command::ViewTimeText("500 us + 1 ms".into())).unwrap();
    let v = s.view().vp;
    assert!((v.t0 - 500.0).abs() < 1e-6 && (v.t1() - 1500.0).abs() < 1e-6);
    // a width about the centre (1000)
    s.apply(Command::ViewTimeText("200us".into())).unwrap();
    let v = s.view().vp;
    assert!((v.t0 - 900.0).abs() < 1e-6 && (v.span() - 200.0).abs() < 1e-6);
    // a start alone: the zoom kept
    s.apply(Command::ViewTimeText("3ms..".into())).unwrap();
    let v = s.view().vp;
    assert!((v.t0 - 3000.0).abs() < 1e-6 && (v.span() - 200.0).abs() < 1e-6);
    // as numbers
    s.apply(Command::ViewTime {
        start: None,
        end: Some(0.005),
        width: Some(0.001),
    })
    .unwrap();
    let v = s.view().vp;
    assert!((v.t0 - 4000.0).abs() < 1e-6 && (v.t1() - 5000.0).abs() < 1e-6);
    // on another time base: from a marker at 3000
    s.apply(Command::AddMarker {
        t: Some(3000),
        name: None,
    })
    .unwrap();
    let m = s.doc.as_ref().unwrap().markers.iter().next().unwrap().id;
    s.apply(Command::SetTimeBase(TimeBase::Marker(m))).unwrap();
    s.apply(Command::ViewTimeText("-1ms..1ms".into())).unwrap();
    let v = s.view().vp;
    assert!((v.t0 - 2000.0).abs() < 1e-6 && (v.t1() - 4000.0).abs() < 1e-6);
    // the view as text goes back to the same view
    let text = s.view_time_text();
    s.apply(Command::Fit).unwrap();
    s.apply(Command::ViewTimeText(text.clone())).unwrap();
    let v = s.view().vp;
    assert!(
        (v.t0 - 2000.0).abs() < 1e-3 && (v.t1() - 4000.0).abs() < 1e-3,
        "{text} {v:?}"
    );
    // what is refused leaves the view
    let before = s.view().vp;
    assert!(s.apply(Command::ViewTimeText("soon".into())).is_err());
    assert!(s.apply(Command::ViewTimeText("2ms..1ms".into())).is_err());
    assert!(s.apply(Command::ViewTimeText("-10ms..-9ms".into())).is_err());
    assert!(s.apply(Command::ViewTimeText("0us".into())).is_err());
    assert_eq!(s.view().vp, before);
    // the palette's id asks the frontend for its field
    assert_eq!(s.command_for("view.time"), Some(Command::Ui(UiAction::FocusViewTime)));
}

#[test]
fn times_typed_parse() {
    assert_eq!(parse_secs("1.5ms", false), Some(1.5e-3));
    assert_eq!(parse_secs(" 250 ns ", false), Some(250e-9));
    assert_eq!(parse_secs("2µs", false), Some(2e-6));
    assert_eq!(parse_secs("1e-3", false), Some(1e-3));
    assert_eq!(parse_secs("1e-3 s", false), Some(1e-3));
    assert_eq!(parse_secs("3", false), Some(3.0));
    assert_eq!(parse_secs("-0.5 ms", false), Some(-0.5e-3));
    assert_eq!(parse_secs("1 min", false), None);
    assert_eq!(parse_secs("09:30:01.5", true), Some(9.0 * 3600.0 + 30.0 * 60.0 + 1.5));
    assert_eq!(parse_secs("09:30", true), Some(9.0 * 3600.0 + 30.0 * 60.0));
    assert_eq!(parse_secs("09:30", false), None);
    assert_eq!(parse_span("1ms..2ms", false), Ok((Some(1e-3), Some(2e-3), None)));
    assert_eq!(parse_span("1e+3ns", false), Ok((None, None, Some(1e-6))));
    assert_eq!(parse_span("1ms+1e+3ns", false), Ok((Some(1e-3), None, Some(1e-6))));
    assert_eq!(parse_span("..2", false), Ok((None, Some(2.0), None)));
    assert!(parse_span("..", false).is_err());
}
