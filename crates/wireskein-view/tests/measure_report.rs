//! The items of one's own worked out for the command lines (`measure_report`): a recording written with its items
//! and a limit in `view/measures.json`, opened from its file as the apps open it, the items given over the part and a
//! window of it, the same values as the session's table (the truth: a square wave of 1 V, 100 samples a period).

#![cfg(feature = "native")]

use wireskein_view::Session;
use wireskein_view::command::Command;
use wireskein_view::custom::Custom;
use wireskein_view::limits::Quantity;
use wireskein_view::measure_report::{Request, measure};
use wireskein_view::stats::{LineStats, MeasureCmd, Scope};

fn capture() -> wireskein_io::Capture {
    let n = 4096;
    let sq: Vec<f64> = (0..n).map(|k| if k % 100 >= 50 { 1.0 } else { 0.0 }).collect();
    let part = wireskein_io::Part {
        part: 0,
        parts: None,
        ticks: 40_960,
        tick0: Some(0),
        meta: Default::default(),
        lines: vec![],
        events: vec![],
        analog: vec![wireskein_io::Analog {
            name: "Q".into(),
            encoding: "analog-f32".into(),
            rate_hz: (100_000, 1),
            t0_ticks: (0, 1),
            width: 4,
            value_bits: None,
            zero: None,
            scale_nv: None,
            unit: "V".into(),
            values: sq,
            acquisition: Default::default(),
        }],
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

fn item(name: &str, expr: &str, each: Option<&str>) -> Custom {
    Custom {
        name: name.into(),
        expr: expr.into(),
        unit: String::new(),
        each: each.map(Into::into),
        provider: "expr".into(),
    }
}

#[test]
fn items_kept_in_the_file_worked_out_as_the_apps_do() {
    let dir = std::env::temp_dir().join(format!("wireskein-view-measure-report-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.wireskein");
    wireskein_io::write::write(&path, &capture(), &[]).unwrap();
    // nothing kept: no items
    let r = measure(&Request {
        path: &path,
        part: 0,
        from: None,
        to: None,
        providers: vec![],
        all: false,
    })
    .unwrap();
    assert!(r.items.is_empty() && r.text().contains("no items"));
    // two items and a limit kept with the recording
    let mut s = Session::new();
    s.apply(Command::OpenPath {
        path: path.to_string_lossy().into(),
        part: 0,
    })
    .unwrap();
    s.apply(Command::Measure(MeasureCmd::On(true))).unwrap();
    s.apply(Command::Measure(MeasureCmd::Scope(Scope::Whole))).unwrap();
    for c in [item("swing", "pp(Q)", None), item("top", "max(Q) * 2", Some("Q"))] {
        s.apply(Command::Measure(MeasureCmd::Custom(c))).unwrap();
    }
    s.apply(Command::Measure(MeasureCmd::LimitText {
        line: "top".into(),
        quantity: Quantity::Custom,
        min: String::new(),
        max: "1.5".into(),
    }))
    .unwrap();
    while s.step_jobs(1 << 12) {}
    s.apply(Command::SaveMarkers).unwrap();
    let table = s.measures.table.clone().unwrap();
    let r = measure(&Request {
        path: &path,
        part: 0,
        from: None,
        to: None,
        providers: vec![],
        all: true,
    })
    .unwrap();
    assert_eq!(r.range, (0.0, 0.04096));
    let j = r.json();
    assert_eq!(j["format"], "wireskein-measures/1");
    let it = j["items"].as_array().unwrap();
    assert_eq!(it.len(), 2);
    assert_eq!(it[0]["name"], "swing");
    assert_eq!(it[0]["value"], 1.0);
    assert_eq!(it[0]["unit"], "V");
    assert!(it[0]["limit"].is_null() && it[0]["pass"].is_null());
    // on each cycle of Q: every one 2, over the limit
    assert_eq!(it[1]["each"], "Q");
    assert_eq!((it[1]["min"].as_f64(), it[1]["max"].as_f64()), (Some(2.0), Some(2.0)));
    let n = it[1]["n"].as_u64().unwrap();
    assert!(n > 30, "{n} cycles");
    assert_eq!(
        (it[1]["pass"].as_bool(), it[1]["failed"].as_u64()),
        (Some(false), Some(n))
    );
    assert_eq!(it[1]["limit"]["max"], 1.5);
    // the same as the session's own table, to the bit
    let mine = |name: &str| match table.lines.iter().find(|l| l.0 == name).map(|l| &l.2) {
        Some(LineStats::Custom(c)) => c.value,
        _ => panic!("no {name}"),
    };
    assert_eq!(it[0]["mean"].as_f64(), Some(mine("swing").mean));
    assert_eq!(it[1]["sd"].as_f64(), Some(mine("top").sd));
    assert!(j["table"]["lines"].as_array().is_some_and(|l| l.len() >= 3));
    let text = r.text();
    assert!(text.contains("swing  1.0000 V"), "{text}");
    assert!(
        text.contains("each cycle of Q") && text.contains(&format!("FAIL {n}/{n}")),
        "{text}"
    );
    // a window of it: 5 ms to 15 ms, about ten cycles
    let w = measure(&Request {
        path: &path,
        part: 0,
        from: Some(0.005),
        to: Some(0.015),
        providers: vec![],
        all: false,
    })
    .unwrap();
    assert_eq!(w.range, (0.005, 0.015));
    let n = w.items[1]["n"].as_u64().unwrap();
    assert!((9..=10).contains(&n), "{n} cycles");
    assert!(w.json().get("table").is_none());
    // an empty window refused
    assert!(
        measure(&Request {
            path: &path,
            part: 0,
            from: Some(0.02),
            to: Some(0.01),
            providers: vec![],
            all: false,
        })
        .is_err()
    );
    let _ = std::fs::remove_dir_all(&dir);
}
