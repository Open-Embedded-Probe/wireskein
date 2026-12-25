//! The measurements table's items of one's own (`custom`): expressions over the range and on each cycle, checked
//! against limits, refused when they do not read, kept with the recording, and a provider put beside the
//! expressions'. Each checked against values worked out by hand.

use std::sync::Arc;
use wireskein_view::analog::AnalogLine;
use wireskein_view::command::Command;
use wireskein_view::custom::{Custom, CustomStats, Known, MeasureProvider, Prepared};
use wireskein_view::document::{Document, Source};
use wireskein_view::limits::{Limit, Quantity};
use wireskein_view::stats::{LineStats, MeasureCmd, Scope};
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

/// A recording at 1 MHz (a tick a µs) of 10,000 ticks: clk a period of 20 ticks (rising at 10, 30, ...), d the
/// same 3 ticks later; A0 a trapezoid between 0 and 1 V (a period of 100 samples), I0 0.5 A, a sample a tick.
fn session() -> Session {
    let clk: Vec<Tick> = (1..1000).map(|k| k * 10).collect();
    let d: Vec<Tick> = clk.iter().map(|t| t + 3).filter(|&t| t < 10_000).collect();
    let part = wireskein_io::Part {
        part: 0,
        parts: None,
        ticks: 10_000,
        tick0: Some(0),
        meta: Default::default(),
        lines: vec![line("clk", 0, clk), line("d", 0, d)],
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
    let mut doc = Document::from_capture(cap.clone(), "test", Source::Memory(Arc::new(cap)), 0, &[], &[]).unwrap();
    let mut tz = vec![];
    for _ in 0..100 {
        tz.extend(std::iter::repeat_n(0.0, 40));
        tz.extend((0..10).map(|k| k as f32 / 10.0));
        tz.extend(std::iter::repeat_n(1.0, 40));
        tz.extend((0..10).map(|k| 1.0 - k as f32 / 10.0));
    }
    doc.analog.push(AnalogLine::new("A0", "V", 0.0, 1.0, tz));
    doc.analog.push(AnalogLine::new("I0", "A", 0.0, 1.0, vec![0.5; 10_000]));
    let mut s = Session::new();
    s.open(doc);
    s.apply(Command::Resize { width: 1000.0 }).unwrap();
    s.apply(Command::Fit).unwrap();
    s.apply(Command::Measure(MeasureCmd::On(true))).unwrap();
    s.apply(Command::Measure(MeasureCmd::Scope(Scope::Whole))).unwrap();
    while s.step_jobs(1 << 12) {}
    s
}

fn item(name: &str, expr: &str, each: Option<&str>) -> Custom {
    Custom {
        name: name.into(),
        expr: expr.into(),
        unit: String::new(),
        each: each.map(Into::into),
        provider: "expr".into(),
    }
}

fn add(s: &mut Session, c: Custom) {
    s.apply(Command::Measure(MeasureCmd::Custom(c))).unwrap();
    while s.step_jobs(1 << 12) {}
}

fn row<'a>(s: &'a Session, name: &str) -> (&'a str, &'a CustomStats) {
    let t = s.measures.table.as_ref().expect("a table");
    match t.lines.iter().find(|l| l.0 == name) {
        Some((_, unit, LineStats::Custom(c))) => (unit, c),
        _ => panic!("no item {name}"),
    }
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * b.abs().max(1.0)
}

