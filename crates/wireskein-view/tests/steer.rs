//! The automatic reading steered (hints: "not this", "it is this", "one bus"; definitions directories), the
//! terminals of the text read on a bus, and the analysis written out (the document, the annotation rows in the
//! file): all through `apply`, on made-up recordings.

use std::sync::Arc;
use wireskein_view::analysis::Verdict;
use wireskein_view::analysis_export::ExportWhat;
use wireskein_view::command::Command;
use wireskein_view::document::{Document, Source};
use wireskein_view::hints::Hint;
use wireskein_view::protocols::ManualBus;
use wireskein_view::session::Delivery;
use wireskein_view::terminal::{TermId, TermSource};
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

/// A controller asking an instrument over a UART pair: SCPI queries on TX, answers on RX.
fn scpi_capture() -> wireskein_io::Capture {
    let (mut tx, mut rx) = (vec![], vec![]);
    let qs: [&[u8]; 4] = [b"*IDN?\n", b"MEAS:VOLT?\n", b"MEAS:CURR?\n", b"SYST:ERR?\n"];
    let answers: [&[u8]; 4] = [
        b"ACME Instruments Model One\n",
        b"Volts high\n",
        b"Current low\n",
        b"No error\n",
    ];
    let mut t: Tick = 1000;
    for k in 0..24 {
        tx.push((t, qs[k % 4]));
        t += qs[k % 4].len() as Tick * 1000 + 5000;
        rx.push((t, answers[k % 4]));
        t += answers[k % 4].len() as Tick * 1000 + 20_000;
    }
    capture(t + 10_000, vec![uart("TX", &tx), uart("RX", &rx)])
}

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

fn open(cap: wireskein_io::Capture) -> Session {
    let mut s = Session::new();
    let doc = Document::from_capture(cap.clone(), "test", Source::Memory(Arc::new(cap)), 0, &[], &[]).unwrap();
    s.open(doc);
    s.apply(Command::Resize { width: 1000.0 }).unwrap();
    s.apply(Command::Fit).unwrap();
    run_jobs(&mut s);
    s
}

fn bytes_of(cap: &wireskein_io::Capture) -> Vec<u8> {
    let mut out = std::io::Cursor::new(vec![]);
    wireskein_io::write::write_wireskein_to(&mut out, cap, &[]).unwrap();
    out.into_inner()
}

fn run_jobs(s: &mut Session) {
    while s.step_jobs(1 << 12) {}
}

fn claims(s: &Session) -> Vec<(String, Vec<String>)> {
    s.analysis()
        .map(|a| {
            a.claims
                .iter()
                .map(|c| {
                    let mut ls: Vec<String> = c.roles.iter().map(|(_, l)| l.clone()).collect();
                    ls.sort();
                    (c.protocol.clone(), ls)
                })
                .collect()
        })
        .unwrap_or_default()
}

