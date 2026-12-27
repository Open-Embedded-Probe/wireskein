//! Digital lines made from analog ones by a threshold (`Command::SetDerived`), read as any line: analyze, decode,
//! the pattern search, the measurements, CSV; kept in the layout. All through `apply`, on made-up recordings whose
//! analog line is a UART line drawn with ripple (the truth: the digital line it was drawn from). And a range of the
//! part analyzed alone (`Command::AnalyzeRange`).

use std::sync::Arc;
use wireskein_view::analog::AnalogLine;
use wireskein_view::command::Command;
use wireskein_view::document::{Document, Source};
use wireskein_view::pattern::{Edge, Level, PatternCmd};
use wireskein_view::stats::Scope;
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

/// UART at 100 ticks a bit (10 kBd at 1 MHz), 8N1, idle high: the bytes at their start ticks.
fn uart(name: &str, msgs: &[(Tick, &[u8])]) -> wireskein_io::Line {
    let mut edges = vec![];
    let mut level = 1u8;
    let mut put = |t: Tick, v: u8, edges: &mut Vec<Tick>| {
        if v != level {
            edges.push(t);
            level = v;
        }
    };
    for &(t0, bytes) in msgs {
        for (k, &b) in bytes.iter().enumerate() {
            let t = t0 + k as Tick * 1000;
            put(t, 0, &mut edges);
            for i in 0..8 {
                put(t + 100 * (i + 1), (b >> i) & 1, &mut edges);
            }
            put(t + 900, 1, &mut edges);
        }
    }
    line(name, 1, edges)
}

const TICKS: Tick = 60_000;