#[test]
fn items_over_the_range() {
    let mut s = session();
    add(&mut s, item("P", "mean(A0 * I0)", None));
    add(&mut s, item("Q", "area(I0)", None));
    add(&mut s, item("duty", "high(clk) / span", None));
    add(&mut s, item("f2", "clk.frequency * 2", None));
    add(&mut s, item("pp", "max(A0) - min(A0)", None));
    let (unit, p) = row(&s, "P");
    // the trapezoid's mean is 0.5 V, times 0.5 A; the unit from the lines'
    assert_eq!(unit, "V·A");
    assert!(!p.each && p.error.is_none() && p.value.n == 1, "{p:?}");
    assert!(near(p.value.mean, 0.25), "{}", p.value.mean);
    // 0.5 A over 10,000 µs
    let (unit, q) = row(&s, "Q");
    assert_eq!(unit, "A·s");
    assert!(near(q.value.mean, 0.005), "{}", q.value.mean);
    // high 10 of every 20 ticks from 10 to the end, so 5000 of 10,000
    let (unit, d) = row(&s, "duty");
    assert_eq!(unit, "");
    assert!(near(d.value.mean, 0.5), "{}", d.value.mean);
    let (unit, f) = row(&s, "f2");
    assert_eq!(unit, "Hz");
    assert!(near(f.value.mean, 100_000.0), "{}", f.value.mean);
    assert!(near(row(&s, "pp").1.value.mean, 1.0));
    // the table's view: a row each, in the order kept, after the lines
    let v = s.measure_view();
    let names: Vec<&str> = v.lines.iter().map(|l| l.name.as_str()).collect();
    // (A0_d: the trapezoid is a digital signal, a digital line made of it as the recording is opened)
    assert_eq!(names, ["clk", "d", "A0_d", "A0", "I0", "P", "Q", "duty", "f2", "pp"]);
    let l = v.lines.iter().find(|l| l.name == "P").unwrap();
    assert_eq!(l.custom.as_ref().unwrap().expr, "mean(A0 * I0)");
    assert_eq!(l.values[0].1, "250.0000 mV·A");
    assert_eq!(l.quantities.len(), 1);
    // the same once from the API's measure
    let t = s.measure_once((0, 5000), None).unwrap();
    let Some((_, _, LineStats::Custom(q))) = t.lines.iter().find(|l| l.0 == "Q") else {
        panic!()
    };
    assert!(near(q.value.mean, 0.0025), "{}", q.value.mean);
}

#[test]
fn items_on_each_cycle_and_their_limits() {
    let mut s = session();
    add(&mut s, item("delay", "first_rise(d)", Some("clk")));
    add(&mut s, item("duty", "high(clk) / span", Some("clk")));
    let periods = match &s.measures.table.as_ref().unwrap().lines[0].2 {
        LineStats::Digital(d) => d.period.n,
        _ => panic!(),
    };
    let (unit, c) = row(&s, "delay");
    assert_eq!(unit, "s");
    assert!(c.each && c.error.is_none());
    // a value each cycle (rising to rising, as every period's table), each 3 µs
    assert_eq!(c.windows, periods);
    assert_eq!(c.value.n, periods);
    assert!(near(c.value.mean, 3e-6) && c.value.sd < 1e-12, "{:?}", c.value);
    let duty = row(&s, "duty").1;
    assert!(
        near(duty.value.min, 0.5) && near(duty.value.max, 0.5),
        "{:?}",
        duty.value
    );
    // a limit: each cycle checked, each failure in time
    s.apply(Command::Measure(MeasureCmd::LimitText {
        line: "delay".into(),
        quantity: Quantity::Custom,
        min: String::new(),
        max: "2us".into(),
    }))
    .unwrap();
    while s.step_jobs(1 << 12) {}
    let t = s.measures.table.as_ref().unwrap();
    let c = t.check("delay", Quantity::Custom).unwrap();
    assert_eq!((c.checked, c.failed), (periods, periods));
    assert_eq!(t.fails.len() as u64, periods);
    let f = &t.fails[0];
    assert_eq!((f.t0, f.t1), (10, 30));
    assert!(near(f.value, 3e-6));
    // over the range: one value, one check
    add(&mut s, item("P", "mean(A0 * I0)", None));
    s.apply(Command::Measure(MeasureCmd::Limit {
        line: "P".into(),
        quantity: Quantity::Custom,
        limit: Some(Limit {
            min: None,
            max: Some(0.2),
        }),
    }))
    .unwrap();
    while s.step_jobs(1 << 12) {}
    let t = s.measures.table.as_ref().unwrap();
    let c = t.check("P", Quantity::Custom).unwrap();
    assert_eq!((c.checked, c.failed), (1, 1));
    let v = s.measure_view();
    let l = v.lines.iter().find(|l| l.name == "delay").unwrap();
    assert_eq!(l.stats.len(), 1);
    assert_eq!(l.stats[0].check.fail, Some(true));
    // taken away with its limit
    s.apply(Command::Measure(MeasureCmd::RemoveCustom("delay".into())))
        .unwrap();
    assert!(s.measures.setup.custom("delay").is_none());
    assert!(s.measures.setup.limit("delay", Quantity::Custom).is_none());
    assert!(
        s.apply(Command::Measure(MeasureCmd::RemoveCustom("delay".into())))
            .is_err()
    );
}

