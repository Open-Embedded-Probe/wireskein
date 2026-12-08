//! Analog lines made by an expression of others (`Command::SetMath`): their samples, unit and lane, read by CSV and
//! a threshold's digital line (one made from a math line read by analyze, here and in a job run elsewhere), kept in
//! the layout. All through `apply`, on a made-up recording whose two analog lines are a UART line drawn as a
//! differential pair with ripple (the truth: the digital line it was drawn from).

use std::sync::Arc;
use wireskein_view::analog::AnalogLine;
use wireskein_view::command::Command;
use wireskein_view::document::{Document, Source};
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

const TICKS: Tick = 40_000;

/// A UART line "TX" (the truth) drawn as a pair, a sample every 10 ticks: "P" 1.65 V ± 1 V, "N" the other way, each
/// with 0.8 V of ripple that is the same on both (common mode: P - N has none).
fn doc() -> (Document, Vec<Tick>) {
    let msgs: Vec<(Tick, &[u8])> = vec![(1000, b"Hello\n"), (20_000, b"Again\n")];
    let tx = uart("TX", &msgs);
    let truth = tx.edges.clone();
    let level_at = |t: Tick| (1 ^ (truth.partition_point(|&e| e <= t) & 1)) as f32;
    let ripple = |k: i64| if k % 2 == 0 { 0.8 } else { -0.8 };
    let p: Vec<f32> = (0..TICKS / 10)
        .map(|k| 1.65 + (level_at(k * 10) * 2.0 - 1.0) + ripple(k))
        .collect();
    let n: Vec<f32> = (0..TICKS / 10)
        .map(|k| 1.65 - (level_at(k * 10) * 2.0 - 1.0) + ripple(k))
        .collect();
    let part = wireskein_io::Part {
        part: 0,
        parts: None,
        ticks: TICKS,
        tick0: Some(0),
        meta: Default::default(),
        lines: vec![tx],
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
    d.analog.push(AnalogLine::new("P", "V", 0.0, 10.0, p));
    d.analog.push(AnalogLine::new("N", "V", 0.0, 10.0, n));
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

fn math(s: &mut Session, name: Option<&str>, expr: &str) -> Result<Outcome, String> {
    s.apply(Command::SetMath {
        name: name.map(Into::into),
        expr: expr.into(),
    })
}

fn analog<'a>(s: &'a Session, name: &str) -> Option<&'a AnalogLine> {
    s.doc.as_ref().unwrap().analog.iter().find(|a| a.name == name)
}

fn edges_of(s: &Session, name: &str) -> Option<(u8, Vec<Tick>)> {
    let d = s.doc.as_ref().unwrap();
    let i = d.line_index(name)?;
    let l = &d.io_lines[i];
    Some((l.initial, l.edges.clone()))
}

