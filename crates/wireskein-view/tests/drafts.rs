//! Definitions written in the app (`drafts`, gui-study §18.140): kept by the session's commands, refused with why,
//! put on the recording at once: a device pack and a protocol table by the analysis here (a table by the core's
//! `declared`, compared with Python's `wireskein.tables` in its place when a python3 with numpy is there). The truth of the protocol is
//! what an OEP probe sent with ESP-IDF's UART driver (examples/protocols/demo_link_p4.truth.json).

use std::sync::Arc;
use wireskein_view::command::Command;
use wireskein_view::document::{Document, Source};
use wireskein_view::drafts::{DraftKind, TEMPLATES, Tone};
use wireskein_view::hints::DefinitionFile;
use wireskein_view::job::{JobKind, JobState};
use wireskein_view::{Session, Tick};

/// The provider is the process's: the tests that put one in, and those that look at a score it raises otherwise, go
/// one after another.
static PROVIDER: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn one_at_a_time() -> std::sync::MutexGuard<'static, ()> {
    PROVIDER.lock().unwrap_or_else(|e| e.into_inner())
}

fn run_jobs(s: &mut Session) {
    while s.step_jobs(1 << 12) {}
}

fn pending_analysis(s: &Session) -> bool {
    s.jobs()
        .iter()
        .any(|j| j.kind == JobKind::Analysis && j.state == JobState::Pending)
}

fn example(name: &str) -> String {
    format!("{}/../../examples/protocols/{name}", env!("CARGO_MANIFEST_DIR"))
}

