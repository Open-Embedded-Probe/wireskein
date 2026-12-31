//! The measurements' quantities and limits, the delay between two lines and the pattern in stages, driven by
//! commands; each checked against values worked out by hand or a plain loop over the same changes.

use std::sync::Arc;
use wireskein_view::analog::AnalogLine;
use wireskein_view::command::Command;
use wireskein_view::delay::{DelayCmd, EdgeSel};
use wireskein_view::document::{Document, Source};
use wireskein_view::job::JobKind;
use wireskein_view::limits::{Limit, MeasureSetup, Quantity};
use wireskein_view::overview::MarkKind;
use wireskein_view::pattern::{Edge, Level, PatternCmd};
use wireskein_view::stats::{MeasureCmd, Scope};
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

fn bytes_of(cap: &wireskein_io::Capture) -> Vec<u8> {
    let mut out = std::io::Cursor::new(vec![]);
    wireskein_io::write::write_wireskein_to(&mut out, cap, &[]).unwrap();
    out.into_inner()
}

/// clk: a period of 20 ticks over 10,000; g: pulses 3000–3100, a 2-tick glitch at 5000, 7000–7400.
fn clock_and_glitch() -> wireskein_io::Capture {
    let clk: Vec<Tick> = (1..1000).map(|k| k * 10).collect();
    let g = vec![3000, 3100, 5000, 5002, 7000, 7400];
    capture(10_000, vec![line("clk", 0, clk), line("g", 0, g)])
}

fn measure(c: MeasureCmd) -> Command {
    Command::Measure(c)
}