#[test]
fn items_on_each_cycle_of_an_analog_line() {
    let mut s = session();
    add(&mut s, item("m", "mean(A0)", Some("A0")));
    add(&mut s, item("T", "span", Some("A0")));
    add(&mut s, item("hi", "high(clk)", Some("A0")));
    // the trapezoid crosses its middle (0.5 V) rising once in each of its 100 periods of 100 samples, from the
    // first: 99 cycles, each 100 µs, its mean 0.5 V (a whole period), clk high 50 ticks of each 100
    let (unit, m) = row(&s, "m");
    assert_eq!(unit, "V");
    assert!(m.each && m.error.is_none(), "{m:?}");
    assert_eq!((m.windows, m.value.n), (99, 99));
    assert!(near(m.value.min, 0.5) && near(m.value.max, 0.5), "{:?}", m.value);
    let t = row(&s, "T").1;
    assert!(near(t.value.min, 100e-6) && near(t.value.max, 100e-6), "{:?}", t.value);
    assert!(near(row(&s, "hi").1.value.mean, 50e-6));
    // the cycles' crossings: the first sample past the middle (0.6 V at sample 46), so the windows [46, 146), ...
    let a = &s.doc.as_ref().unwrap().analog[0];
    let c = wireskein_view::stats::analog_cycles(a, (0, 10_000));
    assert_eq!(c.len(), 99);
    assert_eq!(c[0], (46, 146));
    // over half the range: its cycles only
    assert_eq!(wireskein_view::stats::analog_cycles(a, (0, 5000)).len(), 49);
    // a line with no swing: no cycle, no value
    add(&mut s, item("flat", "mean(I0)", Some("I0")));
    let f = row(&s, "flat").1;
    assert!(f.error.is_none() && f.windows == 0 && f.value.n == 0, "{f:?}");
}

