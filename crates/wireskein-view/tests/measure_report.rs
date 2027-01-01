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
    // nothing kept: no items, the lines at a glance
    let r = measure(&Request {
        path: &path,
        part: 0,
        from: None,
        to: None,
        providers: vec![],
        all: false,
        sections: false,
        section: None,
        setup: None,
    })
    .unwrap();
    let text = r.text();
    let said: Vec<&str> = text.lines().collect();
    // (the digital line made of it first, then it)
    assert!(said[1].trim_start().starts_with("Edges "), "{text}");
    assert!(said[2].starts_with("Q_d ") && said[2].contains("1.0000 kHz"), "{text}");
    assert!(said[3].trim_start().starts_with("Min "), "{text}");
    assert!(said[4].starts_with("Q ") && said[4].contains("1.0000 V"), "{text}");
    assert!(said[5].contains("--setup FILE.json"), "{text}");
    assert!(r.items.is_empty() && r.text().contains("no items"));
    // as JSON each line's own values, in SI units
    let j = r.json();
    let line = |n: &str| j["lines"].as_array().unwrap().iter().find(|l| l["name"] == n).unwrap()["values"].clone();
    assert!((line("Q_d")["frequency"].as_f64().unwrap() - 1000.0).abs() < 1.0, "{j}");
    assert_eq!(line("Q")["pp"], 1.0);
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
        sections: false,
        section: None,
        setup: None,
    })
    .unwrap();
    assert_eq!(r.range, (0.0, 0.04096));
    let j = r.json();
    assert_eq!(j["format"], "wireskein-measures/1");
    assert!(j.get("lines").is_none());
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
    // the limit that failed said in a line (the command lines exit 1 with it)
    assert_eq!(r.failed(), Some(format!("limits failed: top {n}/{n}")));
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
        sections: false,
        section: None,
        setup: None,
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
            sections: false,
            section: None,
            setup: None,
        })
        .is_err()
    );
    // the setup taken out to a file (`unzip -p`) and worked out on a recording that keeps none, then saved into it
    let setup_file = dir.join("measures.json");
    let bytes = std::fs::read(&path).unwrap();
    let entry = wireskein_io::wsk::entry(&bytes, wireskein_io::markers::VIEW_MEASURES).unwrap();
    std::fs::write(&setup_file, entry).unwrap();
    let fresh = dir.join("b.wireskein");
    wireskein_io::write::write(&fresh, &capture(), &[]).unwrap();
    let setup = wireskein_view::measure_report::read_setup(&setup_file).unwrap();
    let ask = |setup: Option<serde_json::Value>| Request {
        path: &fresh,
        part: 0,
        from: None,
        to: None,
        providers: vec![],
        all: false,
        sections: false,
        section: None,
        setup,
    };
    let given = measure(&ask(Some(setup.clone()))).unwrap();
    assert_eq!(given.items, r.items);
    assert!(measure(&ask(None)).unwrap().items.is_empty());
    wireskein_view::measure_report::save_setup(&fresh, &setup).unwrap();
    assert_eq!(measure(&ask(None)).unwrap().items, r.items);
    // not such a file: refused with its name
    assert!(
        wireskein_view::measure_report::read_setup(&path)
            .unwrap_err()
            .contains("not a wireskein-view-measures/1 file")
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn each_section_the_recording_keeps_worked_out_over_its_window() {
    let dir = std::env::temp_dir().join(format!("wireskein-view-measure-sections-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.wireskein");
    wireskein_io::write::write(&path, &capture(), &[]).unwrap();
    let mut s = Session::new();
    s.apply(Command::OpenPath {
        path: path.to_string_lossy().into(),
        part: 0,
    })
    .unwrap();
    s.apply(Command::Measure(MeasureCmd::Custom(item(
        "top",
        "max(Q) * 2",
        Some("Q"),
    ))))
    .unwrap();
    s.apply(Command::Measure(MeasureCmd::LimitText {
        line: "top".into(),
        quantity: Quantity::Custom,
        min: String::new(),
        max: "1.5".into(),
    }))
    .unwrap();
    while s.step_jobs(1 << 12) {}
    s.apply(Command::SaveMarkers).unwrap();
    // verify --mark's sections: 5 ms to 15 ms and 20 ms to 30 ms
    let v = r#"{"format": "wireskein-verdicts/1", "by": "verify", "verdicts": [
        {"t": 5000, "end": 15000, "part": 0, "path": "t/a", "status": "ok", "checks": []},
        {"t": 20000, "end": 30000, "part": 0, "path": "t/b", "status": "ng", "checks": []}]}"#;
    wireskein_io::markers::put(&path, wireskein_io::markers::VERDICTS, v.as_bytes()).unwrap();
    let req = |sections| Request {
        path: &path,
        part: 0,
        from: None,
        to: None,
        providers: vec![],
        all: false,
        sections,
        section: None,
        setup: None,
    };
    let r = measure(&req(true)).unwrap();
    assert!(r.is_by_section());
    let j = r.json();
    assert_eq!(j["format"], "wireskein-measures/1");
    let secs = j["sections"].as_array().unwrap();
    let paths: Vec<&str> = secs.iter().map(|x| x["path"].as_str().unwrap()).collect();
    assert_eq!(paths.len(), 2);
    assert!(paths.contains(&"t/a") && paths.contains(&"t/b"), "{paths:?}");
    for x in secs {
        assert_eq!(x["file"], "a.wireskein");
        let n = x["items"][0]["n"].as_u64().unwrap();
        assert!((9..=10).contains(&n), "{n} cycles in {}", x["path"]);
        let (a, b) = (x["range"][0].as_f64().unwrap(), x["range"][1].as_f64().unwrap());
        assert!((b - a - 0.01).abs() < 1e-9, "{a} .. {b}");
    }
    let b = secs.iter().find(|x| x["path"] == "t/b").unwrap();
    assert_eq!(b["status"], "ng");
    let text = r.text();
    assert!(
        text.contains("section t/a (ok): a.wireskein") && text.contains("section t/b (ng)"),
        "{text}"
    );
    let why = r.failed().unwrap();
    assert!(
        why.starts_with("limits failed: ") && why.contains("t/a: top") && why.contains("t/b: top"),
        "{why}"
    );
    // not asked by section: the whole part, as before
    let w = measure(&req(false)).unwrap();
    assert!(!w.is_by_section() && w.json().get("sections").is_none());

    // by name (a glob, by section by itself), a window within each: 2 ms to 6 ms of t/b's, 2 ms to its end
    let sec = |section, from, to| Request {
        section,
        from,
        to,
        ..req(false)
    };
    let r = measure(&sec(Some("*/b"), Some(0.002), Some(0.006))).unwrap();
    let j = r.json();
    let secs = j["sections"].as_array().unwrap();
    assert_eq!(secs.len(), 1);
    assert_eq!(secs[0]["path"], "t/b");
    let range = |x: &serde_json::Value| (x["range"][0].as_f64().unwrap(), x["range"][1].as_f64().unwrap());
    let (a, b) = range(&secs[0]);
    assert!((a - 0.022).abs() < 1e-9 && (b - 0.026).abs() < 1e-9, "{a} .. {b}");
    let n = secs[0]["items"][0]["n"].as_u64().unwrap();
    assert!((3..=4).contains(&n), "{n} cycles in 4 ms");
    let r = measure(&sec(Some("t/*"), Some(0.002), Some(1.0))).unwrap();
    let j = r.json();
    let secs = j["sections"].as_array().unwrap();
    assert_eq!(secs.len(), 2);
    for x in secs {
        let (a, b) = range(x);
        assert!((b - a - 0.008).abs() < 1e-9, "{a} .. {b}: cut at the section's end");
    }
    // a window past a section's end, a glob no section matches: refused, why said
    let e = measure(&sec(Some("t/a"), Some(0.02), None)).err().unwrap();
    assert!(e.contains("t/a: an empty window"), "{e}");
    let e = measure(&sec(Some("nothing*"), None, None)).err().unwrap();
    assert!(e.contains("no section") && e.contains("nothing*"), "{e}");
    let _ = std::fs::remove_dir_all(&dir);
}