#[test]
fn limits_mark_failures_to_step_through() {
    let mut s = open(doc(clock_and_glitch()));
    s.apply(measure(MeasureCmd::On(true))).unwrap();
    s.apply(measure(MeasureCmd::Scope(Scope::Whole))).unwrap();
    // a high pulse at least 10 µs: the glitch fails, the two others pass
    s.apply(measure(MeasureCmd::LimitText {
        line: "g".into(),
        quantity: Quantity::High,
        min: "10us".into(),
        max: "".into(),
    }))
    .unwrap();
    // the clock's frequency 49 to 51 kHz passes; at most 10 edges fails, once over the range
    s.apply(measure(MeasureCmd::Limit {
        line: "clk".into(),
        quantity: Quantity::Frequency,
        limit: Some(Limit {
            min: Some(49e3),
            max: Some(51e3),
        }),
    }))
    .unwrap();
    s.apply(measure(MeasureCmd::Limit {
        line: "clk".into(),
        quantity: Quantity::Edges,
        limit: Some(Limit {
            min: None,
            max: Some(10.0),
        }),
    }))
    .unwrap();
    let t = s.measures.table.as_ref().unwrap();
    let c = t.check("g", Quantity::High).unwrap();
    assert_eq!((c.checked, c.failed), (3, 1));
    assert!(t.check("clk", Quantity::Frequency).unwrap().pass());
    assert!(!t.check("clk", Quantity::Edges).unwrap().pass());
    assert_eq!(t.fails_total, 2);
    // in time: the edges' over the range (shown at its start), then the glitch
    assert_eq!(
        t.fails
            .iter()
            .map(|f| (f.line.as_str(), f.quantity, f.t0, f.t1))
            .collect::<Vec<_>>(),
        vec![("clk", Quantity::Edges, 0, 10_000), ("g", Quantity::High, 5000, 5002)]
    );
    assert!((t.fails[1].value - 2e-6).abs() < 1e-15);
    assert_eq!(t.fails[0].value, 999.0);
    // the panel: the rows' limits and verdicts
    let v = s.measure_view();
    assert_eq!((v.fails, v.fails_total, v.limits), (2, 2, true));
    let g = v.lines.iter().find(|l| l.name == "g").unwrap();
    let high = g
        .stats
        .iter()
        .find(|r| r.check.quantity == Some(Quantity::High))
        .unwrap();
    assert_eq!((high.check.fail, high.check.failed), (Some(true), 1));
    assert_eq!(high.check.limit, "≥ 10.0000 µs");
    let clk = v.lines.iter().find(|l| l.name == "clk").unwrap();
    let k = clk
        .value_checks
        .iter()
        .position(|c| c.quantity == Some(Quantity::Frequency))
        .unwrap();
    assert_eq!(clk.value_checks[k].fail, Some(false));
    assert_eq!(clk.values[k].0, "Frequency");
    let q = clk
        .quantities
        .iter()
        .find(|q| q.quantity == Quantity::Frequency)
        .unwrap();
    assert_eq!((q.min.as_str(), q.max.as_str()), ("49.0000 kHz", "51.0000 kHz"));
    // the minimap marks them
    let o = s.overview(1000).unwrap();
    assert_eq!(o.marks.iter().filter(|m| m.kind == MarkKind::Limit).count(), 2);

    // stepped through: the glitch with the cursors on its edges, then round to the edges' (the cursor A only)
    s.apply(measure(MeasureCmd::ShowFail(1))).unwrap();
    assert_eq!(s.cursors, [Some(5000), Some(5002)]);
    let vp = s.view().vp;
    assert!(vp.t0 <= 5000.0 && vp.t1() >= 5002.0);
    s.apply(measure(MeasureCmd::NextFail)).unwrap();
    assert_eq!((s.measures.cur_fail, s.cursors), (Some(0), [Some(0), None]));
    s.apply(measure(MeasureCmd::PrevFail)).unwrap();
    assert_eq!(s.measures.cur_fail, Some(1));
    assert!(s.measure_view().fail.unwrap().starts_with("g High width: 2.0000 µs @ "));
    // from the view's centre with none gone to yet
    s.measures.cur_fail = None;
    s.apply(Command::ShowRange { t0: 3500.0, t1: 4500.0 }).unwrap();
    s.apply(measure(MeasureCmd::NextFail)).unwrap();
    assert_eq!(s.measures.cur_fail, Some(1));

    // a limit let go: no failure of it
    s.apply(measure(MeasureCmd::Limit {
        line: "clk".into(),
        quantity: Quantity::Edges,
        limit: None,
    }))
    .unwrap();
    assert_eq!(s.measures.table.as_ref().unwrap().fails.len(), 1);
    // the one gone to is found again in the new table
    assert_eq!(s.measures.cur_fail, Some(0));
    // refused: a quantity the line has not, a value not one, a minimum above the maximum, a line not there
    for bad in [
        MeasureCmd::Limit {
            line: "g".into(),
            quantity: Quantity::Rise,
            limit: Some(Limit {
                min: Some(1.0),
                max: None,
            }),
        },
        MeasureCmd::LimitText {
            line: "g".into(),
            quantity: Quantity::High,
            min: "ten".into(),
            max: "".into(),
        },
        MeasureCmd::LimitText {
            line: "g".into(),
            quantity: Quantity::High,
            min: "2ms".into(),
            max: "1ms".into(),
        },
        MeasureCmd::Show {
            line: "nope".into(),
            quantity: Quantity::High,
            on: false,
        },
    ] {
        assert!(s.apply(measure(bad)).is_err());
    }
    // a duty within 40 to 60 % on every cycle
    s.apply(measure(MeasureCmd::LimitText {
        line: "clk".into(),
        quantity: Quantity::Duty,
        min: "40 %".into(),
        max: "60%".into(),
    }))
    .unwrap();
    let c = s
        .measures
        .table
        .as_ref()
        .unwrap()
        .check("clk", Quantity::Duty)
        .unwrap()
        .clone();
    assert_eq!((c.checked, c.failed), (499, 0));
    // the scope: the view over the glitch only
    s.apply(measure(MeasureCmd::Scope(Scope::View))).unwrap();
    s.apply(Command::ShowRange { t0: 0.0, t1: 4000.0 }).unwrap();
    assert!(s.measures.table.as_ref().unwrap().fails.is_empty());
    s.apply(Command::ShowRange { t0: 4000.0, t1: 6000.0 }).unwrap();
    assert_eq!(s.measures.table.as_ref().unwrap().fails.len(), 1);
}