#[test]
fn not_this_reads_again_without_the_reading_and_the_hint_goes_again() {
    let mut s = open(wireskein_view::synth::i2c_capture(40, 7));
    let i2c = ("i2c".to_string(), vec!["scl".to_string(), "sda".to_string()]);
    assert!(claims(&s).contains(&i2c), "{:?}", claims(&s));
    let c = &s.analysis().unwrap().claims[0];
    let not = Hint::not_claim(c);
    assert_eq!(
        not,
        Hint::Not {
            protocol: "i2c".into(),
            lines: vec!["scl".into(), "sda".into()]
        }
    );
    s.apply(Command::AddHint(not.clone())).unwrap();
    assert_eq!(s.hints, vec![not.clone()]);
    assert_eq!(
        s.analysis_hints()["reject"],
        serde_json::json!([{"protocol": "i2c", "lines": ["scl", "sda"]}])
    );
    run_jobs(&mut s);
    assert!(!claims(&s).contains(&i2c), "{:?}", claims(&s));
    // the same hint twice is kept once; a hint naming a line the recording has not is refused
    s.apply(Command::AddHint(not.clone())).unwrap();
    assert_eq!(s.hints.len(), 1);
    assert!(
        s.apply(Command::AddHint(Hint::Group {
            lines: vec!["scl".into(), "nope".into()]
        }))
        .is_err()
    );
    assert_eq!(s.hints.len(), 1);
    // the hint let go: read as before
    s.apply(Command::RemoveHint(0)).unwrap();
    run_jobs(&mut s);
    assert!(s.hints.is_empty());
    assert!(claims(&s).contains(&i2c));
    // "it is I2C on these lines": a hint the reading keeps to (the claim stands)
    s.apply(Command::AddHint(Hint::Is(ManualBus {
        protocol: "i2c".into(),
        pins: vec![("scl".into(), "scl".into()), ("sda".into(), "sda".into())],
        params: Default::default(),
    })))
    .unwrap();
    run_jobs(&mut s);
    assert!(claims(&s).contains(&i2c));
    assert_eq!(s.analysis_hints()["pins"]["sda"]["role"], "sda");
    // "one bus" of both lines, then cleared
    s.apply(Command::AddHint(Hint::group_of_claim(&s.analysis().unwrap().claims[0])))
        .unwrap();
    run_jobs(&mut s);
    assert!(claims(&s).contains(&i2c));
    s.apply(Command::ClearHints).unwrap();
    run_jobs(&mut s);
    assert!(s.hints.is_empty() && s.analysis_hints() == serde_json::json!({}));
    // the palette's "analyze again" reads with the hints in use
    s.apply(Command::AddHint(not.clone())).unwrap();
    assert_eq!(
        s.command_for("analysis.run"),
        Some(Command::Analyze {
            hints: s.analysis_hints()
        })
    );
}

#[test]
fn it_is_with_settings_narrows_the_reading() {
    // the "it is…" form's settings take effect: the answers' line, 8N1, read only under the settings given
    let mut s = open(scpi_capture());
    let rx = ("uart".to_string(), vec!["RX".to_string()]);
    assert!(claims(&s).contains(&rx), "{:?}", claims(&s));
    let is = |params: serde_json::Value| {
        Hint::Is(ManualBus {
            protocol: "uart".into(),
            pins: vec![("data".into(), "RX".into())],
            params: params.as_object().cloned().unwrap(),
        })
    };
    // the settings the line keeps to: the claim stands, read so
    s.apply(Command::AddHint(is(
        serde_json::json!({"baud": 10000, "data_bits": 8, "parity": "none", "stop_bits": 1}),
    )))
    .unwrap();
    assert_eq!(
        s.analysis_hints()["buses"][0]["params"]["parity"],
        serde_json::json!("none")
    );
    run_jobs(&mut s);
    assert!(claims(&s).contains(&rx), "{:?}", claims(&s));
    // a parity the characters do not hold: no UART on the line
    s.apply(Command::ClearHints).unwrap();
    s.apply(Command::AddHint(is(
        serde_json::json!({"data_bits": 7, "parity": "odd"}),
    )))
    .unwrap();
    run_jobs(&mut s);
    assert!(!claims(&s).contains(&rx), "{:?}", claims(&s));
    // the other line read as before
    assert!(claims(&s).contains(&("uart".to_string(), vec!["TX".to_string()])));
}