#[test]
fn a_difference_made_its_threshold_read_as_the_truth() {
    let (d, truth) = doc();
    let mut s = open(d);
    math(&mut s, None, "P - N").unwrap();
    // M1: ±2 V, the ripple gone; an analog lane of its own, in volts
    let m = analog(&s, "M1").unwrap();
    assert_eq!(m.unit, "V");
    assert!(
        m.values.iter().all(|v| (v.abs() - 2.0).abs() < 1e-5),
        "{:?}",
        &m.values[..8]
    );
    assert!(s.layout.style("M1").unwrap().analog);
    assert_eq!(s.doc.as_ref().unwrap().n_own_analog(), 2);
    let j = serde_json::to_value(&s.layout).unwrap();
    assert_eq!(j["math"], serde_json::json!([{"name": "M1", "expr": "P - N"}]));
    // one threshold on P chatters on the ripple; on M1 it gives the truth
    s.apply(Command::SetDerived {
        name: None,
        from: "M1".into(),
        threshold: "0".into(),
    })
    .unwrap();
    assert_eq!(edges_of(&s, "M1_d"), Some((1, truth.clone())));
    run_jobs(&mut s);
    let uart: Vec<String> = s
        .analysis()
        .unwrap()
        .claims
        .iter()
        .filter(|c| c.protocol == "uart")
        .flat_map(|c| c.roles.iter().map(|(_, l)| l.clone()))
        .collect();
    assert!(uart.contains(&"M1_d".to_string()), "{uart:?}");
    // written as CSV with its unit
    for k in ["TX", "P", "N"] {
        s.apply(Command::HideChannel {
            key: k.into(),
            hidden: true,
        })
        .unwrap();
    }
    s.apply(Command::SelectRange { t0: 0, t1: 200 }).unwrap();
    let Outcome::Text { text, .. } = s.apply(Command::ExportCsv).unwrap() else {
        panic!("text")
    };
    assert!(text.lines().next().unwrap().contains("M1 (V)"), "{text}");
    // a probe on N (×3, its values shown three times): the difference made again from them (the ripple no longer
    // cancelled: the high side 0.7 ± 1.6 V), the threshold line with it
    s.apply(Command::SetAnalogProbe {
        key: "N".into(),
        probe: "3".into(),
    })
    .unwrap();
    let m = analog(&s, "M1").unwrap();
    let (p, n) = (analog(&s, "P").unwrap().values[0], analog(&s, "N").unwrap().values[0]);
    assert!((m.values[0] - (p - 3.0 * n)).abs() < 1e-5);
    assert_ne!(edges_of(&s, "M1_d"), Some((1, truth.clone())));
}

#[test]
fn chained_scaled_renamed_and_refused() {
    let (d, _) = doc();
    let mut s = open(d);
    math(&mut s, Some("diff"), "P - N").unwrap();
    math(&mut s, None, "diff * 0.5 + 1").unwrap();
    math(&mut s, Some("pow"), "P * N").unwrap();
    let m1 = analog(&s, "M1").unwrap();
    assert!(m1.values.iter().all(|v| (*v - 2.0).abs() < 1e-5 || v.abs() < 1e-5));
    assert_eq!(m1.unit, "V");
    assert_eq!(analog(&s, "pow").unwrap().unit, "V·V");
    // the expression changed in place
    math(&mut s, Some("diff"), "N - P").unwrap();
    assert!(
        analog(&s, "M1")
            .unwrap()
            .values
            .iter()
            .zip(&m1_values(&s))
            .all(|(a, b)| (a - b).abs() < 1e-5)
    );
    // refused: words, a line of the recording's name, a line not there or after it, the same let go twice
    assert!(math(&mut s, None, "P %").is_err());
    assert!(math(&mut s, None, "1 + 2").is_err());
    assert!(math(&mut s, Some("P"), "N").is_err());
    assert!(math(&mut s, Some("TX"), "N").is_err());
    assert!(math(&mut s, None, "Q + 1").is_err());
    assert!(math(&mut s, Some("diff"), "M1").is_err());
    // let go: the lines made from it go with it
    math(&mut s, Some("diff"), "").unwrap();
    assert!(analog(&s, "diff").is_none() && analog(&s, "M1").is_none());
    assert!(s.layout.style("M1").is_none());
    assert_eq!(s.layout.math.len(), 1);
    assert!(math(&mut s, Some("diff"), "").is_err());
}

/// What M1 = diff × 0.5 + 1 is from diff's samples.
fn m1_values(s: &Session) -> Vec<f32> {
    analog(s, "diff")
        .unwrap()
        .values
        .iter()
        .map(|v| v * 0.5 + 1.0)
        .collect()
}