/// A UART line "TX" (the truth) and the same drawn as 0 / 3.3 V with ±0.4 V of ripple, a sample every 10 ticks
/// ("A0"); a quiet line "q".
fn doc() -> (Document, Vec<Tick>) {
    let msgs: Vec<(Tick, &[u8])> = vec![(1000, b"Hello, world\n"), (30_000, b"Again\n")];
    let tx = uart("TX", &msgs);
    let truth = tx.edges.clone();
    let level_at = |t: Tick| (1 ^ (truth.partition_point(|&e| e <= t) & 1)) as f32;
    let vals: Vec<f32> = (0..TICKS / 10)
        .map(|k| {
            let ripple = if k % 2 == 0 { 0.4 } else { -0.4 };
            level_at(k * 10) * 3.3 + ripple
        })
        .collect();
    let part = wireskein_io::Part {
        part: 0,
        parts: None,
        ticks: TICKS,
        tick0: Some(0),
        meta: Default::default(),
        lines: vec![tx, line("q", 0, vec![])],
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
    d.analog.push(AnalogLine::new("A0", "V", 0.0, 10.0, vals));
    (d, truth)
}

fn run_jobs(s: &mut Session) {
    while s.step_jobs(1 << 12) {}
}

fn open(d: Document) -> Session {
    let mut s = Session::new();
    s.open(d);
    s.apply(Command::Resize { width: 1000.0 }).unwrap();
    s.apply(Command::Fit).unwrap();
    run_jobs(&mut s);
    s
}

fn derive(s: &mut Session, threshold: &str) -> Result<Outcome, String> {
    s.apply(Command::SetDerived {
        name: None,
        from: "A0".into(),
        threshold: threshold.into(),
    })
}

fn edges_of(s: &Session, name: &str) -> Option<(u8, Vec<Tick>)> {
    let d = s.doc.as_ref().unwrap();
    let i = d.line_index(name)?;
    let l = &d.io_lines[i];
    Some((l.initial, l.edges.clone()))
}

fn uart_lines(s: &Session) -> Vec<String> {
    let mut v: Vec<String> = s
        .analysis()
        .map(|a| {
            a.claims
                .iter()
                .filter(|c| c.protocol == "uart")
                .flat_map(|c| c.roles.iter().map(|(_, l)| l.clone()))
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v.dedup();
    v
}

#[test]
fn a_line_made_by_a_threshold_with_hysteresis_is_read_as_any_line() {
    let (d, truth) = doc();
    let mut s = open(d);
    assert_eq!(uart_lines(&s), ["TX"]);
    derive(&mut s, "1.0..2.3").unwrap();
    // the truth's changes (every one on a sample: 100 ticks a bit, a sample every 10)
    assert_eq!(edges_of(&s, "A0_d"), Some((1, truth.clone())));
    let st = s.layout.style("A0_d").unwrap();
    assert!(!st.analog);
    // its name's tip says where it is from, and at what levels
    let i = s
        .doc
        .as_ref()
        .unwrap()
        .lines
        .iter()
        .position(|l| l.name == "A0_d")
        .unwrap();
    let tip = s.lane_tip(&wireskein_view::layout::LaneKind::Digital(i)).unwrap();
    assert!(
        tip.contains("Made from A0 by a threshold: high above 2.3") && tip.contains("low below 1"),
        "{tip}"
    );
    // kept in view/layout.json, in the unit shown
    let j = serde_json::to_value(&s.layout).unwrap();
    assert_eq!(
        j["derived"],
        serde_json::json!([{"name": "A0_d", "from": "A0", "low": 1.0, "high": 2.3}])
    );
    // read by analyze as the truth is
    run_jobs(&mut s);
    assert_eq!(uart_lines(&s), ["A0_d", "TX"]);
    // the pattern search: its rising edges while q is low, as the truth's
    s.apply(Command::Pattern(PatternCmd::Scope(Scope::Whole))).unwrap();
    s.apply(Command::Pattern(PatternCmd::Term {
        line: "A0_d".into(),
        level: Level::X,
        edge: Edge::Rising,
    }))
    .unwrap();
    s.apply(Command::Pattern(PatternCmd::Run)).unwrap();
    run_jobs(&mut s);
    let hits: Vec<Tick> = s.pattern.found.as_ref().unwrap().hits.iter().map(|h| h.at).collect();
    let rises: Vec<Tick> = truth.iter().copied().skip(1).step_by(2).collect();
    assert_eq!(hits, rises);
    // measured
    s.apply(Command::Measure(wireskein_view::stats::MeasureCmd::On(true)))
        .unwrap();
    s.apply(Command::Measure(wireskein_view::stats::MeasureCmd::Scope(Scope::Whole)))
        .unwrap();
    run_jobs(&mut s);
    let v = s.measure_view();
    let tx = v.lines.iter().find(|l| l.name == "TX").unwrap().values.clone();
    let a = v.lines.iter().find(|l| l.name == "A0_d").unwrap().values.clone();
    assert_eq!(a, tx);
    // written as CSV beside the truth
    s.apply(Command::HideChannel {
        key: "q".into(),
        hidden: true,
    })
    .unwrap();
    s.apply(Command::HideChannel {
        key: "A0".into(),
        hidden: true,
    })
    .unwrap();
    s.apply(Command::SelectRange { t0: 990, t1: 1210 }).unwrap();
    let Outcome::Text { text, .. } = s.apply(Command::ExportCsv).unwrap() else {
        panic!("text")
    };
    assert!(text.starts_with("time_s,tick,TX,A0_d\n"), "{text}");
    for row in text.lines().skip(1) {
        let c: Vec<&str> = row.split(',').collect();
        assert_eq!(c[2], c[3], "{text}");
    }
    // not part of the recording: a range written as one leaves it out
    let cap = wireskein_view::export::range_capture(s.doc.as_ref().unwrap(), 0, TICKS).unwrap();
    let names: Vec<&str> = cap.parts[0].lines.iter().map(|l| l.name.as_str()).collect();
    assert_eq!(names, ["TX", "q"]);
}

#[test]
fn one_threshold_chatters_and_a_probe_moves_it() {
    let (d, truth) = doc();
    let mut s = open(d);
    // one threshold in the ripple of the low side (the bits at 0): many more changes than the truth's
    derive(&mut s, "0.2").unwrap();
    assert!(edges_of(&s, "A0_d").unwrap().1.len() > 3 * truth.len());
    // above the line's highest (3.7 V): none
    derive(&mut s, "5").unwrap();
    assert_eq!(edges_of(&s, "A0_d"), Some((0, vec![])));
    // a ×2 probe: the values shown twice what they were, the threshold (in them) crossed
    s.apply(Command::SetAnalogProbe {
        key: "A0".into(),
        probe: "2".into(),
    })
    .unwrap();
    assert_eq!(edges_of(&s, "A0_d"), Some((1, truth.clone())));
    // a name of its own beside it; then let go
    s.apply(Command::SetDerived {
        name: Some("rx".into()),
        from: "A0".into(),
        threshold: "2..4.6".into(),
    })
    .unwrap();
    assert_eq!(edges_of(&s, "rx"), Some((1, truth.clone())));
    derive(&mut s, "").unwrap();
    assert!(edges_of(&s, "A0_d").is_none());
    assert!(s.layout.style("A0_d").is_none());
    assert!(s.layout.style("rx").is_some());
    let d = s.doc.as_ref().unwrap();
    assert_eq!((d.lines.len(), d.io_lines.len(), d.n_own_lines()), (3, 3, 2));
    // refused: from a digital line, a name of the recording's, words, one gone already
    assert!(
        s.apply(Command::SetDerived {
            name: None,
            from: "TX".into(),
            threshold: "1".into()
        })
        .is_err()
    );
    assert!(
        s.apply(Command::SetDerived {
            name: Some("q".into()),
            from: "A0".into(),
            threshold: "1".into()
        })
        .is_err()
    );
    assert!(derive(&mut s, "half").is_err());
    assert!(derive(&mut s, "").is_err());
}

#[test]
fn kept_with_the_recording_and_read_elsewhere() {
    let (d, truth) = doc();
    let mut s = open(d);
    derive(&mut s, "1.0..2.3").unwrap();
    s.apply(Command::SetChannelColor {
        key: "A0_d".into(),
        color: wireskein_view::layout::Rgba::rgb(1, 2, 3),
    })
    .unwrap();
    // the layout kept with another opening of it: the line made again, its colour kept
    let (mut d2, _) = doc();
    d2.view_layout = serde_json::to_value(&s.layout).ok();
    let s2 = open(d2);
    assert_eq!(edges_of(&s2, "A0_d"), Some((1, truth.clone())));
    assert_eq!(
        s2.layout.style("A0_d").unwrap().color,
        wireskein_view::layout::Rgba::rgb(1, 2, 3)
    );
    // a job's request run on a recording opened elsewhere (the web's worker): the lines made again there
    let (d3, _) = doc();
    let raw = &s.doc.as_ref().unwrap().derived;
    let req = serde_json::json!({"analyze": {}, "derived": raw});
    let out = d3.job_document(&req).unwrap();
    let names: Vec<String> = s.doc.as_ref().unwrap().lines.iter().map(|l| l.name.clone()).collect();
    let a = wireskein_view::job::output_of(&req, Ok(out), 0, &names);
    assert!(
        a.claims
            .iter()
            .any(|c| c.protocol == "uart" && c.roles.iter().any(|(_, l)| l == "A0_d")),
        "{:?}",
        a.claims.iter().map(|c| (&c.protocol, &c.roles)).collect::<Vec<_>>()
    );
}

/// A UART's text lines as the session reads them, by analyze and by decode (here and as a worker does): each from
/// its first byte's start to the end of its LF (docs/analysis-format.md §3.2), the LF's frame inside the line's
/// time though not in its text. "Hello, world\n" starts at 1000, its LF at 13000, a frame 1000 ticks.
#[test]
fn a_text_line_ends_at_the_end_of_its_lf() {
    let (d, _) = doc();
    let names: Vec<String> = d.lines.iter().map(|l| l.name.clone()).collect();
    let spec = serde_json::json!({"buses": [{"protocol": "uart", "pins": {"data": "TX"}, "params": {"baud": 10000}}],
                                  "depth": "protocol"});
    for req in [serde_json::json!({"decode": spec}), serde_json::json!({"analyze": {}})] {
        let a = wireskein_view::job::output_of(&req, d.job_document(&req), 0, &names);
        let c = a
            .claims
            .iter()
            .find(|c| c.protocol == "uart" && c.roles.iter().any(|(_, l)| l == "TX"))
            .unwrap_or_else(|| panic!("{req}: no UART on TX"));
        let l = c.layers.iter().find(|l| l.name == "lines").expect("its text lines");
        let got: Vec<(&str, Tick, Tick)> = (0..l.len())
            .map(|i| (l.track.text(i), l.track.item(i).s, l.track.item(i).e))
            .collect();
        assert_eq!(
            got,
            [("Hello, world", 1000, 14_000), ("Again", 30_000, 36_000)],
            "{req}"
        );
    }
}

/// The starts of the items of the finest layer (the most items) of each claim on `line`.
fn items_on(s: &Session, line: &str) -> Vec<Tick> {
    let Some(a) = s.analysis() else { return vec![] };
    a.claims
        .iter()
        .filter(|c| c.roles.iter().any(|(_, l)| l == line))
        .flat_map(|c| {
            c.layers
                .iter()
                .max_by_key(|l| l.len())
                .map(|l| l.track.items().iter().map(|i| i.s).collect::<Vec<_>>())
        })
        .flatten()
        .collect()
}

#[test]
fn a_range_analyzed_alone() {
    let (d, _) = doc();
    let mut s = open(d);
    let whole = items_on(&s, "TX");
    assert!(
        whole.iter().any(|&t| t < 20_000) && whole.iter().any(|&t| t > 30_000),
        "{whole:?}"
    );
    // decoded by hand
    s.apply(Command::AddManualBus(wireskein_view::protocols::ManualBus {
        protocol: "uart".into(),
        pins: vec![("data".into(), "TX".into())],
        params: serde_json::json!({"baud": 10000, "data_bits": 8, "parity": "none", "stop_bits": 1})
            .as_object()
            .cloned()
            .unwrap(),
    }))
    .unwrap();
    run_jobs(&mut s);
    let by_hand = items_on(&s, "TX");
    assert!(by_hand.iter().any(|&t| t < 20_000), "{by_hand:?}");
    // the second message only: from the selection
    assert!(s.command_for("analysis.range").is_none());
    s.apply(Command::SelectRange { t0: 29_000, t1: 37_000 }).unwrap();
    let c = s.command_for("analysis.range").unwrap();
    assert_eq!(
        c,
        Command::AnalyzeRange {
            range: Some((29_000, 37_000))
        }
    );
    s.apply(c).unwrap();
    assert_eq!(s.doc.as_ref().unwrap().analysis_range, Some((29_000, 37_000)));
    // a job's request carries it (the web's worker reads it)
    let (job, req) = s.take_remote_job().unwrap();
    assert_eq!(req["range"], serde_json::json!([29_000, 37_000]));
    let out = s.doc.as_ref().unwrap().job_document(&req);
    let names: Vec<String> = s.doc.as_ref().unwrap().lines.iter().map(|l| l.name.clone()).collect();
    let a = wireskein_view::job::output_of(&req, out, 0, &names);
    s.finish_job_with(job, Some(wireskein_view::job::JobOutput::Analysis(a)));
    run_jobs(&mut s);
    let part = items_on(&s, "TX");
    assert_eq!(part.len(), 6, "{part:?}");
    assert!(part.iter().all(|&t| (29_000..37_000).contains(&t)), "{part:?}");
    assert_eq!(&by_hand[by_hand.len() - 6..], &part[..]);
    // all of the part again
    s.apply(Command::AnalyzeRange { range: None }).unwrap();
    run_jobs(&mut s);
    assert_eq!(items_on(&s, "TX"), by_hand);
    // refused: an empty range
    assert!(s.apply(Command::AnalyzeRange { range: Some((5, 5)) }).is_err());
}

/// The decoding asked for by hand undone and done again (`undo`): a bus added by hand, a range analyzed alone, a bus
/// removed, each read again.
#[test]
fn the_decoding_by_hand_undone() {
    let (d, _) = doc();
    let mut s = open(d);
    let whole = items_on(&s, "TX");
    let bus = wireskein_view::protocols::ManualBus {
        protocol: "uart".into(),
        pins: vec![("data".into(), "TX".into())],
        params: serde_json::json!({"baud": 10000, "data_bits": 8, "parity": "none", "stop_bits": 1})
            .as_object()
            .cloned()
            .unwrap(),
    };
    s.apply(Command::AddManualBus(bus)).unwrap();
    run_jobs(&mut s);
    assert_eq!(s.undo_name(), Some("Add a bus by hand"));
    let by_hand = items_on(&s, "TX");
    s.apply(Command::AnalyzeRange {
        range: Some((29_000, 37_000)),
    })
    .unwrap();
    run_jobs(&mut s);
    assert_eq!(s.undo_name(), Some("Analyze a range alone"));
    assert_eq!(items_on(&s, "TX").len(), 6);
    // the range undone: all of the part by hand again
    s.apply(Command::Undo).unwrap();
    run_jobs(&mut s);
    assert_eq!(s.doc.as_ref().unwrap().analysis_range, None);
    assert_eq!(items_on(&s, "TX"), by_hand);
    // the bus undone: the automatic analysis again
    s.apply(Command::Undo).unwrap();
    run_jobs(&mut s);
    assert!(s.manual.is_empty());
    assert_eq!(items_on(&s, "TX"), whole);
    // both done again
    s.apply(Command::Redo).unwrap();
    s.apply(Command::Redo).unwrap();
    run_jobs(&mut s);
    assert_eq!(s.manual.len(), 1);
    assert_eq!(s.doc.as_ref().unwrap().analysis_range, Some((29_000, 37_000)));
    assert_eq!(items_on(&s, "TX").len(), 6);
    // a bus removed, undone
    s.apply(Command::RemoveManualBus(0)).unwrap();
    assert_eq!(s.undo_name(), Some("Remove a bus added by hand"));
    s.apply(Command::Undo).unwrap();
    assert_eq!(s.manual.len(), 1);
    // refused commands are not edits
    let n = s.edits.undo.len();
    assert!(s.apply(Command::RemoveManualBus(5)).is_err());
    assert!(s.apply(Command::AnalyzeRange { range: Some((5, 5)) }).is_err());
    assert_eq!(s.edits.undo.len(), n);
}

/// An I2C bus recorded as voltages alone (0.1 / 3.3 V, a slow rise, some noise), a sine and a supply beside it.
fn analog_only() -> Document {
    let cap = wireskein_view::synth::i2c_capture(12, 3);
    let hz = cap.tick_hz;
    let own = &cap.parts[0];
    let ticks = own.ticks;
    // some 20 samples of the shortest width
    let shortest = own
        .lines
        .iter()
        .flat_map(|l| l.edges.windows(2).map(|w| w[1] - w[0]))
        .min()
        .unwrap();
    let dt = (shortest / 20).max(1);
    let n = (ticks / dt) as usize;
    let mut analog = vec![];
    for (k, l) in own.lines.iter().take(2).enumerate() {
        let (mut v, mut e, mut level) = (3.3f32, 0, l.initial);
        let vals = (0..n)
            .map(|i| {
                while e < l.edges.len() && l.edges[e] <= i as Tick * dt {
                    level ^= 1;
                    e += 1;
                }
                v += if level == 1 { (3.3 - v) * 0.4 } else { (0.1 - v) * 0.9 };
                v + if (i * 7 + k) % 3 == 0 { 0.03 } else { -0.03 }
            })
            .collect();
        analog.push(AnalogLine::new(&format!("A{k}"), "V", 0.0, dt as f64, vals));
    }
    let sine = (0..n).map(|i| 1.6 + 1.5 * (i as f32 / 40.0).sin()).collect();
    analog.push(AnalogLine::new("SIN", "V", 0.0, dt as f64, sine));
    analog.push(AnalogLine::new("VCC", "V", 0.0, dt as f64, vec![3.3; n]));
    let part = wireskein_io::Part {
        lines: vec![],
        ..own.clone()
    };
    let cap = wireskein_io::Capture {
        tick_hz: hz,
        parts: vec![part],
        ..cap
    };
    let mut d = Document::from_capture(cap.clone(), "test", Source::Memory(Arc::new(cap)), 0, &[], &[]).unwrap();
    d.analog = analog;
    d
}

/// A recording of voltages alone is read like any other as it is opened: the digital lines of the lines that are
/// digital signals right under them, their thresholds on the analog lanes, the bus found on them.
#[test]
fn a_recording_of_voltages_is_read_without_being_asked() {
    let mut s = open(analog_only());
    let made: Vec<(&str, bool)> = s.layout.derived.iter().map(|d| (d.from.as_str(), d.auto)).collect();
    assert_eq!(made, [("A0", true), ("A1", true)], "not the sine, not the supply");
    for d in &s.layout.derived {
        assert!(0.5 < d.low && d.low < d.high && d.high < 2.9, "{}", d.threshold_text());
    }
    let rows: Vec<&str> = s
        .layout
        .order
        .iter()
        .filter_map(|r| match r {
            wireskein_view::layout::RowKey::Channel(k) => Some(k.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(rows, ["A0", "A0_d", "A1", "A1_d", "SIN", "VCC"]);
    let color = |k: &str| s.layout.style(k).unwrap().color;
    assert!(color("A0") == color("A0_d") && color("A1") == color("A1_d") && color("A0") != color("A1"));
    let a = s.analysis().expect("read");
    let c = a.claims.iter().find(|c| c.protocol == "i2c").expect("an I2C bus");
    let mut on: Vec<&str> = c.roles.iter().map(|(_, l)| l.as_str()).collect();
    on.sort();
    assert_eq!(on, ["A0_d", "A1_d"]);
    // the thresholds on the analog lane
    let sc = s.scene(wireskein_view::command::ViewId(1), 7.0).unwrap();
    let cuts: Vec<usize> = sc
        .lanes
        .iter()
        .filter_map(|l| match &l.content {
            wireskein_view::scene::LaneContent::Analog { cuts, .. } => Some(cuts.len()),
            _ => None,
        })
        .collect();
    assert_eq!(cuts, [2, 2, 0, 0]);
    // a probe told of: the threshold follows the values shown
    let before = s.layout.derived[0].high;
    let edges = edges_of(&s, "A0_d").unwrap();
    s.apply(Command::SetAnalogProbe {
        key: "A0".into(),
        probe: "10".into(),
    })
    .unwrap();
    assert!((s.layout.derived[0].high / before - 10.0).abs() < 0.2);
    assert_eq!(edges_of(&s, "A0_d").unwrap().1.len(), edges.1.len());
}

/// Its digital line is shown as a part of the voltage ("└ digital"), and where a bus's lines are told the voltage's
/// name stands: the name files and commands know it by ("A0_d") is on no lane, in no bus's row, in no card's title.
#[test]
fn a_line_made_of_a_voltage_is_told_as_a_part_of_it() {
    let mut s = open(analog_only());
    let labels = |s: &Session| -> Vec<String> { s.lanes().into_iter().map(|l| l.label).collect() };
    let l = labels(&s);
    assert_eq!(l[..3], ["A0", "└ digital", "A1"], "{l:?}");
    assert!(
        l.iter().filter(|x| *x == "└ digital").count() == 2 && !l.iter().any(|x| x.contains("_d")),
        "{l:?}"
    );
    let on = wireskein_view::results::Results::of(&s).buses[0].lines.clone();
    assert!(on.starts_with("A0 A1") || on.starts_with("A1 A0"), "{on}");
    assert_eq!(s.layout.full_name("A0_d", s.lang), "A0 digital");
    assert_eq!(s.layout.full_name("A0", s.lang), "A0");
    let own: Vec<String> = s.chan_table().rows.into_iter().map(|r| r.own).collect();
    assert!(own.contains(&"A0 digital".to_string()), "{own:?}");
    // moved away from it: with its name; the voltage given another: by that; given one of its own: that
    let to = s.layout.order.len();
    let row = wireskein_view::layout::RowKey::Channel("A0_d".into());
    assert!(s.layout.move_row(&row, to));
    assert!(labels(&s).contains(&"A0 digital".to_string()), "{:?}", labels(&s));
    s.layout.style_mut("A0").unwrap().label = Some("SCL".into());
    assert!(labels(&s).contains(&"SCL digital".to_string()));
    s.layout.style_mut("A0_d").unwrap().label = Some("clock".into());
    assert!(labels(&s).contains(&"clock".to_string()));
    assert_eq!(s.layout.shown_name("A0_d"), "clock");
}

/// The digital line let go stays away when the recording is opened again with its layout, and "auto" brings it back;
/// a line that is no digital signal says why it has none.
#[test]
fn a_line_made_unasked_can_be_let_go() {
    let mut s = open(analog_only());
    derive(&mut s, "").unwrap();
    assert!(edges_of(&s, "A0_d").is_none());
    let mut d = analog_only();
    d.view_layout = serde_json::to_value(&s.layout).ok();
    let mut s = open(d);
    assert!(edges_of(&s, "A0_d").is_none() && edges_of(&s, "A1_d").is_some());
    derive(&mut s, "auto").unwrap();
    assert!(edges_of(&s, "A0_d").is_some() && s.layout.digital_off.is_empty());
    let e = s
        .apply(Command::SetDerived {
            name: None,
            from: "SIN".into(),
            threshold: "auto".into(),
        })
        .unwrap_err();
    assert!(e.contains("SIN") && !e.contains("msg."), "{e}");
}

#[test]
fn a_line_that_never_changes_is_drawn_high_or_low() {
    // on a scale from 0: a flat 3.3 V at the top of its lane, a flat 0 V at the bottom, a flat -5 V at the bottom
    let of = |v: f32| AnalogLine::new("A", "V", 0.0, 1.0, vec![v; 100]).scale();
    assert_eq!(of(3.3), (0.0, 3.3));
    assert_eq!(of(0.0), (0.0, 1.0));
    assert_eq!(of(-5.0), (-5.0, 0.0));
    // one that changes: its own ends
    assert_eq!(AnalogLine::new("A", "V", 0.0, 1.0, vec![1.0, 3.0]).scale(), (1.0, 3.0));
}

/// A line made of a voltage let go, or put before another, while the analysis of the lines as they were is still the
/// one shown: the bus stays under its data line, wherever that line stands now, and at the end once it is gone, until
/// the next analysis is there. (Its line was kept by its number: past the end of the lines, or another's.)
#[test]
fn a_bus_stays_with_its_line_while_the_lines_change() {
    use wireskein_view::layout::LaneKind;
    // under which channel the bus's first row stands (its name; None: no such row), before any job runs
    let under = |s: &Session| -> Option<String> {
        let d = s.doc.as_ref().unwrap();
        let c = s.analysis()?.claims.iter().position(|c| c.protocol == "i2c")?;
        let lanes = s.layout.lanes(d);
        let at = lanes
            .iter()
            .position(|l| matches!(l.kind, LaneKind::Ann { claim, .. } if claim == c))?;
        lanes[..at].iter().rev().find_map(|l| match l.kind {
            LaneKind::Digital(i) => Some(d.lines[i].name.clone()),
            LaneKind::Analog(i) => Some(d.analog[i].name.clone()),
            _ => None,
        })
    };
    let mut s = open(analog_only());
    let c = s
        .analysis()
        .unwrap()
        .claims
        .iter()
        .find(|c| c.protocol == "i2c")
        .unwrap();
    let data = c.anchor.clone().unwrap();
    let clock = c.roles.iter().map(|(_, l)| l.clone()).find(|l| *l != data).unwrap();
    assert_eq!(under(&s).as_ref(), Some(&data));
    let let_go = |s: &mut Session, line: &str| {
        s.apply(Command::SetDerived {
            name: None,
            from: line.trim_end_matches("_d").into(),
            threshold: String::new(),
        })
        .unwrap();
    };
    // the clock's line gone: the data line stands elsewhere among the lines
    let_go(&mut s, &clock);
    assert_eq!(under(&s).as_ref(), Some(&data));
    s.scene(wireskein_view::command::ViewId(1), 7.0).unwrap();
    run_jobs(&mut s);
    // the data line gone: after the last channel, and gone with the next analysis
    let mut s = open(analog_only());
    let_go(&mut s, &data);
    assert_eq!(under(&s).as_deref(), Some("VCC"));
    s.scene(wireskein_view::command::ViewId(1), 7.0).unwrap();
    run_jobs(&mut s);
    assert_eq!(under(&s), None);
}

/// Every period of a line made of a voltage, and its delay from another, are of the line as it is now: worked out
/// again when its threshold is another, and none of them once the line is gone. (They were kept by the line's number
/// and the range, both the same after a new threshold.)
#[test]
fn the_periods_and_delays_follow_a_new_threshold() {
    use wireskein_view::delay::{DelayCmd, EdgeSel};
    use wireskein_view::stats::PeriodCmd;
    let ask = |s: &mut Session| {
        s.apply(Command::Periods(PeriodCmd::Line(Some("A0_d".into())))).unwrap();
        s.apply(Command::Delays(DelayCmd::From {
            line: Some("TX".into()),
            edge: EdgeSel::Any,
        }))
        .unwrap();
        s.apply(Command::Delays(DelayCmd::To {
            line: Some("A0_d".into()),
            edge: EdgeSel::Any,
        }))
        .unwrap();
        run_jobs(s);
    };
    let got = |s: &Session| {
        let p = s.periods.table.as_ref().map(|t| t.rows.len());
        let d = s.delays.table.as_ref().map(|t| (t.rows.len(), t.unmatched));
        (p, d)
    };
    // (one threshold in the ripple: many more changes than between two)
    let fresh = |threshold: &str| {
        let mut s = open(doc().0);
        derive(&mut s, threshold).unwrap();
        run_jobs(&mut s);
        ask(&mut s);
        got(&s)
    };
    let (two, one) = (fresh("1..2.3"), fresh("0.2"));
    assert!(one.0 > two.0 && two.0 > Some(0) && two.1.is_some(), "{two:?} {one:?}");
    let mut s = open(doc().0);
    derive(&mut s, "1..2.3").unwrap();
    run_jobs(&mut s);
    ask(&mut s);
    assert_eq!(got(&s), two);
    derive(&mut s, "0.2").unwrap();
    run_jobs(&mut s);
    assert_eq!(got(&s), one);
    derive(&mut s, "").unwrap();
    run_jobs(&mut s);
    assert_eq!(got(&s), (None, None));
}

/// Where no bus is found it is said why: no line moves (voltages alone, a digital line of none of them), or what each
/// line does; the names as shown.
#[test]
fn no_bus_and_nothing_that_moves_is_said() {
    use wireskein_view::results::Results;
    let flat = |name: &str, v: f32| AnalogLine::new(name, "V", 0.0, 10.0, vec![v; 1000]);
    // voltages alone
    let mut d = analog_only();
    d.analog = vec![flat("SDA", 0.0), flat("SCL", 3.3)];
    let s = open(d);
    let r = Results::of(&s);
    assert_eq!(r.headline, "No line moves");
    assert!(r.no_buses.unwrap().text.contains("pull-ups"));
    let lines: Vec<&str> = r.lines.iter().map(|l| l.text.as_str()).collect();
    assert_eq!(lines, ["SDA: stays at 0 V", "SCL: stays at 3.3 V"]);
    // a sine beside them: it moves, as no digital signal
    let mut d = analog_only();
    d.analog.retain(|a| a.name == "SIN" || a.name == "VCC");
    let r = Results::of(&open(d));
    assert_eq!(r.headline, "No bus found");
    assert!(r.lines[0].text.ends_with("V, not a digital signal"), "{:?}", r.lines);
    // beside a bus: the lines in none
    let r = Results::of(&open(analog_only()));
    let lines: Vec<&str> = r.lines.iter().map(|l| l.text.as_str()).collect();
    assert!(r.no_buses.is_none() && !r.buses.is_empty(), "{lines:?}");
    assert_eq!(lines[0], "In no bus:");
    assert!(
        lines[1..]
            .iter()
            .all(|l| l.starts_with("SIN: ") || l.starts_with("VCC: ")),
        "{lines:?}"
    );
    assert_eq!(lines.len(), 3, "{lines:?}");
}

/// Where a UART's bits begin is on the voltage's lane too, by the start bit and the speed, not by the edges.
#[test]
fn where_the_bits_begin_is_on_the_voltage_too() {
    let mut s = open(doc().0);
    derive(&mut s, "auto").unwrap();
    run_jobs(&mut s);
    let i = (s.analysis().unwrap().claims.iter())
        .position(|c| c.protocol == "uart" && c.roles[0].1 == "A0_d")
        .expect("the UART of the voltage");
    s.apply(Command::ShowRange { t0: 950.0, t1: 2050.0 }).unwrap();
    let sc = s.scene(wireskein_view::command::ViewId(1), 7.0).unwrap();
    let m = sc.bits.iter().find(|m| m.claim == i).expect("its bits");
    let over = m.over.expect("the voltage's lane");
    assert_eq!(sc.lanes[over].lane.label, "A0");
    assert_eq!(wireskein_view::reads::cells_on(&sc.bits, over).count(), m.cells.len());
    // the first character: ten places, a bit (100 ticks) apart
    let px = 100.0 / sc.viewport.tpp as f32;
    for w in m.cells[..10].windows(2) {
        assert!((w[1] - w[0] - px).abs() < 0.05 * px, "{:?}", m.cells);
    }
}