#[test]
fn items_read_other_items() {
    let mut s = session();
    // read before it is there: refused; then in the order they ask, whatever order they are kept in
    let e = s
        .apply(Command::Measure(MeasureCmd::Custom(item("P2", "P * 2", None))))
        .unwrap_err();
    assert!(e.contains("no item P"), "{e}");
    add(&mut s, item("P", "mean(A0 * I0)", None));
    add(&mut s, item("P2", "P * 2", None));
    add(&mut s, item("P3", "1", None));
    add(&mut s, item("P", "mean(A0 * I0) + P3", None)); // P now reads P3, kept after it
    let e = s
        .apply(Command::Measure(MeasureCmd::Custom(item("P3", "P2 + 1", None))))
        .unwrap_err();
    assert_eq!(e, "P3: reads itself: P3 → P2 → P → P3");
    let (unit, p) = row(&s, "P");
    assert!(p.error.is_none() && near(p.value.mean, 1.25), "{p:?}");
    assert_eq!(unit, "V·A");
    let (unit, p2) = row(&s, "P2");
    assert!(near(p2.value.mean, 2.5), "{p2:?}");
    // its unit from the item's
    assert_eq!(unit, "V·A");
    // a reference to itself refused, and a line by its name alone
    for (c, why) in [
        (item("Q", "Q + 1", None), "Q: reads itself: Q → Q"),
        (item("Q", "A0 * 2", None), "A0: a line is read through a function"),
    ] {
        let e = s.apply(Command::Measure(MeasureCmd::Custom(c))).unwrap_err();
        assert!(e.contains(why), "{e} / {why}");
    }
    // on each cycle of the same line: the value of the same cycle; of another or over the range: its value over
    // the range
    add(&mut s, item("delay", "first_rise(d)", Some("clk")));
    add(
        &mut s,
        item("dd", "delay * 1000000 - first_rise(d) * 1000000", Some("clk")),
    );
    add(&mut s, item("m", "mean(A0) - delay * 0", Some("A0")));
    add(&mut s, item("dr", "delay", None));
    let dd = row(&s, "dd").1;
    assert!(dd.error.is_none() && dd.value.n > 400, "{dd:?}");
    assert!(dd.value.min.abs() < 1e-9 && dd.value.max.abs() < 1e-9, "{:?}", dd.value);
    assert!(near(row(&s, "m").1.value.mean, 0.5));
    assert!(near(row(&s, "dr").1.value.mean, 3e-6));
    // the rows in the order kept
    let t = s.measures.table.as_ref().unwrap();
    let names: Vec<&str> = t.lines.iter().map(|l| l.0.as_str()).skip(5).collect();
    assert_eq!(names, ["P", "P2", "P3", "delay", "dd", "m", "dr"]);
    // kept in a loop (from a recording): their rows say so; one reading an item not worked out says so
    let mut setup = s.measures.setup.clone();
    setup.custom = vec![
        item("a", "b + 1", None),
        item("b", "a + 1", None),
        item("c", "mean(B9)", None),
        item("e", "c", None),
    ];
    s.apply(Command::Measure(MeasureCmd::Setup(setup))).unwrap();
    while s.step_jobs(1 << 12) {}
    assert_eq!(
        row(&s, "a").1.error.as_deref(),
        Some("b: reads itself through other items")
    );
    // the other, worked out after it, reads one not worked out
    assert_eq!(row(&s, "b").1.error.as_deref(), Some("a: not worked out"));
    assert_eq!(row(&s, "e").1.error.as_deref(), Some("c: not worked out"));
    // an item taken away: those that read it say so
    s.apply(Command::Measure(MeasureCmd::RemoveCustom("c".into()))).unwrap();
    while s.step_jobs(1 << 12) {}
    assert_eq!(row(&s, "e").1.error.as_deref(), Some("no item c"));
}

#[test]
fn items_that_do_not_read_are_refused_or_say_why() {
    let mut s = session();
    for (c, why) in [
        (item("clk", "edges(clk)", None), "the name of a line"),
        (item("x", "mean(nope)", None), "nope is not an analog line"),
        (item("x", "mean(A0", None), ") missing"),
        (item("x", "edges(A0)", None), "A0 is not a digital line"),
        (item("x", "edges(clk)", Some("B9")), "B9 is not a line"),
        (item("x", "nope.top", None), "no line nope"),
        (item("x", "clk.nope", None), "no quantity nope"),
        (item("a.b", "edges(clk)", None), "a dot"),
    ] {
        let e = s.apply(Command::Measure(MeasureCmd::Custom(c))).unwrap_err();
        assert!(e.contains(why), "{e} / {why}");
    }
    assert!(s.measures.setup.custom.is_empty());
    // one kept with the recording that names a line not here, one of a provider not here: their rows say why
    let mut setup = s.measures.setup.clone();
    setup.custom.push(item("gone", "mean(B9)", None));
    setup.custom.push(Custom {
        provider: "python".into(),
        ..item("py", "mymodule.ripple", None)
    });
    s.apply(Command::Measure(MeasureCmd::Setup(setup))).unwrap();
    while s.step_jobs(1 << 12) {}
    assert_eq!(row(&s, "gone").1.error.as_deref(), Some("B9 is not an analog line"));
    assert_eq!(row(&s, "py").1.error.as_deref(), Some("no provider python here"));
    let v = s.measure_view();
    let l = v.lines.iter().find(|l| l.name == "py").unwrap();
    assert_eq!(
        l.custom.as_ref().unwrap().error.as_deref(),
        Some("no provider python here")
    );
    // a line's value the table does not have (the line not measured)
    add(&mut s, item("f", "clk.frequency", None));
    s.apply(Command::Measure(MeasureCmd::Line {
        name: "clk".into(),
        on: false,
    }))
    .unwrap();
    while s.step_jobs(1 << 12) {}
    assert_eq!(row(&s, "f").1.error.as_deref(), Some("clk.frequency: not in the table"));
}