/// A bus added by hand stands beside what is found on the other lines, shown in the list; the lines it takes are not
/// read twice, a hint of them says nothing of the others, and one of the others steers their reading.
#[test]
fn a_bus_added_by_hand_leaves_the_other_lines_to_the_analysis() {
    let mut s = open(scpi_capture());
    let before = claims(&s);
    let (tx, rx) = (
        ("uart".to_string(), vec!["TX".to_string()]),
        ("uart".to_string(), vec!["RX".to_string()]),
    );
    assert!(before.contains(&tx) && before.contains(&rx), "{before:?}");
    let baud = (s.analysis().unwrap().claims.iter())
        .find(|c| c.protocol == "uart" && c.roles.iter().any(|r| r.1 == "RX"))
        .and_then(|c| c.params["baud"].as_f64())
        .unwrap();
    s.apply(Command::AddManualBus(ManualBus {
        protocol: "uart".into(),
        pins: vec![("data".into(), "RX".into())],
        params: serde_json::json!({"baud": baud.round() as i64})
            .as_object()
            .cloned()
            .unwrap(),
    }))
    .unwrap();
    // a job's request carries both (the web's worker reads it)
    let (job, req) = s.take_remote_job().unwrap();
    assert!(req["decode"]["buses"].is_array() && req["rest"].is_object(), "{req}");
    let d = s.doc.as_ref().unwrap();
    let names: Vec<String> = d.lines.iter().map(|l| l.name.clone()).collect();
    let a = wireskein_view::job::output_of(&req, d.job_document(&req), 0, &names);
    s.finish_job_with(job, Some(wireskein_view::job::JobOutput::Analysis(a)));
    run_jobs(&mut s);
    let on = |s: &wireskein_view::Session, line: &str| -> Vec<Verdict> {
        (s.analysis().unwrap().claims.iter())
            .filter(|c| c.roles.iter().any(|r| r.1 == line))
            .map(|c| c.verdict.clone())
            .collect()
    };
    assert_eq!(on(&s, "RX"), [Verdict::Declared]);
    assert!(!on(&s, "TX").is_empty() && !on(&s, "TX").contains(&Verdict::Declared));
    // the one added is what the list shows
    let shown = s.lists[0].claim;
    assert_eq!(s.analysis().unwrap().claims[shown].verdict, Verdict::Declared);
    // its characters as a terminal shows them, as those of a line found
    let source = TermSource::Claim(shown);
    let said: Vec<u8> = (wireskein_view::terminal::chars_of(s.analysis().unwrap(), source).iter())
        .map(|c| c.byte)
        .collect();
    assert!(String::from_utf8_lossy(&said).contains("Volts high"), "{said:?}");
    // a hint of a line left steers its reading
    let not = Hint::Not {
        protocol: "uart".into(),
        lines: vec!["TX".into()],
    };
    s.apply(Command::AddHint(not)).unwrap();
    run_jobs(&mut s);
    assert_eq!(on(&s, "RX"), [Verdict::Declared]);
    assert!(!claims(&s).contains(&tx), "{:?}", claims(&s));
}

#[test]
fn a_hint_of_the_lines_of_a_bus_added_by_hand_waits() {
    let mut s = open(wireskein_view::synth::i2c_capture(20, 3));
    s.apply(Command::AddManualBus(ManualBus {
        protocol: "i2c".into(),
        pins: vec![("scl".into(), "scl".into()), ("sda".into(), "sda".into())],
        params: Default::default(),
    }))
    .unwrap();
    run_jobs(&mut s);
    let c = &s.analysis().unwrap().claims[0];
    s.apply(Command::AddHint(Hint::not_claim(c))).unwrap();
    run_jobs(&mut s);
    // the decode by hand stands; the hint is kept for the automatic reading
    assert_eq!(claims(&s)[0].0, "i2c");
    assert_eq!(s.hints.len(), 1);
    s.apply(Command::RemoveManualBus(0)).unwrap();
    run_jobs(&mut s);
    assert!(!claims(&s).iter().any(|c| c.0 == "i2c"), "{:?}", claims(&s));
}