#[test]
fn kept_with_the_recording_and_read_elsewhere() {
    let (d, truth) = doc();
    let mut s = open(d);
    s.apply(Command::SetAnalogProbe {
        key: "P".into(),
        probe: "10".into(),
    })
    .unwrap();
    math(&mut s, None, "P / 10 - N").unwrap();
    s.apply(Command::SetDerived {
        name: None,
        from: "M1".into(),
        threshold: "-0.5..0.5".into(),
    })
    .unwrap();
    assert_eq!(edges_of(&s, "M1_d"), Some((1, truth.clone())));
    // the layout kept with another opening of it: the lines made again
    let (mut d2, _) = doc();
    d2.view_layout = serde_json::to_value(&s.layout).ok();
    let s2 = open(d2);
    assert!(analog(&s2, "M1").is_some());
    assert_eq!(edges_of(&s2, "M1_d"), Some((1, truth.clone())));
    // a job's request run on a recording opened elsewhere (the web's worker): the math line made there, on the
    // samples as they are (P's probe in its expression)
    let (d3, _) = doc();
    let doc = s.doc.as_ref().unwrap();
    assert_eq!(doc.math[0].expr, "(((P * 10.0 + 0.0) / 10.0) - N)");
    let req = serde_json::json!({"analyze": {}, "derived": doc.derived, "math": doc.math});
    let out = d3.job_document(&req).unwrap();
    let names: Vec<String> = doc.lines.iter().map(|l| l.name.clone()).collect();
    let a = wireskein_view::job::output_of(&req, Ok(out), 0, &names);
    assert!(
        a.claims
            .iter()
            .any(|c| c.protocol == "uart" && c.roles.iter().any(|(_, l)| l == "M1_d")),
        "{:?}",
        a.claims.iter().map(|c| (&c.protocol, &c.roles)).collect::<Vec<_>>()
    );
}

#[test]
fn functions_over_the_samples() {
    let (d, _) = doc();
    let mut s = open(d);
    // the ripple (±0.8 a sample in turn) gone in a mean of two samples (10 µs apart)
    math(&mut s, Some("smooth"), "avg(P, 2e-5)").unwrap();
    let p = analog(&s, "P").unwrap().values.clone();
    let sm = &analog(&s, "smooth").unwrap().values;
    assert_eq!(sm[0], p[0]);
    for k in 1..p.len() {
        assert!((sm[k] - (p[k - 1] + p[k]) / 2.0).abs() < 1e-5, "{k}");
    }
    assert_eq!(analog(&s, "smooth").unwrap().unit, "V");
    // the running integral of |P - N| and its slope again; units of each
    math(&mut s, Some("q"), "integ(abs(P - N))").unwrap();
    math(&mut s, Some("back"), "deriv(q)").unwrap();
    let q = analog(&s, "q").unwrap();
    assert_eq!((q.unit.as_str(), q.values[0]), ("V·s", 0.0));
    // |P - N| is 2 V at every sample: 2 V × 10 µs a step
    let last = *q.values.last().unwrap() as f64;
    assert!(
        (last - 2.0 * 10e-6 * (q.values.len() - 1) as f64).abs() < 1e-6,
        "{last}"
    );
    let back = analog(&s, "back").unwrap();
    assert_eq!(back.unit, "V·s/s");
    assert!(
        back.values.iter().all(|v| (v - 2.0).abs() < 1e-3),
        "{:?}",
        &back.values[..4]
    );
    // refused: a function that is not one, avg without a window or with one not above 0
    assert!(math(&mut s, None, "lowpass(P)").is_err());
    assert!(math(&mut s, None, "avg(P)").is_err());
    assert!(math(&mut s, None, "avg(P, 0)").is_err());
}

/// An analog line of a recording: raw integers of 16 bits converted by `conv` (zero, scale_nv), or f32 volts.
fn io_analog(
    name: &str,
    rate: i64,
    t0: (i64, i64),
    values: Vec<f64>,
    conv: Option<(f64, f64)>,
) -> wireskein_io::Analog {
    wireskein_io::Analog {
        name: name.into(),
        encoding: if conv.is_some() { "analog" } else { "analog-f32" }.into(),
        rate_hz: (rate, 1),
        t0_ticks: t0,
        width: if conv.is_some() { 16 } else { 32 },
        value_bits: conv.map(|_| 12),
        zero: conv.map(|c| c.0),
        scale_nv: conv.map(|c| c.1),
        unit: "V".into(),
        values,
        acquisition: Default::default(),
    }
}