#[test]
fn items_are_kept_with_the_recording() {
    let mut s = session();
    assert_eq!(s.doc.as_ref().unwrap().view_measures, None);
    add(&mut s, item("delay", "first_rise(d)", Some("clk")));
    let kept = s.doc.as_ref().unwrap().view_measures.clone().unwrap();
    assert_eq!(
        kept["custom"],
        serde_json::json!([{"name": "delay", "expr": "first_rise(d)", "each": "clk"}])
    );
    // opened again: the item is there and worked out
    let mut s2 = session();
    let mut d = s2.doc.take().unwrap();
    d.view_measures = Some(kept);
    s2.open(d);
    s2.apply(Command::Measure(MeasureCmd::On(true))).unwrap();
    s2.apply(Command::Measure(MeasureCmd::Scope(Scope::Whole))).unwrap();
    while s2.step_jobs(1 << 12) {}
    assert_eq!(s2.measures.setup.custom.len(), 1);
    assert!(near(row(&s2, "delay").1.value.mean, 3e-6));
    // an item put in place of the one of its name
    add(&mut s, item("delay", "first_fall(d)", Some("clk")));
    assert_eq!(s.measures.setup.custom.len(), 1);
    assert!(near(row(&s, "delay").1.value.mean, 13e-6));
}

/// A provider of its own: the number of ticks in each window.
struct Ticks;
struct TicksRun;

impl MeasureProvider for Ticks {
    fn kind(&self) -> &str {
        "ticks"
    }
    fn prepare(&self, _: &Custom, _: &Document, _: (Tick, Tick)) -> Result<Box<dyn Prepared>, String> {
        Ok(Box::new(TicksRun))
    }
}

impl Prepared for TicksRun {
    fn values(&mut self, windows: &[(Tick, Tick)], _: f64, known: &Known) -> Result<Vec<f64>, String> {
        let edges = known.line("clk", Quantity::Edges).ok_or("no clk")?;
        Ok(windows.iter().map(|(a, b)| (b - a) as f64 + edges * 0.0).collect())
    }
}

#[test]
fn a_provider_put_beside_the_expressions() {
    let mut s = session();
    s.measures.providers.add(Arc::new(Ticks));
    assert_eq!(s.measures.providers.kinds(), ["expr", "ticks"]);
    add(
        &mut s,
        Custom {
            provider: "ticks".into(),
            ..item("n", "whatever it reads", Some("clk"))
        },
    );
    let c = row(&s, "n").1;
    assert!(c.error.is_none(), "{c:?}");
    assert!(near(c.value.mean, 20.0) && c.value.n > 400, "{:?}", c.value);
}