#[test]
fn a_terminal_of_each_line_and_of_the_pair_read_together() {
    let mut s = open(scpi_capture());
    let cs = claims(&s);
    assert!(cs.contains(&("uart".into(), vec!["TX".into()])), "{cs:?}");
    assert!(cs.contains(&("uart".into(), vec!["RX".into()])), "{cs:?}");
    let sources = s.terminal_sources();
    let titles: Vec<&str> = sources.iter().map(|(_, t)| t.as_str()).collect();
    assert!(titles.iter().any(|t| t.starts_with("scpi")), "{titles:?} {cs:?}");
    let tx = sources
        .iter()
        .find(|(_, t)| t.contains("TX") && t.starts_with("uart"))
        .unwrap()
        .0;
    s.apply(Command::AddTerminal { source: Some(tx) }).unwrap();
    let id = s.terminals[0].id;
    assert_eq!(s.terminal_len(id), 24);
    let rows = s.terminal_rows(id, 0, 3);
    assert_eq!(
        rows.iter().map(|r| r.text.as_str()).collect::<Vec<_>>(),
        ["*IDN?", "MEAS:VOLT?", "MEAS:CURR?"]
    );
    assert!(rows.iter().all(|r| r.complete && !r.error));
    // the filter (any case)
    s.apply(Command::TerminalFilter {
        term: id,
        query: "meas volt".into(),
    })
    .unwrap();
    assert_eq!(s.terminal_len(id), 6);
    // a line chosen: shown in the view (its time in it), the terminal stays
    s.apply(Command::ShowTerminalLine { term: id, row: 1 }).unwrap();
    let line = s.terminal_rows(id, 1, 1)[0].clone();
    assert!(line.selected);
    let vp = s.view().vp;
    let lines = s.terminals[0].clone();
    let _ = lines;
    let first = s.terminal_rows(id, 0, 1);
    assert_eq!(first[0].text, "MEAS:VOLT?");
    assert!(vp.span() < s.doc.as_ref().unwrap().n_ticks as f64);
    assert_eq!(s.take_terminal_scroll(id), None);
    // following: the view moved elsewhere, the terminal to the line there
    s.apply(Command::TerminalFilter {
        term: id,
        query: String::new(),
    })
    .unwrap();
    s.apply(Command::Fit).unwrap();
    let r = s.take_terminal_scroll(id).unwrap();
    assert!(r > 0 && r < 24);
    assert_eq!(s.take_terminal_scroll(id), None);
    s.apply(Command::TerminalFollow { term: id, on: false }).unwrap();
    s.apply(Command::ZoomIn).unwrap();
    assert_eq!(s.take_terminal_scroll(id), None);
    // the pair: both lines in time, each by its side; copied as text
    let pair = sources.iter().find(|(_, t)| t.starts_with("scpi")).unwrap().0;
    assert!(matches!(pair, TermSource::Relation(_)));
    s.apply(Command::TerminalShow {
        term: id,
        source: Some(pair),
    })
    .unwrap();
    assert_eq!(s.terminal_len(id), 48);
    let rows = s.terminal_rows(id, 0, 2);
    assert_eq!((rows[0].text.as_str(), rows[0].side), ("*IDN?", 0));
    assert_eq!((rows[1].text.as_str(), rows[1].side), ("ACME Instruments Model One", 1));
    let text = s.terminal_text(id);
    assert!(
        text.lines().nth(1).unwrap().ends_with("\t< ACME Instruments Model One"),
        "{text}"
    );
    // in hex, cut at silences
    s.apply(Command::TerminalHex {
        term: id,
        hex: Some(true),
    })
    .unwrap();
    assert_eq!(s.terminal_rows(id, 0, 1)[0].text, "2a 49 44 4e 3f 0a");
    s.apply(Command::CloseTerminal(id)).unwrap();
    assert!(s.terminals.is_empty());
    assert!(s.apply(Command::CloseTerminal(TermId(99))).is_err());
}