/// A recording of two analog lines at other rates (T volts in f32 from tick 40 on, V raw 12-bit integers whose volts
/// f32 cannot hold) and a digital line, 20 000 ticks at 1 MHz.
fn two_rates() -> wireskein_io::Capture {
    let n = 20_000;
    let t: Vec<f64> = (0..50).map(|k| (k as f32 * 3.3 / 49.0) as f64).collect();
    let v: Vec<f64> = (0..100).map(|k| ((k * 37) % 4096) as f64).collect();
    let part = wireskein_io::Part {
        part: 0,
        parts: None,
        ticks: n,
        tick0: Some(0),
        meta: Default::default(),
        lines: vec![line("A", 0, vec![100, 200, 5000, 5003])],
        events: vec![],
        analog: vec![
            io_analog("T", 5000, (40, 1), t, None),
            io_analog("V", 10_000, (0, 1), v, Some((2048.0, 805664.0))),
        ],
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

/// The layout `setup` makes in the app on `two_rates`, kept with the recording as a save keeps it: the recording
/// opened again with it (over the whole of it selected), and the command line's CSV of the file (`convert OUT.csv`,
/// with a row every so many seconds or not).
fn app_and_cli(setup: &dyn Fn(&mut Session)) -> (Session, impl Fn(Option<f64>) -> String) {
    let cap = two_rates();
    let mut s =
        open(Document::from_capture(cap.clone(), "r", Source::Memory(Arc::new(cap.clone())), 0, &[], &[]).unwrap());
    setup(&mut s);
    let layout = serde_json::json!({"format": "wireskein-view-layout/1", "layout": s.layout});
    let layout = serde_json::to_vec(&layout).unwrap();
    let path = std::env::temp_dir().join(format!(
        "wireskein-view-csv-{}-{:?}.wireskein",
        std::process::id(),
        std::thread::current().id()
    ));
    wireskein_io::write::write(&path, &cap, &[("view/layout.json".into(), layout.clone())]).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    std::fs::remove_file(&path).ok();
    let read = wireskein_io::read_bytes(&bytes).unwrap();
    let cli = move |every| {
        wireskein_io::csv::capture_csv_view(
            &read,
            every,
            &wireskein_io::csv::shown_of_layout(&layout),
            &wireskein_io::csv::thresholds_of_layout(&layout),
            &wireskein_io::csv::math_of_layout(&layout),
        )
        .unwrap()
    };
    let d = Document::from_bytes("r.wireskein", Arc::new(bytes), 0).unwrap();
    let mut s = open(d);
    s.apply(Command::SelectRange { t0: 0, t1: 20_000 }).unwrap();
    (s, cli)
}

fn app_csv(s: &mut Session) -> String {
    let Outcome::Text { text, .. } = s.apply(Command::ExportCsv).unwrap() else {
        panic!("text")
    };
    text
}

#[test]
fn the_apps_csv_is_the_command_lines() {
    // T shown through a ×10 probe and 0.5 up, math lines of every function on them
    let (mut s, cli) = app_and_cli(&|s: &mut Session| {
        s.apply(Command::SetAnalogProbe {
            key: "T".into(),
            probe: "10".into(),
        })
        .unwrap();
        s.apply(Command::SetAnalogOffset {
            key: "T".into(),
            offset: "0.5".into(),
        })
        .unwrap();
        for (name, expr) in [
            ("Df", "T - V * 2"),
            ("I", "integ(abs(Df))"),
            ("D", "deriv(T) / 1e3"),
            ("M", "avg(V, 0.0007) + sqrt(T - 20)"),
            ("Q", "`Df` * \"I\" / -3.5e-1"),
        ] {
            math(s, Some(name), expr).unwrap();
        }
    });
    assert_eq!(s.doc.as_ref().unwrap().analog.len(), 7);
    let app = app_csv;
    let text = app(&mut s);
    assert!(
        text.starts_with("time_s,tick,A,T (V),V (V),Df (V),I (V·s),D (V/s),M (?),Q (V·V·s)\n"),
        "{text}"
    );
    assert_eq!(text, cli(None));
    // the same at a row every 250 µs
    s.apply(Command::SetCsvEvery { every: "250us".into() }).unwrap();
    assert_eq!(app(&mut s), cli(Some(0.00025)));
    // the app's own (f32) values of a math line are not all the command line's: the CSV's are made again
    let q = analog(&s, "Q").unwrap();
    let rows: Vec<&str> = text.lines().skip(1).collect();
    let k = text
        .lines()
        .next()
        .unwrap()
        .split(',')
        .position(|c| c.starts_with("Q "))
        .unwrap();
    let written: Vec<f64> = rows.iter().filter_map(|r| r.split(',').nth(k)?.parse().ok()).collect();
    assert!(q.values.iter().any(|&v| !written.contains(&(v as f64))));
}

#[test]
fn math_lines_and_thresholds_in_the_apps_csv_as_the_command_lines() {
    // a math line shown through its own row's probe, offset and unit (read so by a later one and by a threshold),
    // thresholds from it and from a recording's line, and a median of -0.0 values (written 0.0 by both)
    let (mut s, cli) = app_and_cli(&|s: &mut Session| {
        for (name, expr) in [
            ("Df", "T - V * 2"),
            ("Q", "Df * 1"),
            ("Z", "-(V - V)"),
            ("Zo", "median(Z, 0.0003)"),
            ("Ze", "median(Z, 0.0004)"),
        ] {
            math(s, Some(name), expr).unwrap();
        }
        for c in [
            Command::SetAnalogProbe {
                key: "Df".into(),
                probe: "2".into(),
            },
            Command::SetAnalogOffset {
                key: "Df".into(),
                offset: "-1".into(),
            },
            Command::SetAnalogUnit {
                key: "Df".into(),
                unit: "W".into(),
            },
            Command::SetDerived {
                name: Some("Df_d".into()),
                from: "Df".into(),
                threshold: "1..3".into(),
            },
            Command::SetDerived {
                name: Some("T_d".into()),
                from: "T".into(),
                threshold: "1.2..2.1".into(),
            },
        ] {
            s.apply(c).unwrap();
        }
    });
    let text = app_csv(&mut s);
    assert!(
        text.starts_with("time_s,tick,A,Df_d,T_d,T (V),V (V),Df (W),Q (W),Z (V),Zo (V),Ze (V)\n"),
        "{text}"
    );
    assert_eq!(text, cli(None));
    let head: Vec<&str> = text.lines().next().unwrap().split(',').collect();
    let col = |name: &str| head.iter().position(|c| *c == name).unwrap();
    let cells = |k: usize| -> std::collections::BTreeSet<String> {
        text.lines()
            .skip(1)
            .map(|r| r.split(',').nth(k).unwrap_or("").to_string())
            .collect()
    };
    assert!(cells(col("Z (V)")).contains("-0.0"));
    for c in ["Zo (V)", "Ze (V)"] {
        assert!(cells(col(c)).iter().all(|v| v == "0.0" || v.is_empty()), "{c}");
    }
    for c in ["Df_d", "T_d"] {
        assert_eq!(cells(col(c)).len(), 2, "{c}");
    }
    s.apply(Command::SetCsvEvery { every: "250us".into() }).unwrap();
    assert_eq!(app_csv(&mut s), cli(Some(0.00025)));
    // a range of it: the thresholds' levels in it as the whole's
    s.apply(Command::SetCsvEvery { every: String::new() }).unwrap();
    s.apply(Command::SelectRange { t0: 7000, t1: 12_000 }).unwrap();
    let part = app_csv(&mut s);
    let levels_at = |text: &str, t: i64| -> String {
        let row = text
            .lines()
            .skip(1)
            .take_while(|r| r.split(',').nth(1).unwrap().parse::<i64>().unwrap() <= t)
            .last()
            .unwrap()
            .to_string();
        row.split(',').skip(2).take(3).collect::<Vec<_>>().join(",")
    };
    for t in [7000, 9000, 11_999] {
        assert_eq!(levels_at(&part, t), levels_at(&text, t), "{t}");
    }
}