#[test]
fn quantities_shown_by_line() {
    let mut s = open(doc(clock_and_glitch()));
    s.apply(measure(MeasureCmd::On(true))).unwrap();
    s.apply(measure(MeasureCmd::Show {
        line: "clk".into(),
        quantity: Quantity::Duty,
        on: false,
    }))
    .unwrap();
    s.apply(measure(MeasureCmd::Show {
        line: "clk".into(),
        quantity: Quantity::Edges,
        on: false,
    }))
    .unwrap();
    let v = s.measure_view();
    let clk = v.lines.iter().find(|l| l.name == "clk").unwrap();
    let qs: Vec<Quantity> = clk.stats.iter().filter_map(|r| r.check.quantity).collect();
    assert_eq!(qs, vec![Quantity::Period, Quantity::High, Quantity::Low]);
    assert_eq!(clk.values.len(), 2);
    assert_eq!(clk.values.len(), clk.value_checks.len());
    assert!(
        !clk.quantities
            .iter()
            .find(|q| q.quantity == Quantity::Duty)
            .unwrap()
            .shown
    );
    // g still shows all
    let g = v.lines.iter().find(|l| l.name == "g").unwrap();
    assert_eq!(g.stats.len(), 4);
    assert_eq!(
        s.measures.setup.line("clk").unwrap().show,
        Some(vec![
            Quantity::Frequency,
            Quantity::HighShare,
            Quantity::Period,
            Quantity::High,
            Quantity::Low
        ])
    );
    // all again: the line's setup holds nothing and goes
    s.apply(measure(MeasureCmd::Shown {
        line: "clk".into(),
        quantities: None,
    }))
    .unwrap();
    assert!(s.measures.setup.is_empty());
    // an analog line's quantities
    let mut d = doc(capture(10_000, vec![line("clk", 0, vec![5])]));
    d.analog.push(AnalogLine::new("A0", "V", 0.0, 1.0, trapezoid(100)));
    let mut s = open(d);
    s.apply(measure(MeasureCmd::On(true))).unwrap();
    s.apply(measure(MeasureCmd::Scope(Scope::Whole))).unwrap();
    s.apply(measure(MeasureCmd::Shown {
        line: "A0".into(),
        quantities: Some(vec![Quantity::Max, Quantity::Rise, Quantity::HighShare]),
    }))
    .unwrap();
    // (a digital quantity left out)
    assert_eq!(
        s.measures.setup.line("A0").unwrap().show,
        Some(vec![Quantity::Max, Quantity::Rise])
    );
    let v = s.measure_view();
    let a = v.lines.iter().find(|l| l.name == "A0").unwrap();
    // the samples and levels always, the max; the rise
    assert_eq!(
        a.values.iter().map(|x| x.0.as_str()).collect::<Vec<_>>(),
        vec!["Samples", "Max", "Levels"]
    );
    assert_eq!(a.stats.len(), 1);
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
fn analog_limits() {
    let mut d = doc(capture(10_000, vec![line("clk", 0, vec![5])]));
    d.analog.push(AnalogLine::new("A0", "V", 0.0, 1.0, trapezoid(100)));
    let mut s = open(d);
    s.apply(measure(MeasureCmd::On(true))).unwrap();
    s.apply(measure(MeasureCmd::Scope(Scope::Whole))).unwrap();
    // the maximum at most 900 mV: fails at its first sample (the first top of the trapezoid)
    s.apply(measure(MeasureCmd::LimitText {
        line: "A0".into(),
        quantity: Quantity::Max,
        min: "".into(),
        max: "900 mV".into(),
    }))
    .unwrap();
    // a rise of at most 5 µs (each is 8): every one fails, on its own stretch
    s.apply(measure(MeasureCmd::LimitText {
        line: "A0".into(),
        quantity: Quantity::Rise,
        min: "".into(),
        max: "5us".into(),
    }))
    .unwrap();
    let t = s.measures.table.as_ref().unwrap();
    let max = t.fails.iter().find(|f| f.quantity == Quantity::Max).unwrap();
    assert_eq!((max.at, max.value), (50, 1.0));
    let c = t.check("A0", Quantity::Rise).unwrap();
    assert_eq!((c.checked, c.failed), (100, 100));
    let rises: Vec<_> = t.fails.iter().filter(|f| f.quantity == Quantity::Rise).collect();
    assert_eq!(rises.len(), 100);
    // the first ramp: 0.1 at tick 41, 0.9 at tick 49
    assert_eq!((rises[0].t0, rises[0].t1), (41, 49));
    assert!((rises[0].value - 8e-6).abs() < 1e-9);
    // sorted in time
    assert!(t.fails.windows(2).all(|w| w[0].at <= w[1].at));
}

#[test]
fn limits_kept_in_the_file() {
    let cap = clock_and_glitch();
    let mut s = Session::new();
    s.apply(Command::OpenBytes {
        name: "a.wireskein".into(),
        bytes: bytes_of(&cap),
        part: 0,
    })
    .unwrap();
    run_jobs(&mut s);
    s.apply(measure(MeasureCmd::LimitText {
        line: "g".into(),
        quantity: Quantity::High,
        min: "10us".into(),
        max: "".into(),
    }))
    .unwrap();
    s.apply(measure(MeasureCmd::Show {
        line: "clk".into(),
        quantity: Quantity::Duty,
        on: false,
    }))
    .unwrap();
    let setup = s.measures.setup.clone();
    let Outcome::File { bytes, .. } = s.apply(Command::SaveMarkers).unwrap() else {
        panic!("no file")
    };
    let e = wireskein_io::wsk::entry(&bytes[..], "view/measures.json").unwrap();
    let v: serde_json::Value = serde_json::from_slice(&e).unwrap();
    assert_eq!(v["format"], "wireskein-view-measures/1");
    assert_eq!(v["measures"]["lines"]["g"]["limits"]["high"]["min"], 1e-5);
    assert_eq!(v["measures"]["lines"]["clk"]["show"][0], "edges");
    // read back when opened again
    let mut s2 = Session::new();
    s2.apply(Command::OpenBytes {
        name: "a.wireskein".into(),
        bytes: bytes.to_vec(),
        part: 0,
    })
    .unwrap();
    assert_eq!(s2.measures.setup, setup);
    // another recording of the same lines keeps them; one of other lines starts with none
    s2.open(doc(clock_and_glitch()));
    assert_eq!(s2.measures.setup, setup);
    s2.open(doc(capture(100, vec![line("x", 0, vec![5])])));
    assert_eq!(s2.measures.setup, MeasureSetup::default());
}

/// A limit or a hint changed by the user is asked about before the recording is let go, as a marker is; what a
/// recording only took over from the one before, and which quantities the table shows, are not. Saved, given back
/// as not kept, let go.
#[test]
fn changed_limits_and_hints_are_unsaved() {
    use wireskein_view::session::{Answer, Reason};
    let open = |s: &mut Session, name: &str, bytes: Vec<u8>| {
        s.apply(Command::OpenBytes {
            name: name.into(),
            bytes,
            part: 0,
        })
        .unwrap();
        run_jobs(s);
    };
    let limit = |min: &str| {
        measure(MeasureCmd::LimitText {
            line: "g".into(),
            quantity: Quantity::High,
            min: min.into(),
            max: "".into(),
        })
    };
    let hint = || {
        Command::AddHint(
            wireskein_view::hints::from_analyze(&serde_json::json!({"reject": [{"protocol": "uart", "lines": ["g"]}]}))
                .remove(0),
        )
    };
    let mut s = Session::new();
    s.ask_unsaved = true;
    open(&mut s, "a.wireskein", bytes_of(&clock_and_glitch()));
    assert!(s.unsaved().is_none());
    // what the table shows is a way of looking
    s.apply(measure(MeasureCmd::Show {
        line: "clk".into(),
        quantity: Quantity::Duty,
        on: false,
    }))
    .unwrap();
    assert!(s.unsaved().is_none());
    s.apply(limit("10us")).unwrap();
    let u = s.unsaved().unwrap();
    assert!(u.settings && !u.markers && !u.notes && !u.capture);
    // asked about; cancelled, all as it was
    s.apply(Command::Close).unwrap();
    assert_eq!(s.confirm().unwrap().reason, Reason::Unsaved);
    s.apply(Command::Unsaved(Answer::Cancel)).unwrap();
    assert!(s.doc.is_some() && s.unsaved().is_some());
    // saved: no longer; not kept by the frontend: again, and no marker is said to have changed
    let Outcome::File { bytes, .. } = s.apply(Command::SaveMarkers).unwrap() else {
        panic!("no file")
    };
    assert!(s.unsaved().is_none());
    s.doc.as_mut().unwrap().unkeep();
    let u = s.unsaved().unwrap();
    assert!(u.settings && !u.markers);
    s.apply(Command::SaveMarkers).unwrap();
    // the same limit again changes nothing; another does
    s.apply(limit("10us")).unwrap();
    assert!(s.unsaved().is_none());
    s.apply(limit("20us")).unwrap();
    assert!(s.unsaved().unwrap().settings);
    // the question's own save
    s.apply(Command::Close).unwrap();
    let r = s.apply(Command::Unsaved(Answer::Save { path: None })).unwrap();
    assert!(matches!(r, Outcome::File { .. }) && s.doc.is_none());

    // opened with limits in its file, and another of the same lines after it: nothing was changed here
    let mut s = Session::new();
    s.ask_unsaved = true;
    open(&mut s, "a.wireskein", bytes.to_vec());
    assert!(!s.measures.setup.is_empty() && s.unsaved().is_none());
    open(&mut s, "b.wireskein", bytes_of(&clock_and_glitch()));
    assert!(!s.measures.setup.is_empty() && s.unsaved().is_none());
    // a hint, let go
    s.apply(hint()).unwrap();
    assert!(s.unsaved().unwrap().settings);
    s.apply(Command::Close).unwrap();
    s.apply(Command::Unsaved(Answer::Discard)).unwrap();
    assert!(s.doc.is_none());
}

/// A file read again from its disk keeps the setup the user changed: nothing to ask, and still unsaved after it.
#[cfg(feature = "native")]
#[test]
fn a_reload_keeps_the_limits_and_does_not_ask_about_them() {
    let dir = std::env::temp_dir().join(format!("wireskein-view-settings-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.wireskein");
    wireskein_io::write::write(&path, &clock_and_glitch(), &[]).unwrap();
    let mut s = Session::new();
    s.ask_unsaved = true;
    s.apply(Command::OpenPath {
        path: path.to_string_lossy().into(),
        part: 0,
    })
    .unwrap();
    s.apply(measure(MeasureCmd::LimitText {
        line: "g".into(),
        quantity: Quantity::High,
        min: "10us".into(),
        max: "".into(),
    }))
    .unwrap();
    let setup = s.measures.setup.clone();
    s.apply(Command::Reload).unwrap();
    assert!(s.confirm().is_none());
    assert_eq!(s.measures.setup, setup);
    assert!(s.unsaved().unwrap().settings);
    s.apply(Command::SaveMarkers).unwrap();
    assert!(s.unsaved().is_none());
    std::fs::remove_dir_all(&dir).ok();
}

/// clk rises at 50 + 100 k and falls at 100 k (k ≥ 1) over 1000 ticks; d changes at 120, 140, 250, 330.
fn clock_and_data() -> wireskein_io::Capture {
    let clk: Vec<Tick> = (0..20).map(|k| 50 + 50 * k).collect();
    capture(1000, vec![line("clk", 0, clk), line("d", 0, vec![120, 140, 250, 330])])
}

fn delays(s: &mut Session, from: &str, fe: EdgeSel, to: &str, te: EdgeSel) {
    s.apply(Command::Delays(DelayCmd::From {
        line: Some(from.into()),
        edge: fe,
    }))
    .unwrap();
    s.apply(Command::Delays(DelayCmd::To {
        line: Some(to.into()),
        edge: te,
    }))
    .unwrap();
}

fn rows(s: &Session) -> Vec<(Tick, Tick)> {
    s.delays
        .table
        .as_ref()
        .unwrap()
        .rows
        .iter()
        .map(|r| (r.from, r.to))
        .collect()
}

#[test]
fn delay_between_two_lines() {
    let mut s = open(doc(clock_and_data()));
    // nothing until both lines are chosen
    s.apply(Command::Delays(DelayCmd::From {
        line: Some("d".into()),
        edge: EdgeSel::Any,
    }))
    .unwrap();
    assert!(s.delays.table.is_none());
    // setup: each change of d to the clock's next rising edge (the same tick counts: 0)
    delays(&mut s, "d", EdgeSel::Any, "clk", EdgeSel::Rising);
    assert_eq!(rows(&s), vec![(120, 150), (140, 150), (250, 250), (330, 350)]);
    let t = s.delays.table.as_ref().unwrap();
    assert_eq!((t.stat.n, t.stat.min, t.stat.max, t.stat.mean), (4, 0.0, 30.0, 15.0));
    assert_eq!(t.unmatched, 0);
    assert_eq!(t.hist.bins.iter().sum::<u64>() + t.hist.below + t.hist.above, 4);
    // a setup time of 15 µs: two fail
    s.apply(Command::Delays(DelayCmd::LimitText {
        min: "15us".into(),
        max: "".into(),
    }))
    .unwrap();
    assert_eq!(s.delays.table.as_ref().unwrap().fails, 2);
    let v = s.delay_view().unwrap();
    assert_eq!((v.n, v.fails, v.limit.as_str()), (4, 2, "≥ 15.0000 µs"));
    assert_eq!(v.title, "d ↕ → clk ↑");
    let r = s.delay_rows(0, 10);
    assert_eq!(
        r.iter().map(|r| r.fail).collect::<Vec<_>>(),
        vec![false, true, true, false]
    );
    assert_eq!(r[0].delay, "30.0000 µs");
    // stepped through the failures: the cursors on both edges
    s.apply(Command::Delays(DelayCmd::NextFail)).unwrap();
    assert_eq!((s.delays.shown, s.cursors), (Some(1), [Some(140), Some(150)]));
    s.apply(Command::Delays(DelayCmd::NextFail)).unwrap();
    assert_eq!(s.delays.shown, Some(2));
    assert!(s.apply(Command::Delays(DelayCmd::NextFail)).is_err());

    // hold: the clock's rising edge to d's next change; the rises after d's last change unmatched
    delays(&mut s, "clk", EdgeSel::Rising, "d", EdgeSel::Any);
    assert_eq!(rows(&s), vec![(50, 120), (150, 250), (250, 250)]);
    assert_eq!(s.delays.table.as_ref().unwrap().unmatched, 7);
    // one line to itself: rising to falling is the high width (the edge itself never its own next)
    s.apply(Command::Delays(DelayCmd::Limit(None))).unwrap();
    delays(&mut s, "clk", EdgeSel::Rising, "clk", EdgeSel::Falling);
    let t = s.delays.table.as_ref().unwrap();
    assert_eq!((t.stat.n, t.stat.min, t.stat.max, t.unmatched), (9, 50.0, 50.0, 1));
    delays(&mut s, "clk", EdgeSel::Rising, "clk", EdgeSel::Rising);
    assert_eq!(s.delays.table.as_ref().unwrap().stat.mean, 100.0);
    // the selection only
    s.apply(Command::Delays(DelayCmd::Scope(Scope::Selection))).unwrap();
    assert!(s.delays.table.is_none());
    s.apply(Command::SelectRange { t0: 0, t1: 300 }).unwrap();
    assert_eq!(rows(&s), vec![(50, 150), (150, 250)]);
    assert!(
        s.apply(Command::Delays(DelayCmd::To {
            line: Some("nope".into()),
            edge: EdgeSel::Any
        }))
        .is_err()
    );
}

/// The delays of A's edges to B's next by a plain loop.
fn naive_delays(a: &[Tick], a0: u8, fe: EdgeSel, b: &[Tick], b0: u8, te: EdgeSel) -> Vec<(Tick, Tick)> {
    let edges = |e: &[Tick], l0: u8, sel: EdgeSel| -> Vec<Tick> {
        let mut l = l0;
        e.iter()
            .filter(|_| {
                l ^= 1;
                sel.takes(l)
            })
            .copied()
            .collect()
    };
    let (ea, eb) = (edges(a, a0, fe), edges(b, b0, te));
    ea.iter()
        .filter_map(|&t| {
            let k = eb.partition_point(|&x| x < t);
            eb.get(k).map(|&x| (t, x))
        })
        .collect()
}

#[test]
fn delays_over_many_changes_as_a_job() {
    // A: a clock of 7-tick halves; B: changes at a varying pace (150,000 each)
    let a: Vec<Tick> = (1..=150_000).map(|k| k * 7).collect();
    let mut b = vec![];
    let mut t = 0;
    for k in 0..150_000 {
        t += 3 + (k * 7919 % 11);
        b.push(t);
    }
    let n = (*a.last().unwrap()).max(t) + 10;
    // (its analysis not run: only the lines are read)
    let mut s = Session::new();
    s.open(doc(capture(n, vec![line("a", 0, a.clone()), line("b", 1, b.clone())])));
    s.apply(Command::CancelAllJobs).unwrap();
    delays(&mut s, "a", EdgeSel::Falling, "b", EdgeSel::Rising);
    assert!(s.delays.job.is_some());
    assert!(s.jobs().iter().any(|j| j.kind == JobKind::Delays));
    run_jobs(&mut s);
    let want = naive_delays(&a, 0, EdgeSel::Falling, &b, 1, EdgeSel::Rising);
    assert_eq!(rows(&s), want);
    let t = s.delays.table.as_ref().unwrap();
    assert_eq!(t.stat.n as usize, want.len());
    assert_eq!(t.hist.bins.iter().sum::<u64>() + t.hist.below + t.hist.above, t.stat.n);
    // (the done job not kept in the list)
    assert!(!s.jobs().iter().any(|j| j.kind == JobKind::Delays));
}

fn pattern(c: PatternCmd) -> Command {
    Command::Pattern(c)
}

#[test]
fn pattern_in_stages() {
    // a rises at 100, 300, 500, 700; b at 150, 320, 900
    let a = vec![100, 110, 300, 310, 500, 510, 700, 710];
    let b = vec![150, 160, 320, 330, 900, 910];
    let mut s = open(doc(capture(1000, vec![line("a", 0, a), line("b", 0, b)])));
    s.apply(pattern(PatternCmd::Term {
        line: "a".into(),
        level: Level::X,
        edge: Edge::Rising,
    }))
    .unwrap();
    s.apply(pattern(PatternCmd::AddStage)).unwrap();
    s.apply(pattern(PatternCmd::StageTerm {
        stage: 0,
        line: "b".into(),
        level: Level::X,
        edge: Edge::Rising,
    }))
    .unwrap();
    // at any time later: sequences that do not overlap (700 falls inside 500's)
    s.apply(pattern(PatternCmd::Run)).unwrap();
    run_jobs(&mut s);
    let f = s.pattern.found.as_ref().unwrap();
    assert_eq!(
        f.hits
            .iter()
            .map(|h| h.at)
            .zip(f.ends.iter().copied())
            .collect::<Vec<_>>(),
        vec![(100, 150), (300, 320), (500, 900)]
    );
    // within 60 µs of the stage before
    s.apply(pattern(PatternCmd::StageWithin {
        stage: 0,
        within: Some(60e-6),
    }))
    .unwrap();
    s.apply(pattern(PatternCmd::Run)).unwrap();
    run_jobs(&mut s);
    let f = s.pattern.found.as_ref().unwrap();
    assert_eq!(f.ends, vec![150, 320]);
    assert_eq!((f.hits[1].t0, f.hits[1].t1, f.count), (300, 320, 2));
    // a hit shown: the cursors on its first and last stage
    s.apply(pattern(PatternCmd::Show(1))).unwrap();
    assert_eq!(s.cursors, [Some(300), Some(320)]);
    // three stages: a, b, then a falling within 200 µs
    s.apply(pattern(PatternCmd::AddStage)).unwrap();
    s.apply(pattern(PatternCmd::StageTerm {
        stage: 1,
        line: "a".into(),
        level: Level::X,
        edge: Edge::Falling,
    }))
    .unwrap();
    s.apply(pattern(PatternCmd::StageWithin {
        stage: 1,
        within: Some(200e-6),
    }))
    .unwrap();
    s.apply(pattern(PatternCmd::Run)).unwrap();
    run_jobs(&mut s);
    // 100 → 150 → 310; 300 is inside it; none after
    assert_eq!(s.pattern.found.as_ref().unwrap().ends, vec![310]);
    // an empty stage refused, a stage not there refused; removed, then cleared
    s.apply(pattern(PatternCmd::AddStage)).unwrap();
    assert!(s.apply(pattern(PatternCmd::Run)).unwrap_err().starts_with("stage 4"));
    assert!(s.apply(pattern(PatternCmd::RemoveStage(7))).is_err());
    s.apply(pattern(PatternCmd::RemoveStage(2))).unwrap();
    assert_eq!(s.pattern.stages.len(), 2);
    s.apply(pattern(PatternCmd::Clear)).unwrap();
    assert!(s.pattern.stages.is_empty());
}