#[test]
fn the_analysis_exported_as_analyze_writes_it() {
    let cap = wireskein_view::synth::i2c_capture(30, 5);
    let bytes = bytes_of(&cap);
    let mut s = Session::new();
    s.apply(Command::OpenBytes {
        name: "i2c.wireskein".into(),
        bytes: bytes.clone(),
        part: 0,
    })
    .unwrap();
    run_jobs(&mut s);
    s.apply(Command::AddHint(Hint::Group {
        lines: vec!["scl".into(), "sda".into()],
    }))
    .unwrap();
    run_jobs(&mut s);
    while s.take_delivery().is_some() {}
    s.apply(Command::ExportAnalysis).unwrap();
    assert!(s.jobs().iter().any(|j| j.kind == wireskein_view::job::JobKind::Export));
    run_jobs(&mut s);
    let Some(Delivery::Outcome(Outcome::Text { name, mime, text })) = s.take_delivery() else {
        panic!("no export")
    };
    assert_eq!((name.as_str(), mime), ("i2c.analysis.json", "application/json"));
    let doc: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(doc["format"], "wireskein-analysis/1");
    assert_eq!(doc["hints"], serde_json::json!({"groups": [["scl", "sda"]]}));
    assert_eq!(doc["capture"]["file"], "i2c.wireskein");
    assert_eq!(doc["capture"]["sha256"], wireskein_analysis::sha256_bytes(&bytes));
    assert_eq!(doc["capture"]["tick_hz"], serde_json::json!([10_000_000, 1]));
    let c = &doc["parts"][0]["claims"][0];
    assert_eq!(c["protocol"], "i2c");
    assert!(c["layers"]["transactions"].as_array().is_some_and(|a| a.len() == 30));
    // the claims as the command line's analyze gives them for the same part and hints
    let lines = &cap.parts[0].lines;
    let (want, _) = wireskein_analysis::analyze_lines(
        lines,
        1e7,
        cap.parts[0].ticks,
        &s.analysis_hints(),
        &wireskein_analysis::Shape::of("all"),
    )
    .unwrap();
    assert_eq!(doc["parts"][0]["claims"].as_array().unwrap().len(), want.len());
    assert_eq!(c["layers"]["transactions"], want[0]["layers"]["transactions"]);
    // the same through the request a worker runs (the web)
    let req = wireskein_view::analysis_export::ExportWork::request_of(ExportWhat::Analysis, &s.analysis_hints(), None);
    let d = s.doc.as_ref().unwrap().job_document(&req).unwrap();
    let out = wireskein_view::job::output_for(&req, Ok(d), 0, &[]);
    let wireskein_view::job::JobOutput::Export { what, text: Ok(t) } = out else {
        panic!()
    };
    assert_eq!(what, ExportWhat::Analysis);
    let d2: serde_json::Value = serde_json::from_str(&t).unwrap();
    assert_eq!(d2["parts"], doc["parts"]);
    // a made-up recording has none (the hint not saved let go without a question)
    s.ask_unsaved = false;
    s.apply(Command::OpenSynth {
        changes: 10_000,
        lines: 2,
    })
    .unwrap();
    assert!(s.apply(Command::ExportAnalysis).is_err());
}