/// An I2C bus at 100 ticks a bit: each (address, read, bytes) a transaction, acknowledged.
fn i2c(txs: &[(u8, bool, &[u8])]) -> wireskein_io::Capture {
    let b: Tick = 100;
    let mut r = wireskein_view::synth::Recorder::new(&[1, 1]);
    let byte = |r: &mut wireskein_view::synth::Recorder, t: &mut Tick, v: u8, ack: u8| {
        for k in (0..8).rev() {
            r.set(1, *t + b / 4, (v >> k) & 1);
            r.set(0, *t + b / 2, 1);
            r.set(0, *t + b, 0);
            *t += b;
        }
        r.set(1, *t + b / 4, ack);
        r.set(0, *t + b / 2, 1);
        r.set(0, *t + b, 0);
        *t += b;
    };
    let mut t: Tick = 2000;
    for &(addr, read, bytes) in txs {
        r.set(1, t, 0);
        r.set(0, t + b / 2, 0);
        t += b / 2;
        byte(&mut r, &mut t, (addr << 1) | read as u8, 0);
        for (k, &v) in bytes.iter().enumerate() {
            byte(&mut r, &mut t, v, (read && k + 1 == bytes.len()) as u8);
        }
        r.set(1, t + b / 4, 0);
        r.set(0, t + b / 2, 1);
        r.set(1, t + 3 * b / 4, 1);
        t += b + 20 * b;
    }
    let lines = ["scl", "sda"]
        .iter()
        .enumerate()
        .map(|(i, n)| wireskein_io::Line {
            name: (*n).into(),
            initial: 1,
            edges: std::mem::take(&mut r.edges[i]),
            step: 1,
            phase: 0,
            reduction: None,
            acquisition: Default::default(),
        })
        .collect();
    wireskein_io::Capture {
        kind: wireskein_io::Kind::WireSkein,
        tick_hz: (10_000_000, 1),
        id: None,
        complete: true,
        lost: vec![],
        layout: "timeline".into(),
        n_parts: 1,
        meta: Default::default(),
        parts: vec![wireskein_io::Part {
            part: 0,
            parts: None,
            ticks: t + 2000,
            tick0: Some(0),
            meta: Default::default(),
            lines,
            events: vec![],
            analog: vec![],
            skipped: vec![],
        }],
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

#[test]
fn a_device_pack_written_here_is_read_at_once() {
    let mut txs: Vec<(u8, bool, &[u8])> = vec![];
    for _ in 0..12 {
        txs.push((0x40, false, &[0x0F]));
        txs.push((0x40, true, &[0x42]));
        txs.push((0x40, false, &[0x10]));
        txs.push((0x40, true, &[0x12, 0x34]));
    }
    let mut s = open(i2c(&txs));
    assert!(s.analysis().unwrap().claims.iter().any(|c| c.protocol == "i2c"));
    let (_, path, text) = TEMPLATES[2];
    s.apply(Command::PutDraft {
        path: path.into(),
        text: text.into(),
    })
    .unwrap();
    assert_eq!(s.drafts.len(), 1);
    assert!(pending_analysis(&s), "the part read again");
    assert_eq!(s.analysis_hints()["device_packs"][0][0]["rel"], "i2c/my/sensor.toml");
    run_jobs(&mut s);
    let rows = s.draft_rows();
    assert!(matches!(&rows[0].kind, Ok(DraftKind::Device { name, .. }) if name == "MySensor"));
    assert_eq!(rows[0].found_on.len(), 1, "{rows:?}");
    // its device's messages are a layer of the bus, as the analysis here shows any device a pack identifies
    let a = s.analysis().unwrap();
    let c = a.claims.iter().find(|c| c.protocol == "i2c").unwrap();
    let l = c.layers.iter().find(|l| l.name == "MySensor").unwrap();
    assert!(l.len() >= 24, "{}", l.len());
    let lines = rows[0].lines(wireskein_view::Lang::En);
    assert_eq!(lines[1].0, Tone::Pass);
    // the same again: nothing read again
    s.apply(Command::PutDraft {
        path: path.into(),
        text: text.into(),
    })
    .unwrap();
    assert!(!pending_analysis(&s));
    // refused: the place, a pack of another bus in its folder; kept as it was
    for (p, t, why) in [
        ("devices/spi/my/sensor.toml", text, "its folder"),
        ("sensor.toml", text, "holds devices/"),
        ("devices/i2c/my/sensor.toml", "format = ", "sensor.toml"),
    ] {
        let e = s
            .apply(Command::PutDraft {
                path: p.into(),
                text: t.into(),
            })
            .unwrap_err();
        assert!(e.contains(why), "{e} / {why}");
    }
    assert_eq!(s.drafts.len(), 1);
    // let go: read again without it
    s.apply(Command::RemoveDraft(path.into())).unwrap();
    assert!(s.drafts.is_empty() && pending_analysis(&s));
    run_jobs(&mut s);
    assert!(
        !s.analysis()
            .unwrap()
            .claims
            .iter()
            .any(|c| c.layers.iter().any(|l| l.name == "MySensor"))
    );
    assert!(s.apply(Command::RemoveDraft(path.into())).is_err());
    // all at once (another tab's, the settings'): one refused, none kept
    let good = DefinitionFile {
        path: path.into(),
        text: text.into(),
    };
    let bad = DefinitionFile {
        path: "x.toml".into(),
        text: text.into(),
    };
    assert!(s.apply(Command::SetDrafts(vec![good.clone(), bad])).is_err());
    assert!(s.drafts.is_empty());
    s.apply(Command::SetDrafts(vec![good])).unwrap();
    assert_eq!(s.drafts.len(), 1);
}

/// What the tables did on the recording open, from the rows: (path, error, each bus's (bus, messages, passed,
/// failed, score, shown)).
type Outcome = Vec<(String, Option<String>, Vec<(String, usize, u64, u64, f64, bool)>)>;

fn outcome(s: &Session) -> Outcome {
    s.draft_rows()
        .iter()
        .map(|r| {
            let run = r.run.clone().unwrap_or_default();
            let on = run
                .on
                .iter()
                .map(|o| {
                    (
                        o.bus.clone(),
                        o.messages,
                        o.passed,
                        o.failed,
                        (o.score * 1e9).round() / 1e9,
                        o.shown,
                    )
                })
                .collect();
            (r.path.clone(), run.error.map(|e| e.contains("crc9").to_string()), on)
        })
        .collect()
}

/// The protocol tables: run by the core (both apps), and by Python's in its place, the same (one process-wide
/// provider: in one test).
#[test]
fn a_protocol_table_written_here_runs_on_the_buses() {
    let _one = one_at_a_time();
    let mut s = Session::new();
    s.apply(Command::OpenPath {
        path: example("demo_link_p4.wireskein"),
        part: 0,
    })
    .unwrap();
    run_jobs(&mut s);
    let uart = |s: &Session| {
        let c = s
            .analysis()
            .unwrap()
            .claims
            .iter()
            .find(|c| c.protocol == "uart")
            .unwrap();
        (c.score, c.verdict.clone())
    };
    let (before, _) = uart(&s);
    let table = std::fs::read_to_string(example("demo_link.toml"))
        .unwrap()
        .replace("examples.demo_link", "my.link");
    // the core's (no provider: both apps)
    wireskein_view::drafts::set_provider(None);
    s.apply(Command::PutDraft {
        path: "protocols/link.toml".into(),
        text: table.clone(),
    })
    .unwrap();
    assert!(pending_analysis(&s));
    assert!(s.job_hints().get("protocol_tables").is_some());
    assert!(s.analysis_hints().get("protocol_tables").is_none());
    run_jobs(&mut s);
    let truth: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(example("demo_link_p4.truth.json")).unwrap()).unwrap();
    let sent = truth["uart"]["bytes"].as_str().unwrap().len() / 2;
    let check = |s: &Session| {
        let a = s.analysis().unwrap();
        let c = a.claims.iter().find(|c| c.protocol == "uart").unwrap();
        let l = c
            .layers
            .iter()
            .find(|l| l.name == "my.link")
            .expect("the table's layer");
        assert!(
            l.len() >= 3 && l.len() * 5 <= sent,
            "{} frames of {sent} bytes",
            l.len()
        );
        let rows = s.draft_rows();
        let run = rows[0].run.as_ref().unwrap();
        assert!(run.error.is_none(), "{:?}", run.error);
        let on = run.on.iter().find(|o| o.bus.starts_with("uart")).unwrap();
        assert!(on.shown && on.failed == 0 && on.passed as usize == l.len(), "{on:?}");
        assert_eq!(rows[0].lines(wireskein_view::Lang::En)[1].0, Tone::Pass);
    };
    check(&s);
    // the bus raised as Python's analyze raises it: by the table's support (its checks' score), weighed by the bus's
    let (after, verdict) = uart(&s);
    let on = s.draft_rows()[0]
        .run
        .clone()
        .unwrap()
        .on
        .into_iter()
        .find(|o| o.bus.starts_with("uart"))
        .unwrap();
    let want = before + 0.5 * (1.0 - before) * on.score * before;
    assert!((after - want).abs() < 1e-4, "{before} -> {after}, {want}");
    assert_eq!(on.raised, Some([before, after]));
    assert!(after > before && after >= 0.85, "{before} -> {after}");
    assert_eq!(verdict, wireskein_view::analysis::Verdict::Confirmed, "{after}");
    // its name twice is refused
    let e = s
        .apply(Command::PutDraft {
            path: "protocols/other.toml".into(),
            text: table.clone(),
        })
        .unwrap_err();
    assert!(e.contains("declared in protocols/link.toml"), "{e}");
    // a table in error: said in its row, the other still runs
    let bad = table.replace("my.link", "my.bad").replace("\"crc8\"", "\"crc9\"");
    s.apply(Command::PutDraft {
        path: "protocols/bad.toml".into(),
        text: bad,
    })
    .unwrap();
    run_jobs(&mut s);
    let core = outcome(&s);
    assert_eq!(core[1].1.as_deref(), Some("true"), "{core:?}");
    check(&s);
    // Python's in its place (its reference): the same outcome
    let py = std::env::var("WIRESKEIN_PYTHON").unwrap_or_else(|_| "python3".into());
    if !std::process::Command::new(&py)
        .args(["-c", "import numpy"])
        .status()
        .is_ok_and(|x| x.success())
    {
        eprintln!("{py} without numpy: Python's tables not run");
        return;
    }
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../src");
    let p = Arc::new(wireskein_view::drafts_process::ProcessTables::new(
        vec![
            py,
            "-c".into(),
            format!(
                "import sys; sys.path.insert(0, {:?}); from wireskein.tables import main; sys.exit(main())",
                src.to_string_lossy()
            ),
        ],
        "--serve",
    ));
    wireskein_view::drafts::set_provider(Some(p.clone()));
    s.apply(Command::Analyze { hints: s.job_hints() }).unwrap();
    run_jobs(&mut s);
    check(&s);
    assert_eq!(outcome(&s), core);
    let worker = p.worker_pid().expect("kept running");
    s.apply(Command::Analyze { hints: s.job_hints() }).unwrap();
    run_jobs(&mut s);
    assert_eq!(p.worker_pid(), Some(worker));
    wireskein_view::drafts::set_provider(None);
    assert_eq!(p.worker_pid(), None, "stopped when it goes");
}

#[cfg(feature = "native")]
#[test]
fn the_drafts_written_into_a_directory() {
    let dir = std::env::temp_dir().join(format!("wireskein-drafts-{}", std::process::id()));
    let mut s = Session::new();
    assert!(s.apply(Command::WriteDrafts(dir.to_string_lossy().into())).is_err());
    for (_, p, t) in TEMPLATES {
        s.apply(Command::PutDraft {
            path: p.into(),
            text: t.into(),
        })
        .unwrap();
    }
    s.apply(Command::WriteDrafts(dir.to_string_lossy().into())).unwrap();
    for (_, p, t) in TEMPLATES {
        assert_eq!(std::fs::read_to_string(dir.join(p)).unwrap(), t);
    }
    assert!(matches!(
        s.take_delivery(),
        Some(wireskein_view::session::Delivery::Notice("msg.drafts_written"))
    ));
    std::fs::remove_dir_all(&dir).ok();
}

/// The protocol tables written in the app run on what is written out too: the analysis document (its bus's layer,
/// its score raised as on the screen; the document's hints and parts without the app's) and the annotation rows.
#[test]
fn a_protocol_table_written_here_in_the_exports() {
    use wireskein_view::analysis_export::ExportWhat;
    use wireskein_view::session::{Delivery, Outcome};
    let _one = one_at_a_time();
    let mut s = Session::new();
    s.apply(Command::OpenPath {
        path: example("demo_link_p4.wireskein"),
        part: 0,
    })
    .unwrap();
    run_jobs(&mut s);
    let table = std::fs::read_to_string(example("demo_link.toml"))
        .unwrap()
        .replace("examples.demo_link", "my.link");
    s.apply(Command::PutDraft {
        path: "protocols/link.toml".into(),
        text: table,
    })
    .unwrap();
    run_jobs(&mut s);
    let shown = s
        .analysis()
        .unwrap()
        .claims
        .iter()
        .find(|c| c.protocol == "uart")
        .unwrap()
        .score;
    while s.take_delivery().is_some() {}
    s.apply(Command::ExportAnalysis).unwrap();
    run_jobs(&mut s);
    let Some(Delivery::Outcome(Outcome::Text { text, .. })) = s.take_delivery() else {
        panic!("no export")
    };
    let doc: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert!(doc["hints"].get("protocol_tables").is_none(), "{}", doc["hints"]);
    let part = &doc["parts"][0];
    assert!(part.get("tables").is_none());
    let c = part["claims"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["protocol"] == "uart")
        .unwrap();
    let l = &c["layers"]["my.link"];
    assert!(l["messages"].as_array().is_some_and(|m| m.len() >= 3), "{l}");
    assert_eq!(l["checks_failed"], 0);
    assert_eq!(c["score"].as_f64(), Some(shown));
    assert_eq!(c["verdict"], "confirmed");
    // the annotation rows (the file is not written: the work's text)
    let w = s
        .doc
        .as_ref()
        .unwrap()
        .export_work(ExportWhat::Annotations, s.job_hints(), None)
        .unwrap();
    let rows: serde_json::Value = serde_json::from_str(&w.document().unwrap()).unwrap();
    let row = rows["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["name"] == "uart my.link")
        .expect("the table's row");
    assert_eq!(
        row["items"].as_array().unwrap().len(),
        l["messages"].as_array().unwrap().len()
    );
    assert_eq!(row["verdict"], "confirmed");
    assert_eq!(row["score"].as_f64(), Some(shown));
    // without the tables: none of it
    let w = s
        .doc
        .as_ref()
        .unwrap()
        .export_work(ExportWhat::Annotations, s.analysis_hints(), None)
        .unwrap();
    assert!(!w.document().unwrap().contains("my.link"));
}

/// A definitions directory's protocol tables run as those written here are (§18.146): examples/ (a definitions
/// directory) on the recording its table was sent with by an OEP probe's ESP-IDF UART driver; each table's outcome
/// under its directory; a table changed on the disk read again when the analysis is run again; the same chosen as
/// files (the web app); a draft of the same name said to be declared twice. (A provider may be set by another test:
/// what it gives is the same but the score raised, so the raise is not looked at here.)
#[cfg(feature = "native")]
#[test]
fn a_definitions_directorys_protocol_tables_run() {
    use wireskein_view::hints::DefinitionFiles;
    let mut s = Session::new();
    s.apply(Command::OpenPath {
        path: example("demo_link_p4.wireskein"),
        part: 0,
    })
    .unwrap();
    run_jobs(&mut s);
    let layer = |s: &Session, name: &str| {
        s.analysis()
            .unwrap()
            .claims
            .iter()
            .find(|c| c.protocol == "uart")
            .and_then(|c| c.layers.iter().find(|l| l.name == name))
            .map(|l| l.len())
            .unwrap_or(0)
    };
    assert_eq!(layer(&s, "examples.demo_link"), 0);
    let examples = format!("{}/../../examples", env!("CARGO_MANIFEST_DIR"));
    s.apply(Command::SetDefinitions(vec![examples.clone()])).unwrap();
    assert!(pending_analysis(&s));
    let d = &s.definitions[0];
    assert!(d.error.is_none() && d.dialects.is_empty(), "{d:?}");
    assert_eq!(d.tables.len(), 3);
    assert_eq!(s.job_hints()["protocol_tables"].as_array().unwrap().len(), 3);
    run_jobs(&mut s);
    let n = layer(&s, "examples.demo_link");
    assert!(n >= 3, "{n}");
    let rows = s.definition_rows();
    assert_eq!(rows[0].len(), 3);
    let link = rows[0].iter().find(|r| r.path == "protocols/demo_link.toml").unwrap();
    let on = link
        .run
        .as_ref()
        .unwrap()
        .on
        .iter()
        .find(|o| o.bus.starts_with("uart"))
        .unwrap();
    assert!(on.shown && on.failed == 0 && on.passed as usize == n, "{on:?}");
    assert!(
        link.lines(wireskein_view::Lang::En)
            .iter()
            .any(|(t, _)| *t == Tone::Pass)
    );
    // the telemetry table rides on CAN and LIN: on no bus here
    let tel = rows[0]
        .iter()
        .find(|r| r.path == "protocols/demo_telemetry.toml")
        .unwrap();
    assert!(tel.run.as_ref().unwrap().on.is_empty());
    // a draft of the same name: declared twice, said in its row
    let text = std::fs::read_to_string(example("demo_link.toml")).unwrap();
    s.apply(Command::PutDraft {
        path: "protocols/link.toml".into(),
        text: text.clone(),
    })
    .unwrap();
    run_jobs(&mut s);
    let e = s.draft_rows()[0].run.clone().unwrap().error.unwrap_or_default();
    assert!(e.contains("declared twice"), "{e}");
    s.apply(Command::RemoveDraft("protocols/link.toml".into())).unwrap();
    // a directory of its own: its table changed on the disk, read again when analysed again
    let dir = std::env::temp_dir().join(format!("wireskein-defs-tables-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("protocols")).unwrap();
    std::fs::write(
        dir.join("protocols/link.toml"),
        text.replace("examples.demo_link", "my.link"),
    )
    .unwrap();
    s.apply(Command::SetDefinitions(vec![dir.to_string_lossy().into()]))
        .unwrap();
    run_jobs(&mut s);
    assert_eq!(layer(&s, "examples.demo_link"), 0);
    assert_eq!(layer(&s, "my.link"), n);
    std::fs::write(
        dir.join("protocols/link.toml"),
        text.replace("examples.demo_link", "my.other"),
    )
    .unwrap();
    s.apply(Command::Analyze {
        hints: s.analysis_hints(),
    })
    .unwrap();
    run_jobs(&mut s);
    assert_eq!(layer(&s, "my.link"), 0);
    assert_eq!(layer(&s, "my.other"), n);
    std::fs::remove_dir_all(&dir).ok();
    // chosen as files without a disk (the web app): the same
    s.apply(Command::SetDefinitions(vec![])).unwrap();
    s.apply(Command::SetDefinitionFiles(vec![DefinitionFiles {
        name: "examples".into(),
        files: vec![DefinitionFile {
            path: "protocols/demo_link.toml".into(),
            text,
        }],
    }]))
    .unwrap();
    run_jobs(&mut s);
    assert_eq!(layer(&s, "examples.demo_link"), n);
    assert_eq!(
        s.definition_rows()[0][0].run.as_ref().unwrap().path,
        "examples/protocols/demo_link.toml"
    );
}

/// A UART line at 100 ticks a bit (10 MHz: 100 kbaud) sending these lines of text one after another, encoded here
/// (8N1, least significant bit first): the truth is what was sent. -> the capture, each line's first and last tick.
fn uart_text(lines: &[&str]) -> (wireskein_io::Capture, Vec<(Tick, Tick)>) {
    let mut r = wireskein_view::synth::Recorder::new(&[1]);
    let mut t: Tick = 5000;
    let mut at = vec![];
    for l in lines {
        let t0 = t;
        t = wireskein_view::synth::uart_bytes(&mut r, 0, t, 100.0, format!("{l}\n").as_bytes());
        at.push((t0, t));
        t += 20_000;
    }
    let line = wireskein_io::Line {
        name: "tx".into(),
        initial: 1,
        edges: std::mem::take(&mut r.edges[0]),
        step: 1,
        phase: 0,
        reduction: None,
        acquisition: Default::default(),
    };
    let mut cap = i2c(&[]);
    cap.parts[0].lines = vec![line];
    cap.parts[0].ticks = t + 5000;
    (cap, at)
}

/// The UART claim's layer `name`: each item's start, end and text.
fn segment_layer(s: &Session, name: &str) -> Vec<(Tick, Tick, String)> {
    let a = s.analysis().unwrap();
    let Some(c) = a.claims.iter().find(|c| c.protocol == "uart") else {
        return vec![];
    };
    c.layers
        .iter()
        .find(|l| l.name == name)
        .map(|l| {
            l.track
                .items()
                .iter()
                .enumerate()
                .map(|(i, it)| (it.s, it.e, l.track.text(i).to_string()))
                .collect()
        })
        .unwrap_or_default()
}

/// A marker dialect put on the recording (§18.147): its segments a layer of the UART bus the marker lines are on, a
/// level each, from the end of each marker line to the start of the one that closes it, their paths as their texts,
/// a problem in warn; the dialect's row; WireSkein's heading chosen where its lines are the more; nothing without a
/// dialect of the user's; dialects refused (a pattern Rust's regex does not read, a name not owner.name, an action).
#[test]
fn a_marker_dialect_put_on_the_recording() {
    let sent = [
        "CASE_BEGIN alpha",
        "PHASE p1",
        "hello",
        "PHASE p2",
        "RESULT 42",
        "CASE_END alpha",
        "CASE_BEGIN beta",
        "PHASE q",
        "world",
        "CASE_END gamma",
    ];
    let (cap, at) = uart_text(&sent);
    let mut s = open(cap);
    assert!(
        s.analysis().unwrap().claims.iter().any(|c| c.protocol == "uart"),
        "the UART read"
    );
    // no dialect of the user's: nothing done
    assert!(s.job_hints().get("marker_dialects").is_none());
    assert!(s.analysis().unwrap().segments.is_none());
    let (_, path, text) = TEMPLATES[3];
    assert_eq!(path, "markers/cases.toml");
    s.apply(Command::PutDraft {
        path: path.into(),
        text: text.into(),
    })
    .unwrap();
    assert!(pending_analysis(&s));
    run_jobs(&mut s);
    let cases = segment_layer(&s, "my.cases case");
    let phases = segment_layer(&s, "my.cases phase");
    let texts = |v: &[(Tick, Tick, String)]| v.iter().map(|x| x.2.clone()).collect::<Vec<_>>();
    assert_eq!(texts(&cases)[0], "alpha", "{cases:?}");
    assert!(
        texts(&cases)[1].starts_with("beta") && texts(&cases)[1].contains("end_mismatch"),
        "{cases:?}"
    );
    // an attribute on the innermost segment open (a list: one may come again, as Python's markers keep it)
    assert_eq!(texts(&phases), ["alpha/p1", "alpha/p2 {\"result\":[42]}", "beta/q"]);
    // from the end of the marker line to the start of the one that closes it
    assert!((cases[0].0 - at[0].1).abs() <= 100, "{:?} {:?}", cases[0], at[0]);
    assert!((cases[0].1 - at[5].0).abs() <= 100, "{:?} {:?}", cases[0], at[5]);
    assert!((phases[0].1 - at[3].0).abs() <= 100, "{:?} {:?}", phases[0], at[3]);
    let l = s.draft_rows()[0].lines(wireskein_view::Lang::En);
    assert_eq!(l[1].0, Tone::Pass, "{l:?}");
    assert!(l[1].1.contains("5 segments, 8 / 10 marker lines"), "{l:?}");
    assert_eq!(l[2].0, Tone::Warn, "{l:?}");
    let f = s.analysis().unwrap().segments.clone().unwrap().found.unwrap();
    assert_eq!(f.dialect, "my.cases");
    assert!(f.bus.starts_with("uart"), "{}", f.bus);
    // headings in a recording: WireSkein's own chosen, the dialect's row says so
    let (cap, _) = uart_text(&["# t1", "## s1", "x", "## s2", "#", "# t2"]);
    let mut h = open(cap);
    h.apply(Command::SetDrafts(s.drafts.clone())).unwrap();
    run_jobs(&mut h);
    let l = h.draft_rows()[0].lines(wireskein_view::Lang::En);
    assert!(l[1].1.contains("another dialect's (heading)"), "{l:?}");
    assert_eq!(texts(&segment_layer(&h, "heading 2")), ["t1/s1", "t1/s2"]);
    // refused: a look-ahead, a name without its owner, an action of none
    for (bad, why) in [
        (text.replace("'^PHASE (?P<name>\\S+)'", "'^PHASE (?=x)'"), "look"),
        (text.replace("my.cases", "cases"), "owner.name"),
        (text.replace("\"point\"", "\"pointy\""), "action"),
    ] {
        let e = s
            .apply(Command::PutDraft {
                path: "markers/bad.toml".into(),
                text: bad,
            })
            .unwrap_err();
        assert!(e.contains(why), "{e}");
    }
    // the same name in a definitions directory and here: the later refused, said in its row
    let dir = std::env::temp_dir().join(format!("wireskein-defs-markers-{}", std::process::id()));
    std::fs::create_dir_all(dir.join("markers")).unwrap();
    std::fs::write(dir.join("markers/cases.toml"), text).unwrap();
    s.apply(Command::SetDefinitions(vec![dir.to_string_lossy().into()]))
        .unwrap();
    run_jobs(&mut s);
    let d = s.definition_rows();
    assert_eq!(
        d[0][0].lines(wireskein_view::Lang::En)[1].0,
        Tone::Pass,
        "{:?}",
        d[0][0]
    );
    let l = s.draft_rows()[0].lines(wireskein_view::Lang::En);
    assert!(l[1].0 == Tone::Fail && l[1].1.contains("declared twice"), "{l:?}");
    std::fs::remove_dir_all(&dir).ok();
    s.apply(Command::SetDefinitions(vec![])).unwrap();
    // let go: no segments
    s.apply(Command::RemoveDraft(path.into())).unwrap();
    run_jobs(&mut s);
    assert!(segment_layer(&s, "my.cases case").is_empty());
    assert!(s.analysis().unwrap().segments.is_none());
}

/// The marker segments from the screen (§18.151): the stream's choices (the UART data lines, `heading` and the
/// dialects in use), the stream chosen (a dialect whose lines are not here: none found; WireSkein's headings found
/// with no dialect of the user's once a stream is asked for), one segment analysed (the buses found over the whole
/// part, the items within the segment, the segment layers kept; one not there: the analysis says so) and the whole
/// again, the segments written out as `wireskein segments --results --events` writes them (the same text as
/// wireskein-analysis's `segments_file` on the same recording written to a file).
#[test]
fn marker_segments_from_the_screen() {
    use wireskein_view::drafts::MarkerStream;
    use wireskein_view::session::{Delivery, Outcome};
    let sent = [
        "CASE_BEGIN alpha",
        "PHASE p1",
        "hello",
        "PHASE p2",
        "RESULT 42",
        "CASE_END alpha",
        "CASE_BEGIN beta",
        "PHASE q",
        "world",
        "CASE_END beta",
    ];
    let (cap, at) = uart_text(&sent);
    let mut s = open(cap.clone());
    let m = s.marker_choices();
    assert_eq!(m.lines, ["tx"]);
    assert_eq!(m.dialects, ["heading"]);
    assert!(m.found.is_none());
    let (_, path, text) = TEMPLATES[3];
    s.apply(Command::PutDraft {
        path: path.into(),
        text: text.into(),
    })
    .unwrap();
    run_jobs(&mut s);
    let m = s.marker_choices();
    assert_eq!(m.dialects, ["heading", "my.cases"]);
    let f = m.found.clone().unwrap();
    let rows: Vec<(String, usize, usize)> = f.list.iter().map(|r| (r.path.clone(), r.depth, r.problems)).collect();
    assert_eq!(
        rows,
        [
            ("alpha".to_string(), 1, 0),
            ("alpha/p1".to_string(), 2, 0),
            ("alpha/p2".to_string(), 2, 0),
            ("beta".to_string(), 1, 0),
            ("beta/q".to_string(), 2, 0),
        ]
    );
    // the stream chosen: read with WireSkein's headings, of which there are none here
    s.apply(Command::SetMarkerStream(Some(MarkerStream {
        pin: None,
        dialect: Some("heading".into()),
    })))
    .unwrap();
    assert!(pending_analysis(&s));
    run_jobs(&mut s);
    assert!(s.marker_choices().found.is_none());
    assert_eq!(s.marker_choices().stream.dialect.as_deref(), Some("heading"));
    s.apply(Command::SetMarkerStream(Some(MarkerStream {
        pin: Some("tx".into()),
        dialect: None,
    })))
    .unwrap();
    run_jobs(&mut s);
    assert_eq!(s.marker_choices().found.unwrap().dialect, "my.cases");
    // one segment analysed: the UART found over the whole part, its bytes those within alpha/p2
    let whole = segment_layer(&s, "my.cases case");
    // the UART's finest layer (its bytes)
    let fine = {
        let c = s
            .analysis()
            .unwrap()
            .claims
            .iter()
            .find(|c| c.protocol == "uart")
            .unwrap();
        c.layers.iter().max_by_key(|l| l.track.len()).unwrap().name.clone()
    };
    let fine = fine.as_str();
    let bytes_whole = s
        .analysis()
        .unwrap()
        .claims
        .iter()
        .find(|c| c.protocol == "uart")
        .unwrap()
        .layers
        .iter()
        .find(|l| l.name == fine)
        .unwrap()
        .track
        .len();
    s.apply(Command::AnalyzeSegment(Some("alpha/p2".into()))).unwrap();
    assert!(pending_analysis(&s));
    run_jobs(&mut s);
    let a = s.analysis().unwrap();
    assert!(a.error.is_none(), "{:?}", a.error);
    let g = a.segment.clone().unwrap();
    assert_eq!(g.path, "alpha/p2");
    assert!(
        (g.s - at[3].1).abs() <= 100 && (g.e - at[5].0).abs() <= 100,
        "{g:?} {at:?}"
    );
    let c = a.claims.iter().find(|c| c.protocol == "uart").unwrap();
    let items = c.layers.iter().find(|l| l.name == fine).unwrap().track.items();
    assert!(
        !items.is_empty() && items.len() < bytes_whole,
        "{} of {bytes_whole}",
        items.len()
    );
    for it in items {
        assert!(it.s >= g.s - 1000 && it.e <= g.e + 1000, "{it:?} {g:?}");
    }
    // the segment layers as on the whole part
    assert_eq!(segment_layer(&s, "my.cases case"), whole);
    assert_eq!(s.marker_choices().asked.as_deref(), Some("alpha/p2"));
    // a segment not there
    s.apply(Command::AnalyzeSegment(Some("gamma".into()))).unwrap();
    run_jobs(&mut s);
    let e = s.analysis().unwrap().error.clone().unwrap_or_default();
    assert!(e.contains("no segment matches 'gamma'"), "{e}");
    // the whole part again
    s.apply(Command::AnalyzeSegment(None)).unwrap();
    run_jobs(&mut s);
    let a = s.analysis().unwrap();
    assert!(a.segment.is_none() && a.error.is_none());
    assert_eq!(
        a.claims
            .iter()
            .find(|c| c.protocol == "uart")
            .unwrap()
            .layers
            .iter()
            .find(|l| l.name == fine)
            .unwrap()
            .track
            .len(),
        bytes_whole
    );
    // the segments written out, as `wireskein segments --results --events` writes them
    while s.take_delivery().is_some() {}
    s.apply(Command::ExportSegments).unwrap();
    run_jobs(&mut s);
    let Some(Delivery::Outcome(Outcome::Text { name, text, .. })) = s.take_delivery() else {
        panic!("no export")
    };
    assert_eq!(name, "test.segments.json");
    let file = std::env::temp_dir().join(format!("wireskein-segments-{}.wireskein", std::process::id()));
    wireskein_io::write::write(&file, &cap, &[]).unwrap();
    let dialects = wireskein_view::drafts::dialects_value(&s.drafts);
    let want = wireskein_analysis::segments::segments_file(
        &file,
        &serde_json::json!({}),
        Default::default(),
        Some(&serde_json::json!({"pin": "tx", "dialect": null})),
        Some(&dialects),
        true,
        true,
    )
    .unwrap()
    .unwrap()
    .dumps();
    std::fs::remove_file(&file).ok();
    assert_eq!(text, want);
    let doc: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert!(doc.is_object(), "{doc}");
    // another recording: neither the stream nor the segment kept
    s.apply(Command::AnalyzeSegment(Some("beta".into()))).unwrap();
    run_jobs(&mut s);
    let (cap, _) = uart_text(&["x"]);
    let doc = Document::from_capture(cap.clone(), "other", Source::Memory(Arc::new(cap)), 0, &[], &[]).unwrap();
    s.open(doc);
    assert!(s.marker_stream.is_none() && s.segment.is_none());
}