/// Python's provider (`custom_process`, src/wireskein/measures.py) run on the session's recording: a python3 with
/// numpy (else the test says so and checks only what needs none). Not on wasm (no processes there).
#[cfg(not(target_arch = "wasm32"))]
#[test]
fn python_s_provider() {
    use wireskein_view::custom_process::ProcessProvider;
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../src");
    let dir = std::env::temp_dir().join(format!("wireskein-measures-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("m.py");
    std::fs::write(
        &file,
        "from wireskein.measures import measure\n\
         @measure\n\
         def swing(w, a):\n    return a.values.max() - a.values.min()\n\
         @measure('delay')\n\
         def d(w, c, d):\n    r0, r1 = c.rises(), d.rises()\n    return (r1[0] - r0[0]) if len(r0) and len(r1) else None\n\
         @measure\n\
         def span_and_table(w):\n    return w.span * 0 + w.table['clk.edges']\n\
         @measure\n\
         def boom(w):\n    raise ValueError('no')\n",
    )
    .unwrap();
    let py = std::env::var("WIRESKEIN_PYTHON").unwrap_or_else(|_| "python3".into());
    let has_numpy = std::process::Command::new(&py)
        .args(["-c", "import numpy"])
        .status()
        .is_ok_and(|s| s.success());
    let program = vec![
        py.clone(),
        "-c".into(),
        format!(
            "import sys; sys.path.insert(0, {:?}); from wireskein.measures import main; sys.exit(main())",
            src.to_string_lossy()
        ),
        file.to_string_lossy().into_owned(),
    ];
    // kept running (`--serve`), and one started for each item
    let p = Arc::new(ProcessProvider::new("python", program.clone(), Some("--serve".into())));
    let mut s = session();
    s.measures.providers.add(p.clone());
    s.measures
        .providers
        .add(Arc::new(ProcessProvider::new("once", program, None)));
    let py_item = |name: &str, expr: &str, each: Option<&str>| Custom {
        provider: "python".into(),
        ..item(name, expr, each)
    };
    // refused before it runs: no line, a call that does not read
    for (c, why) in [
        (py_item("x", "swing(B9)", None), "no line B9"),
        (py_item("x", "swing A0", None), "a function and its lines"),
    ] {
        let e = s.apply(Command::Measure(MeasureCmd::Custom(c))).unwrap_err();
        assert!(e.contains(why), "{e} / {why}");
    }
    if !has_numpy {
        eprintln!("{py} without numpy: Python's functions not run");
        return;
    }
    add(&mut s, py_item("swing", "swing(A0)", None));
    add(&mut s, py_item("delay", "delay(clk, d)", Some("clk")));
    add(&mut s, py_item("t", "span_and_table()", None));
    add(&mut s, py_item("boom", "boom()", None));
    add(&mut s, py_item("nope", "nope()", None));
    let sw = row(&s, "swing").1;
    assert!(sw.error.is_none() && near(sw.value.mean, 1.0), "{sw:?}");
    let d = row(&s, "delay").1;
    assert!(d.error.is_none() && d.value.n > 400, "{d:?}");
    assert!(near(d.value.min, 3e-6) && near(d.value.max, 3e-6), "{:?}", d.value);
    assert!(near(row(&s, "t").1.value.mean, 999.0), "{:?}", row(&s, "t").1);
    assert_eq!(row(&s, "boom").1.error.as_deref(), Some("boom: ValueError: no"));
    let e = row(&s, "nope").1.error.clone().unwrap();
    assert!(e.starts_with("no function nope"), "{e}");
    // one program served them all, kept: the same one when the table is worked out again
    let pid = p.worker_pid().expect("serving");
    // another item reads one of Python's
    add(&mut s, item("swing2", "swing * 2", None));
    assert!(near(row(&s, "swing2").1.value.mean, 2.0));
    assert_eq!(p.worker_pid(), Some(pid));
    // the program ended (killed): started again by the next request, the values the same
    #[cfg(unix)]
    {
        std::process::Command::new("kill")
            .args(["-9", &pid.to_string()])
            .status()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(200));
        add(&mut s, item("swing3", "swing * 3", None));
        assert!(near(row(&s, "swing").1.value.mean, 1.0), "{:?}", row(&s, "swing").1);
        assert!(near(row(&s, "swing3").1.value.mean, 3.0));
        let again = p.worker_pid().expect("serving again");
        assert_ne!(again, pid);
        // stopped: gone, no process left
        p.stop();
        assert_eq!(p.worker_pid(), None);
        assert!(!std::path::Path::new(&format!("/proc/{again}")).exists());
    }
    // a program started for the item alone gives the same
    add(
        &mut s,
        Custom {
            provider: "once".into(),
            ..item("swing1", "swing(A0)", None)
        },
    );
    assert!(near(row(&s, "swing1").1.value.mean, 1.0), "{:?}", row(&s, "swing1").1);
    p.stop();
    let _ = std::fs::remove_dir_all(&dir);
}