#[test]
fn annotations_kept_in_a_file_held_in_memory_and_the_hints_with_the_markers() {
    let cap = wireskein_view::synth::i2c_capture(12, 9);
    let bytes = bytes_of(&cap);
    let mut s = Session::new();
    s.apply(Command::OpenBytes {
        name: "a.wireskein".into(),
        bytes,
        part: 0,
    })
    .unwrap();
    run_jobs(&mut s);
    s.apply(Command::SaveAnnotations).unwrap();
    run_jobs(&mut s);
    let Some(Delivery::Outcome(Outcome::File { name, bytes, .. })) = s.take_delivery() else {
        panic!("no file")
    };
    assert_eq!(name, "a.wireskein");
    let e = wireskein_io::wsk::entry(&bytes[..], "decode/annotations.json").unwrap();
    let doc: serde_json::Value = serde_json::from_slice(&e).unwrap();
    assert_eq!(doc["format"], "wireskein-annotations/1");
    assert_eq!(doc["rows"][0]["name"], "i2c transactions");
    assert_eq!(doc["rows"][0]["items"].as_array().unwrap().len(), 12);
    // the hints written with the markers, read back when the file is opened again
    let h = Hint::Not {
        protocol: "uart".into(),
        lines: vec!["sda".into()],
    };
    s.apply(Command::AddHint(h.clone())).unwrap();
    let Outcome::File { bytes, .. } = s.apply(Command::SaveMarkers).unwrap() else {
        panic!("no file")
    };
    let e = wireskein_io::wsk::entry(&bytes[..], "view/hints.json").unwrap();
    let v: serde_json::Value = serde_json::from_slice(&e).unwrap();
    assert_eq!(v["format"], "wireskein-view-hints/1");
    assert_eq!(v["hints"]["reject"][0]["lines"], serde_json::json!(["sda"]));
    let mut s2 = Session::new();
    s2.apply(Command::OpenBytes {
        name: "a.wireskein".into(),
        bytes: bytes.to_vec(),
        part: 0,
    })
    .unwrap();
    assert_eq!(s2.hints, vec![h]);
    // the first analysis was read with them
    assert!(
        s2.jobs()
            .iter()
            .any(|j| j.kind == wireskein_view::job::JobKind::Analysis)
    );
    // another recording starts with none
    s2.apply(Command::OpenBytes {
        name: "b.wireskein".into(),
        bytes: bytes_of(&cap),
        part: 0,
    })
    .unwrap();
    assert!(s2.hints.is_empty());
}

#[cfg(feature = "native")]
#[test]
fn annotations_written_into_the_file_and_definitions_read() {
    let dir = std::env::temp_dir().join(format!("wireskein-view-steer-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("a.wireskein");
    wireskein_io::write::write(&path, &wireskein_view::synth::i2c_capture(10, 2), &[]).unwrap();
    let mut s = Session::new();
    s.apply(Command::OpenPath {
        path: path.to_string_lossy().into(),
        part: 0,
    })
    .unwrap();
    run_jobs(&mut s);
    s.apply(Command::SaveAnnotations).unwrap();
    run_jobs(&mut s);
    assert_eq!(s.take_delivery(), Some(Delivery::Notice("msg.annotations_saved")));
    let got = wireskein_io::markers::entries(&path, "decode/annotations.json").unwrap();
    let doc: serde_json::Value = serde_json::from_slice(&got[0].1).unwrap();
    assert_eq!(doc["rows"][0]["items"].as_array().unwrap().len(), 10);
    // the file is as the session knows it: a save after it does not ask
    assert!(!s.file_changed_on_disk());
    // a definitions directory: its device packs read, its protocol tables kept to run
    let defs = dir.join("defs");
    std::fs::create_dir_all(defs.join("devices/i2c")).unwrap();
    std::fs::create_dir_all(defs.join("protocols")).unwrap();
    std::fs::write(defs.join("protocols/acme_link.toml"), "").unwrap();
    s.apply(Command::SetDefinitions(vec![
        defs.to_string_lossy().into(),
        dir.join("nowhere").to_string_lossy().into(),
    ]))
    .unwrap();
    let d = &s.definitions[0];
    assert!(d.error.is_none() && d.devices.as_deref().is_some_and(|x| x.ends_with("devices")));
    assert!(d.dialects.is_empty());
    assert_eq!(d.tables[0].path, "protocols/acme_link.toml");
    assert!(s.definitions[1].error.is_some());
    assert_eq!(s.analysis_hints()["device_dirs"].as_array().unwrap().len(), 1);
    // the part read again with them
    assert!(
        s.jobs()
            .iter()
            .any(|j| j.kind == wireskein_view::job::JobKind::Analysis
                && j.state == wireskein_view::job::JobState::Pending)
    );
    run_jobs(&mut s);
    assert!(claims(&s).iter().any(|c| c.0 == "i2c"));
    // a directory with tables at its top is refused
    std::fs::write(dir.join("defs/top.toml"), "").unwrap();
    s.apply(Command::SetDefinitions(vec![defs.to_string_lossy().into()]))
        .unwrap();
    assert!(
        s.definitions[0]
            .error
            .as_deref()
            .is_some_and(|e| e.contains("top.toml"))
    );
    assert_eq!(s.analysis_hints(), serde_json::json!({}));
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn definitions_read_from_files_without_a_disk() {
    use wireskein_view::hints::{DefinitionFile, DefinitionFiles};
    let f = |path: &str, text: &str| DefinitionFile {
        path: path.into(),
        text: text.into(),
    };
    let set = |name: &str, files: Vec<DefinitionFile>| DefinitionFiles {
        name: name.into(),
        files,
    };
    let sht = include_str!("../../../src/wireskein/decl/devices/i2c/sensirion/sht30.toml");
    let acme = sht.replacen("\"SHT30\"", "\"ACME30\"", 1);
    let mut s = open(wireskein_view::synth::i2c_capture(30, 5));
    // a directory chosen in the browser: its packs and protocol tables kept with their texts
    let defs = set(
        "defs",
        vec![
            f("devices/i2c/acme/acme30.toml", &acme),
            f("protocols/acme_link.toml", ""),
            f("README.md", "not read"),
        ],
    );
    s.apply(Command::SetDefinitionFiles(vec![defs.clone()])).unwrap();
    let d = &s.definitions[0];
    assert!(d.error.is_none() && d.from_files, "{:?}", d.error);
    assert_eq!(d.devices.as_deref(), Some("defs/devices"));
    assert!(d.dialects.is_empty());
    assert_eq!(d.tables[0].path, "protocols/acme_link.toml");
    assert_eq!(d.packs.len(), 1);
    let h = s.analysis_hints();
    assert!(h.get("device_dirs").is_none());
    assert_eq!(h["device_packs"][0][0]["rel"], "i2c/acme/acme30.toml");
    // the part read again with them
    assert!(
        s.jobs()
            .iter()
            .any(|j| j.kind == wireskein_view::job::JobKind::Analysis
                && j.state == wireskein_view::job::JobState::Pending)
    );
    run_jobs(&mut s);
    // a pack chosen alone: under its bus's folder; a table at the top that is no pack: refused
    s.apply(Command::SetDefinitionFiles(vec![
        defs.clone(),
        set("one", vec![f("acme30.toml", &acme)]),
        set("bad", vec![f("top.toml", "[protocol]\n")]),
    ]))
    .unwrap();
    assert_eq!(s.definitions[1].packs[0].0, "i2c/acme30.toml");
    assert!(
        s.definitions[2]
            .error
            .as_deref()
            .is_some_and(|e| e.contains("top.toml"))
    );
    assert_eq!(s.analysis_hints()["device_packs"].as_array().unwrap().len(), 2);
    // none, then one again; the same once more: nothing read again
    s.apply(Command::SetDefinitionFiles(vec![])).unwrap();
    assert!(s.definitions.is_empty());
    s.apply(Command::SetDefinitionFiles(vec![defs.clone()])).unwrap();
    run_jobs(&mut s);
    s.apply(Command::SetDefinitionFiles(vec![defs.clone()])).unwrap();
    assert!(
        !s.jobs()
            .iter()
            .any(|j| j.state == wireskein_view::job::JobState::Pending)
    );
    // the directories on a disk set apart from them, before them
    s.apply(Command::SetDefinitions(vec!["/nowhere".into()])).unwrap();
    assert_eq!(
        s.definitions.iter().map(|d| d.dir.as_str()).collect::<Vec<_>>(),
        ["/nowhere", "defs"]
    );
    // the exported analysis does not carry the packs' texts
    run_jobs(&mut s);
    while s.take_delivery().is_some() {}
    s.apply(Command::ExportAnalysis).unwrap();
    run_jobs(&mut s);
    let Some(Delivery::Outcome(Outcome::Text { text, .. })) = s.take_delivery() else {
        panic!("no export")
    };
    assert!(
        !text.contains("device_packs") && !text.contains("ACME30\""),
        "{}",
        &text[..400.min(text.len())]
    );
}
